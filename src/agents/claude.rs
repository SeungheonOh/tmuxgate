use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use regex::Regex;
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

pub struct ClaudeAdapter;

impl AgentAdapter for ClaudeAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }

    fn detect(
        &self,
        pane: &Pane,
        descendant_processes: &[ProcessInfo],
        tmux_hint: Option<&str>,
    ) -> Option<Detection> {
        let mut score = 0;
        let mut evidence = Vec::new();
        let evidence_text = command_evidence(pane, descendant_processes).to_ascii_lowercase();

        if tmux_hint.is_some_and(|hint| {
            let hint = hint.to_ascii_lowercase();
            hint == "claude" || hint == "claude_code" || hint == "claude-code"
        }) {
            score += 100;
            evidence.push("tmux @tmuxgate.platform=claude".to_string());
        }
        if evidence_text.contains("claude") {
            score += 75;
            evidence.push("command/title/process tree contains claude".to_string());
        }
        if pane.pane_title.contains("Claude Code") {
            score += 90;
            evidence.push(format!("pane title {}", pane.pane_title));
        }
        if pane.pane_title.starts_with('✳') {
            score += 35;
            evidence.push("pane title has Claude task marker".to_string());
        }
        if looks_like_version_command(&pane.pane_current_command)
            && pane.pane_title.starts_with('✳')
        {
            score += 45;
            evidence.push(format!(
                "version-like command {}",
                pane.pane_current_command
            ));
        }

        (score > 0).then_some(Detection { score, evidence })
    }

    fn list_transcripts(&self, config: &Config) -> Vec<TranscriptRef> {
        let claude_home = config.claude_home();
        let mut roots = vec![claude_home.join("projects")];
        roots.push(claude_home.join("transcripts"));

        roots
            .into_iter()
            .flat_map(|root| sorted_jsonl_files(&root, config.gateway.transcript_scan_limit))
            .filter_map(|path| claude_transcript_meta(&path))
            .collect()
    }

    fn locate_transcript(
        &self,
        pane: &Pane,
        _config: &Config,
        candidates: &[TranscriptRef],
    ) -> Option<TranscriptRef> {
        let pane_cwd = PathBuf::from(&pane.pane_current_path);
        let project_slug = sanitize_project_path(&pane_cwd);
        let mut candidates = candidates
            .iter()
            .cloned()
            .map(|transcript| {
                let cwd_score = path_relationship_score(transcript.cwd.as_deref(), &pane_cwd);
                let path_score = transcript
                    .path
                    .to_string_lossy()
                    .contains(&project_slug)
                    .then_some(60)
                    .unwrap_or_default();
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
                (
                    cwd_score + path_score + title_score + mtime_score,
                    transcript,
                )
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
            parse_claude_line(&value, &mut events);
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
        status_from_screen_and_mtime(pane, transcript, screen, config, "claude pane appears idle")
    }
}

fn looks_like_version_command(command: &str) -> bool {
    Regex::new(r"^\d+\.\d+\.\d+")
        .expect("static regex")
        .is_match(command)
}

fn sanitize_project_path(path: &Path) -> String {
    path.to_string_lossy().replace('/', "-")
}

fn claude_transcript_meta(path: &Path) -> Option<TranscriptRef> {
    let values = read_jsonl_prefix(path, 200).ok()?;
    let mut session_id = None;
    let mut cwd = None;

    for value in values {
        if session_id.is_none() {
            session_id = value
                .get("sessionId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
        }
        if cwd.is_none() {
            cwd = value.get("cwd").and_then(Value::as_str).map(PathBuf::from);
        }
        if session_id.is_some() && cwd.is_some() {
            break;
        }
    }

    Some(TranscriptRef {
        path: path.to_path_buf(),
        session_id,
        cwd,
        modified_at: modified_at(path),
    })
}

fn parse_claude_line(value: &Value, events: &mut Vec<NormalizedEvent>) {
    let timestamp = parse_timestamp(value.get("timestamp"));
    match value.get("type").and_then(Value::as_str) {
        Some("user") => parse_claude_user(value, timestamp, events),
        Some("assistant") => parse_claude_assistant(value, timestamp, events),
        Some("system") => {
            if let Some(text) = json_text(value.get("content")).map(|text| clean_text(&text)) {
                push_dedup(
                    events,
                    NormalizedEvent::new(AgentKind::Claude, EventKind::Status, text)
                        .with_timestamp(timestamp),
                );
            }
        }
        _ => {}
    }
}

fn parse_claude_user(
    value: &Value,
    timestamp: Option<chrono::DateTime<chrono::Utc>>,
    events: &mut Vec<NormalizedEvent>,
) {
    let message = value.get("message").unwrap_or(value);
    match message.get("content") {
        Some(Value::String(text)) => push_dedup(
            events,
            NormalizedEvent::new(AgentKind::Claude, EventKind::UserPrompt, clean_text(text))
                .with_timestamp(timestamp),
        ),
        Some(Value::Array(items)) => {
            for item in items {
                if item.get("type").and_then(Value::as_str) == Some("tool_result") {
                    let is_error = item
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or_default();
                    let text = json_text(item.get("content")).unwrap_or_default();
                    push_dedup(
                        events,
                        NormalizedEvent::new(
                            AgentKind::Claude,
                            if is_error {
                                EventKind::Error
                            } else {
                                EventKind::ToolResult
                            },
                            truncate_end(&clean_text(&text), 800),
                        )
                        .with_timestamp(timestamp)
                        .with_error(is_error),
                    );
                }
            }
        }
        _ => {}
    }
}

fn parse_claude_assistant(
    value: &Value,
    timestamp: Option<chrono::DateTime<chrono::Utc>>,
    events: &mut Vec<NormalizedEvent>,
) {
    let Some(Value::Array(items)) = value
        .get("message")
        .and_then(|message| message.get("content"))
    else {
        return;
    };

    for item in items {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    push_dedup(
                        events,
                        NormalizedEvent::new(
                            AgentKind::Claude,
                            EventKind::AssistantMessage,
                            clean_text(text),
                        )
                        .with_timestamp(timestamp),
                    );
                }
            }
            Some("tool_use") => {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let input = json_text(item.get("input")).unwrap_or_default();
                push_dedup(
                    events,
                    NormalizedEvent::new(
                        AgentKind::Claude,
                        EventKind::ToolCall,
                        truncate_end(&clean_text(&input), 500),
                    )
                    .with_timestamp(timestamp)
                    .with_tool(name),
                );
            }
            _ => {}
        }
    }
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
    fn parses_claude_text_message() {
        let value: Value = serde_json::json!({
            "type": "assistant",
            "timestamp": "2026-07-07T00:00:00Z",
            "message": {"content": [{"type": "text", "text": "done"}]}
        });
        let mut events = Vec::new();
        parse_claude_line(&value, &mut events);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::AssistantMessage);
        assert_eq!(events[0].text, "done");
    }
}
