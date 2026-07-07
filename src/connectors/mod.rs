use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::commands::UserCommand;

pub mod signal;
pub mod telegram;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingCommand {
    pub connector: String,
    pub chat_id: String,
    pub user_id: Option<String>,
    pub text: String,
    pub command: UserCommand,
}

impl IncomingCommand {
    pub fn new(
        connector: impl Into<String>,
        chat_id: impl Into<String>,
        user_id: Option<String>,
        text: impl Into<String>,
    ) -> Self {
        let text = text.into();
        Self {
            connector: connector.into(),
            chat_id: chat_id.into(),
            user_id,
            command: UserCommand::parse(&text),
            text,
        }
    }

    pub fn requester(&self) -> String {
        self.user_id
            .as_ref()
            .map(|user| format!("{}:{}:{}", self.connector, self.chat_id, user))
            .unwrap_or_else(|| format!("{}:{}", self.connector, self.chat_id))
    }
}

#[async_trait]
pub trait ChatConnector: Send {
    fn name(&self) -> &'static str;

    async fn poll(&mut self) -> Result<Vec<IncomingCommand>>;

    async fn send_message(&self, chat_id: &str, text: &str) -> Result<()>;
}

pub fn chunk_message(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if current.chars().count() + line.chars().count() + 1 > max_chars && !current.is_empty() {
            chunks.push(current.trim_end().to_string());
            current.clear();
        }
        current.push_str(line);
        current.push('\n');
    }
    if !current.trim().is_empty() {
        chunks.push(current.trim_end().to_string());
    }
    chunks
}
