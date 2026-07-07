use crate::agents::{AgentSession, AgentStatusKind};
use crate::events::{EventKind, NormalizedEvent};
use crate::state::{PromptStatus, QueuedPrompt, Watch};
use crate::util::{truncate_end, truncate_middle};

pub fn help() -> String {
    [
        "tmuxgate commands:",
        "/ls - list detected agent panes",
        "/s <id> - show one session card",
        "/tail <id> [n] - show normalized transcript tail",
        "/screen <id> - show current tmux screen",
        "/watch <id> - subscribe to status changes",
        "/unwatch <id> - remove status subscription",
        "/watches - list subscriptions for this chat",
        "/prompt <id> <text> - queue a prompt",
        "/send <queue_id> - approve queued prompt",
        "/force <queue_id> - inject even if status is not idle",
        "/queue - list pending prompts",
        "/cancel <queue_id> - cancel queued prompt",
    ]
    .join("\n")
}

pub fn session_list(sessions: &[AgentSession]) -> String {
    if sessions.is_empty() {
        return "No Codex or Claude panes detected.".to_string();
    }

    let mut output = String::from("Agent sessions:\n");
    for session in sessions {
        output.push_str(&format!(
            "{}. {} {} [{}] {}\n",
            session.id,
            session.kind,
            status_icon(&session.status.kind),
            status_text(&session.status.kind),
            session_label(session),
        ));
    }
    output.push_str("\nUse /s <id>, /tail <id>, or /prompt <id> <text>.");
    output
}

pub fn session_card(session: &AgentSession) -> String {
    let transcript = session
        .transcript
        .as_ref()
        .map(|transcript| {
            format!(
                "{}{}",
                truncate_middle(&transcript.path.to_string_lossy(), 90),
                transcript
                    .session_id
                    .as_ref()
                    .map(|id| format!("\nsession_id: {id}"))
                    .unwrap_or_default()
            )
        })
        .unwrap_or_else(|| "not matched".to_string());

    format!(
        "Session {}\nagent: {}\nstatus: {} ({})\ntmux: {}:{} pane {}\ncwd: {}\ntitle: {}\ntranscript: {}\nconfidence: {}\nevidence: {}",
        session.id,
        session.kind,
        status_text(&session.status.kind),
        session.status.detail,
        session.pane.session_name,
        session.pane.window_index,
        session.pane.pane_id,
        session.pane.pane_current_path,
        truncate_end(&session.pane.pane_title, 120),
        transcript,
        session.confidence,
        session.evidence.join("; ")
    )
}

pub fn events_tail(events: &[NormalizedEvent]) -> String {
    if events.is_empty() {
        return "No transcript events found.".to_string();
    }

    let mut output = String::new();
    for event in events {
        let prefix = match event.kind {
            EventKind::UserPrompt => "👤",
            EventKind::AssistantMessage => "🤖",
            EventKind::ToolCall => "🛠",
            EventKind::ToolResult => "📎",
            EventKind::Status => "ℹ️",
            EventKind::ApprovalWait => "⚠️",
            EventKind::Error => "❌",
        };
        let label = event
            .tool_name
            .as_ref()
            .map(|tool| format!("{}:{tool}", event.label()))
            .unwrap_or_else(|| event.label().to_string());
        output.push_str(&format!(
            "{prefix} {label}: {}\n\n",
            truncate_end(&event.text, 1200)
        ));
    }
    output.trim_end().to_string()
}

pub fn screen(pane_id: &str, screen: &str) -> String {
    format!("Screen {pane_id}:\n{}", truncate_end(screen.trim(), 3500))
}

pub fn queue(prompts: &[QueuedPrompt]) -> String {
    if prompts.is_empty() {
        return "No pending or approved prompts.".to_string();
    }

    let mut output = String::from("Prompt queue:\n");
    for prompt in prompts {
        output.push_str(&format!(
            "{}. {} {} -> {}: {}\n",
            prompt.id,
            prompt_status_text(prompt.status),
            prompt.agent_kind,
            prompt.pane_id,
            truncate_end(&prompt.text, 160)
        ));
    }
    output
}

pub fn watches(watches: &[Watch]) -> String {
    if watches.is_empty() {
        return "No watches for this chat.".to_string();
    }

    let mut output = String::from("Watches:\n");
    for watch in watches {
        output.push_str(&format!(
            "- {} via {}:{}\n",
            watch.pane_id, watch.connector, watch.chat_id
        ));
    }
    output
}

pub fn queued_prompt(id: i64, require_confirmation: bool) -> String {
    if require_confirmation {
        format!("Queued prompt #{id}. Use /send {id} to approve or /cancel {id}.")
    } else {
        format!("Queued approved prompt #{id}. It will inject when the pane is idle.")
    }
}

fn session_label(session: &AgentSession) -> String {
    format!(
        "{}:{} {}",
        session.pane.session_name,
        session.pane.window_index,
        truncate_end(&session.pane.pane_title, 80)
    )
}

fn status_icon(status: &AgentStatusKind) -> &'static str {
    match status {
        AgentStatusKind::Idle => "🟢",
        AgentStatusKind::Running => "🟡",
        AgentStatusKind::WaitingApproval => "🟠",
        AgentStatusKind::Dead => "⚫",
        AgentStatusKind::Unknown => "⚪",
    }
}

fn status_text(status: &AgentStatusKind) -> &'static str {
    match status {
        AgentStatusKind::Idle => "idle",
        AgentStatusKind::Running => "running",
        AgentStatusKind::WaitingApproval => "waiting approval",
        AgentStatusKind::Dead => "dead",
        AgentStatusKind::Unknown => "unknown",
    }
}

fn prompt_status_text(status: PromptStatus) -> &'static str {
    match status {
        PromptStatus::Pending => "pending",
        PromptStatus::Approved => "approved",
        PromptStatus::Sent => "sent",
        PromptStatus::Canceled => "canceled",
    }
}
