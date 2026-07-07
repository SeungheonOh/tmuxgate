use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agents::AgentKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    UserPrompt,
    AssistantMessage,
    ToolCall,
    ToolResult,
    Status,
    ApprovalWait,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedEvent {
    pub kind: EventKind,
    pub agent: AgentKind,
    pub timestamp: Option<DateTime<Utc>>,
    pub text: String,
    pub tool_name: Option<String>,
    pub is_error: bool,
}

impl NormalizedEvent {
    pub fn new(agent: AgentKind, kind: EventKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            agent,
            timestamp: None,
            text: text.into(),
            tool_name: None,
            is_error: false,
        }
    }

    pub fn with_timestamp(mut self, timestamp: Option<DateTime<Utc>>) -> Self {
        self.timestamp = timestamp;
        self
    }

    pub fn with_tool(mut self, tool_name: impl Into<String>) -> Self {
        self.tool_name = Some(tool_name.into());
        self
    }

    pub fn with_error(mut self, is_error: bool) -> Self {
        self.is_error = is_error;
        self
    }

    pub fn label(&self) -> &'static str {
        match self.kind {
            EventKind::UserPrompt => "user",
            EventKind::AssistantMessage => "assistant",
            EventKind::ToolCall => "tool",
            EventKind::ToolResult => "result",
            EventKind::Status => "status",
            EventKind::ApprovalWait => "approval",
            EventKind::Error => "error",
        }
    }
}
