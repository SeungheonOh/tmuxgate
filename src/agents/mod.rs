use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::events::NormalizedEvent;
use crate::process::{ProcessInfo, descendants, load_process_table, process_text};
use crate::tmux::{Pane, Tmux};

pub mod claude;
pub mod codex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Codex,
    Claude,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatusKind {
    Idle,
    Running,
    WaitingApproval,
    Dead,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStatus {
    pub kind: AgentStatusKind,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptRef {
    pub path: PathBuf,
    pub session_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Detection {
    pub score: i64,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: String,
    pub kind: AgentKind,
    pub pane: Pane,
    pub transcript: Option<TranscriptRef>,
    pub status: AgentStatus,
    pub confidence: i64,
    pub evidence: Vec<String>,
}

pub trait AgentAdapter: Send + Sync {
    fn kind(&self) -> AgentKind;

    fn detect(
        &self,
        pane: &Pane,
        descendant_processes: &[ProcessInfo],
        tmux_hint: Option<&str>,
    ) -> Option<Detection>;

    fn list_transcripts(&self, config: &Config) -> Vec<TranscriptRef>;

    fn locate_transcript(
        &self,
        pane: &Pane,
        config: &Config,
        candidates: &[TranscriptRef],
    ) -> Option<TranscriptRef>;

    fn parse_history(
        &self,
        transcript_path: &Path,
        max_events: Option<usize>,
    ) -> Result<Vec<NormalizedEvent>>;

    fn probe_status(
        &self,
        pane: &Pane,
        transcript: Option<&TranscriptRef>,
        screen: &str,
        config: &Config,
    ) -> AgentStatus;
}

pub struct AgentRegistry {
    adapters: Vec<Box<dyn AgentAdapter>>,
}

impl AgentRegistry {
    pub fn default_adapters() -> Self {
        Self {
            adapters: vec![
                Box::new(codex::CodexAdapter),
                Box::new(claude::ClaudeAdapter),
            ],
        }
    }

    pub fn adapter(&self, kind: AgentKind) -> Option<&dyn AgentAdapter> {
        self.adapters
            .iter()
            .find(|adapter| adapter.kind() == kind)
            .map(|adapter| adapter.as_ref())
    }

    pub fn scan(&self, tmux: &Tmux, config: &Config) -> Result<Vec<AgentSession>> {
        let panes = tmux.list_panes()?;
        let processes = load_process_table().unwrap_or_default();
        let mut sessions = Vec::new();
        let mut transcript_cache: HashMap<AgentKind, Vec<TranscriptRef>> = HashMap::new();

        for pane in panes {
            let pane_descendants = descendants(&processes, pane.pane_pid);
            let tmux_hint = tmux.pane_option(&pane.pane_id, "@tmuxgate.platform");
            let mut detections = self
                .adapters
                .iter()
                .filter_map(|adapter| {
                    adapter
                        .detect(&pane, &pane_descendants, tmux_hint.as_deref())
                        .map(|detection| (adapter.as_ref(), detection))
                })
                .collect::<Vec<_>>();

            detections.sort_by(|left, right| right.1.score.cmp(&left.1.score));
            let Some((adapter, detection)) = detections.into_iter().next() else {
                continue;
            };

            if detection.score < 50 {
                continue;
            }

            let candidates = transcript_cache
                .entry(adapter.kind())
                .or_insert_with(|| adapter.list_transcripts(config));
            let transcript = adapter.locate_transcript(&pane, config, candidates);
            let screen = tmux
                .capture_pane(&pane.pane_id, config.gateway.max_screen_lines)
                .unwrap_or_default();
            let status = adapter.probe_status(&pane, transcript.as_ref(), &screen, config);

            sessions.push(AgentSession {
                id: pane.pane_id.trim_start_matches('%').to_string(),
                kind: adapter.kind(),
                pane,
                transcript,
                status,
                confidence: detection.score,
                evidence: detection.evidence,
            });
        }

        sessions.sort_by(|left, right| {
            left.pane
                .session_name
                .cmp(&right.pane.session_name)
                .then(left.pane.window_index.cmp(&right.pane.window_index))
                .then(left.pane.pane_index.cmp(&right.pane.pane_index))
        });
        Ok(sessions)
    }
}

impl Display for AgentKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            AgentKind::Codex => formatter.write_str("codex"),
            AgentKind::Claude => formatter.write_str("claude"),
        }
    }
}

impl std::str::FromStr for AgentKind {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        match text.to_ascii_lowercase().as_str() {
            "codex" => Ok(Self::Codex),
            "claude" | "claude_code" | "claude-code" => Ok(Self::Claude),
            other => anyhow::bail!("unknown agent kind: {other}"),
        }
    }
}

pub fn command_evidence(pane: &Pane, descendants: &[ProcessInfo]) -> String {
    format!(
        "{}\n{}\n{}",
        pane.pane_current_command,
        pane.pane_title,
        process_text(descendants)
    )
}

pub fn screen_suggests_approval(screen: &str) -> bool {
    let lower = screen.to_ascii_lowercase();
    [
        "approval",
        "approve",
        "allow",
        "deny",
        "permission",
        "do you want",
        "yes/no",
        "accept edits",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn screen_suggests_running(screen: &str) -> bool {
    let lower = screen.to_ascii_lowercase();
    [
        "esc to interrupt",
        "ctrl-c to interrupt",
        "interrupt",
        "running",
        "thinking",
        "working",
        "executing",
        "calling",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn status_from_screen_and_mtime(
    pane: &Pane,
    transcript: Option<&TranscriptRef>,
    screen: &str,
    config: &Config,
    idle_detail: &str,
) -> AgentStatus {
    if pane.pane_dead {
        return AgentStatus {
            kind: AgentStatusKind::Dead,
            detail: "tmux pane is dead".to_string(),
        };
    }
    if screen_suggests_approval(screen) {
        return AgentStatus {
            kind: AgentStatusKind::WaitingApproval,
            detail: "screen looks like an approval prompt".to_string(),
        };
    }
    if screen_suggests_running(screen) {
        return AgentStatus {
            kind: AgentStatusKind::Running,
            detail: "screen contains running markers".to_string(),
        };
    }
    if let Some(modified_at) = transcript.and_then(|transcript| transcript.modified_at) {
        let age = Utc::now().signed_duration_since(modified_at).num_seconds();
        if age >= 0 && age <= config.gateway.running_mtime_secs {
            return AgentStatus {
                kind: AgentStatusKind::Running,
                detail: format!("transcript changed {age}s ago"),
            };
        }
    }

    AgentStatus {
        kind: AgentStatusKind::Idle,
        detail: idle_detail.to_string(),
    }
}
