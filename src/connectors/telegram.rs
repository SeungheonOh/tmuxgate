use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::config::TelegramConfig;
use crate::connectors::{ChatConnector, IncomingCommand, chunk_message};

pub struct TelegramConnector {
    config: TelegramConfig,
    client: Client,
    offset: Option<i64>,
}

impl TelegramConnector {
    pub fn new(config: TelegramConfig, offset: Option<i64>) -> Self {
        Self {
            config,
            client: Client::new(),
            offset,
        }
    }

    pub fn offset(&self) -> Option<i64> {
        self.offset
    }

    fn api_url(&self, method: &str) -> String {
        format!(
            "{}/bot{}/{}",
            self.config.api_base.trim_end_matches('/'),
            self.config.token,
            method
        )
    }

    fn allowed(&self, chat_id: i64) -> bool {
        self.config.allowed_chat_ids.is_empty() || self.config.allowed_chat_ids.contains(&chat_id)
    }
}

#[async_trait]
impl ChatConnector for TelegramConnector {
    fn name(&self) -> &'static str {
        "telegram"
    }

    async fn poll(&mut self) -> Result<Vec<IncomingCommand>> {
        if self.config.token.is_empty() {
            return Ok(Vec::new());
        }

        let mut request = self
            .client
            .get(self.api_url("getUpdates"))
            .query(&[("timeout", self.config.long_poll_timeout_secs.to_string())]);
        if let Some(offset) = self.offset {
            request = request.query(&[("offset", offset.to_string())]);
        }

        let response = request
            .send()
            .await
            .context("telegram getUpdates failed")?
            .error_for_status()
            .context("telegram getUpdates returned error")?
            .json::<TelegramResponse<Vec<Update>>>()
            .await
            .context("telegram getUpdates JSON decode failed")?;

        let mut commands = Vec::new();
        for update in response.result {
            self.offset = Some(update.update_id + 1);

            if let Some(message) = update.message {
                if let (Some(text), Some(chat_id)) =
                    (message.text, message.chat.map(|chat| chat.id))
                {
                    if self.allowed(chat_id) {
                        commands.push(IncomingCommand::new(
                            "telegram",
                            chat_id.to_string(),
                            message.from.map(|from| from.id.to_string()),
                            text,
                        ));
                    }
                }
            }

            if let Some(callback) = update.callback_query {
                if let Some(message) = callback.message {
                    if let Some(chat) = message.chat {
                        let chat_id = chat.id;
                        if self.allowed(chat_id) {
                            let text = callback_data_to_command(&callback.data.unwrap_or_default());
                            commands.push(IncomingCommand::new(
                                "telegram",
                                chat_id.to_string(),
                                callback.from.map(|from| from.id.to_string()),
                                text,
                            ));
                        }
                    }
                }
                if let Some(callback_id) = callback.id {
                    let _ = self
                        .client
                        .post(self.api_url("answerCallbackQuery"))
                        .json(&serde_json::json!({"callback_query_id": callback_id}))
                        .send()
                        .await;
                }
            }
        }

        Ok(commands)
    }

    async fn send_message(&self, chat_id: &str, text: &str) -> Result<()> {
        for chunk in chunk_message(text, 3900) {
            self.client
                .post(self.api_url("sendMessage"))
                .json(&SendMessageRequest {
                    chat_id,
                    text: &chunk,
                    disable_web_page_preview: true,
                })
                .send()
                .await
                .context("telegram sendMessage failed")?
                .error_for_status()
                .context("telegram sendMessage returned error")?;
        }
        Ok(())
    }
}

fn callback_data_to_command(data: &str) -> String {
    if let Some(id) = data.strip_prefix("s:") {
        format!("/s {id}")
    } else if let Some(id) = data.strip_prefix("tail:") {
        format!("/tail {id}")
    } else if let Some(id) = data.strip_prefix("screen:") {
        format!("/screen {id}")
    } else {
        data.to_string()
    }
}

#[derive(Debug, Deserialize)]
struct TelegramResponse<T> {
    result: T,
}

#[derive(Debug, Deserialize)]
struct Update {
    update_id: i64,
    message: Option<Message>,
    callback_query: Option<CallbackQuery>,
}

#[derive(Debug, Deserialize)]
struct CallbackQuery {
    id: Option<String>,
    from: Option<User>,
    message: Option<Message>,
    data: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Message {
    chat: Option<Chat>,
    from: Option<User>,
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Chat {
    id: i64,
}

#[derive(Debug, Deserialize)]
struct User {
    id: i64,
}

#[derive(Debug, Serialize)]
struct SendMessageRequest<'a> {
    chat_id: &'a str,
    text: &'a str,
    disable_web_page_preview: bool,
}
