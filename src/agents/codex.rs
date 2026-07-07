use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::agents::{
    AgentAdapter, AgentKind, AgentStatus, Detection, TranscriptRef, command_evidence,
    status_from_screen_and_mtime,
};
use crate::config::Config;
use crate::events::{EventKind, NormalizedEvent};
use crate::process::ProcessInfo;
use crate::tmux::Pane;
use crate::util::{
    clean_text, json_text, modified_at, parse_timestamp, path_relationship_score,
    read_jsonl_prefix, sorted_jsonl_files, truncate_end,
};

pub struct CodexAdapter;

impl AgentAdapter for CodexAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn detect(
        &self,
        pane: &Pane,
        descendant_processes: &[ProcessInfo],
        tmux_hint: Option<&str>,
    ) -> Option<Detection> {
        let mut score = 0;
        let mut evidence = Vec::new();

        if tmux_hint.is_some_and(|hint| hint.eq_ignore_ascii_case("codex")) {
            score += 100;
            evidence.push("tmux @tmuxgate.platform=codex".to_string());
        }
        if looks_like_codex(&pane.pane_current_command) {
            score += 90;
            evidence.push(format!("pane command {}", pane.pane_current_command));
        }
        if pane.pane_title.to_ascii_lowercase().contains("codex") {
            score += 35;
            evidence.push(format!("pane title {}", pane.pane_title));
        }
        if command_evidence(pane, descendant_processes)
            .to_ascii_lowercase()
            .contains("codex")
        {
            score += 50;
            evidence.push("process tree contains codex".to_string());
        }

        (score > 0).then_some(Detection { score, evidence })
    }

    fn list_transcripts(&self, config: &Config) -> Vec<TranscriptRef> {
        let sessions_root = config.codex_home().join("sessions");
        sorted_jsonl_files(&sessions_root, config.gateway.transcript_scan_limit)
            .into_iter()
            .filter_map(|path| codex_transcript_meta(&path))
            .collect()
    }

    fn locate_transcript(
        &self,
        pane: &Pane,
        _config: &Config,
        candidates: &[TranscriptRef],
    ) -> Option<TranscriptRef> {
        let pane_cwd = PathBuf::from(&pane.pane_current_path);
        let mut candidates = candidates
            .iter()
            .cloned()
            .map(|transcript| {
                let cwd_score = path_relationship_score(transcript.cwd.as_deref(), &pane_cwd);
                let title_score = transcript
                    .cwd
                    .as_ref()
                    .and_then(|cwd| cwd.file_name())
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        pane.pane_title.contains(name) || pane.session_name.contains(name)
                    }) as i64
                    * 15;
                let mtime_score = transcript
                    .modified_at
                    .map(|modified_at| {
                        let age = chrono::Utc::now()
                            .signed_duration_since(modified_at)
                            .num_minutes()
                            .max(0);
                        (30 - age).max(0)
                    })
                    .unwrap_or_default();
                (cwd_score + title_score + mtime_score, transcript)
            })
            .collect::<Vec<_>>();

        candidates.sort_by(|left, right| right.0.cmp(&left.0));
        candidates
            .into_iter()
            .find(|(score, _)| *score >= 60)
            .map(|(_, transcript)| transcript)
    }

    fn parse_history(
        &self,
        transcript_path: &Path,
        max_events: Option<usize>,
    ) -> Result<Vec<NormalizedEvent>> {
        let text = std::fs::read_to_string(transcript_path)
            .with_context(|| format!("failed to read {}", transcript_path.display()))?;
        let mut events = Vec::new();

        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            parse_codex_line(&value, &mut events);
        }

        if let Some(max_events) = max_events {
            if events.len() > max_events {
                events = events.split_off(events.len() - max_events);
            }
        }
        Ok(events)
    }

    fn probe_status(
        &self,
        pane: &Pane,
        transcript: Option<&TranscriptRef>,
        screen: &str,
        config: &Config,
    ) -> AgentStatus {
        status_from_screen_and_mtime(pane, transcript, screen, config, "codex pane appears idle")
    }
}

fn looks_like_codex(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    command == "codex" || command.starts_with("codex-") || command.contains("/codex")
}

fn codex_transcript_meta(path: &Path) -> Option<TranscriptRef> {
    let values = read_jsonl_prefix(path, 80).ok()?;
    let mut session_id = None;
    let mut cwd = None;

    for value in values {
        let payload = value.get("payload")?;
        if value.get("type").and_then(Value::as_str) == Some("session_meta") {
            session_id = payload
                .get("session_id")
                .and_then(Value::as_str)
                .or_else(|| payload.get("id").and_then(Value::as_str))
                .map(ToString::to_string);
            cwd = payload
                .get("cwd")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            break;
        }
        if value.get("type").and_then(Value::as_str) == Some("turn_context") {
            cwd = payload
                .get("cwd")
                .and_then(Value::as_str)
                .map(PathBuf::from);
        }
    }

    Some(TranscriptRef {
        path: path.to_path_buf(),
        session_id,
        cwd,
        modified_at: modified_at(path),
    })
}

fn parse_codex_line(value: &Value, events: &mut Vec<NormalizedEvent>) {
    let timestamp = parse_timestamp(value.get("timestamp"));
    let payload = value.get("payload").unwrap_or(value);
    let payload_type = payload.get("type").and_then(Value::as_str);

    match (value.get("type").and_then(Value::as_str), payload_type) {
        (Some("event_msg"), Some("user_message")) => {
            if let Some(text) = json_text(payload.get("message")).map(|text| clean_text(&text)) {
                push_dedup(
                    events,
                    NormalizedEvent::new(AgentKind::Codex, EventKind::UserPrompt, text)
                        .with_timestamp(timestamp),
                );
            }
        }
        (Some("event_msg"), Some("agent_message")) => {
            if let Some(text) = json_text(payload.get("message")).map(|text| clean_text(&text)) {
                push_dedup(
                    events,
                    NormalizedEvent::new(AgentKind::Codex, EventKind::AssistantMessage, text)
                        .with_timestamp(timestamp),
                );
            }
        }
        (Some("event_msg"), Some("task_started")) => {
            push_dedup(
                events,
                NormalizedEvent::new(AgentKind::Codex, EventKind::Status, "task started")
                    .with_timestamp(timestamp),
            );
        }
        (Some("response_item"), Some("function_call")) => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let args = json_text(payload.get("arguments")).unwrap_or_default();
            push_dedup(
                events,
                NormalizedEvent::new(
                    AgentKind::Codex,
                    EventKind::ToolCall,
                    truncate_end(&clean_text(&args), 500),
                )
                .with_timestamp(timestamp)
                .with_tool(name),
            );
        }
        (Some("response_item"), Some("function_call_output")) => {
            let output = json_text(payload.get("output")).unwrap_or_default();
            push_dedup(
                events,
                NormalizedEvent::new(
                    AgentKind::Codex,
                    EventKind::ToolResult,
                    truncate_end(&clean_text(&output), 800),
                )
                .with_timestamp(timestamp),
            );
        }
        (Some("response_item"), Some("message")) => {
            let role = payload
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let text = codex_content_text(payload.get("content"));
            if !text.is_empty() {
                let kind = if role == "user" {
                    EventKind::UserPrompt
                } else {
                    EventKind::AssistantMessage
                };
                push_dedup(
                    events,
                    NormalizedEvent::new(AgentKind::Codex, kind, text).with_timestamp(timestamp),
                );
            }
        }
        _ => {}
    }
}

fn codex_content_text(value: Option<&Value>) -> String {
    let Some(Value::Array(items)) = value else {
        return String::new();
    };
    clean_text(
        &items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn push_dedup(events: &mut Vec<NormalizedEvent>, event: NormalizedEvent) {
    if event.text.is_empty() {
        return;
    }
    if events
        .last()
        .is_some_and(|last| last.kind == event.kind && last.text == event.text)
    {
        return;
    }
    events.push(event);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_user_message() {
        let value: Value = serde_json::json!({
            "timestamp": "2026-07-07T00:00:00Z",
            "type": "event_msg",
            "payload": {"type": "user_message", "message": "hello"}
        });
        let mut events = Vec::new();
        parse_codex_line(&value, &mut events);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::UserPrompt);
        assert_eq!(events[0].text, "hello");
    }
}
