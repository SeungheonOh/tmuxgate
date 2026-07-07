use std::process::Command;

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::Value;

use crate::config::SignalConfig;
use crate::connectors::{ChatConnector, IncomingCommand, chunk_message};

pub struct SignalConnector {
    config: SignalConfig,
}

impl SignalConnector {
    pub fn new(config: SignalConfig) -> Self {
        Self { config }
    }

    fn allowed(&self, sender: &str) -> bool {
        self.config.recipients.is_empty()
            || self.config.recipients.iter().any(|item| item == sender)
    }
}

#[async_trait]
impl ChatConnector for SignalConnector {
    fn name(&self) -> &'static str {
        "signal"
    }

    async fn poll(&mut self) -> Result<Vec<IncomingCommand>> {
        if self.config.account.is_empty() {
            return Ok(Vec::new());
        }

        let output = Command::new(&self.config.signal_cli_path)
            .args([
                "-u",
                &self.config.account,
                "receive",
                "--output=json",
                "--timeout",
                &self.config.receive_timeout_secs.to_string(),
            ])
            .output()
            .context("failed to run signal-cli receive")?;

        if !output.status.success() {
            return Ok(Vec::new());
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut commands = Vec::new();
        for line in stdout.lines() {
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let sender = value
                .pointer("/envelope/source")
                .and_then(Value::as_str)
                .or_else(|| {
                    value
                        .pointer("/envelope/sourceNumber")
                        .and_then(Value::as_str)
                })
                .unwrap_or_default();
            let message = value
                .pointer("/envelope/dataMessage/message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !sender.is_empty() && !message.is_empty() && self.allowed(sender) {
                commands.push(IncomingCommand::new(
                    "signal",
                    sender.to_string(),
                    Some(sender.to_string()),
                    message.to_string(),
                ));
            }
        }
        Ok(commands)
    }

    async fn send_message(&self, chat_id: &str, text: &str) -> Result<()> {
        for chunk in chunk_message(text, 3900) {
            Command::new(&self.config.signal_cli_path)
                .args(["-u", &self.config.account, "send", "-m", &chunk, chat_id])
                .status()
                .context("failed to run signal-cli send")?;
        }
        Ok(())
    }
}
