use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserCommand {
    Help,
    List,
    Session { id: String },
    Tail { id: String, count: usize },
    Screen { id: String },
    Watch { id: String },
    Unwatch { id: String },
    Watches,
    Prompt { id: String, text: String },
    Queue,
    Send { queue_id: i64, force: bool },
    Cancel { queue_id: i64 },
    Unknown { text: String },
}

impl UserCommand {
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        let Some(rest) = text.strip_prefix('/') else {
            return Self::Unknown {
                text: text.to_string(),
            };
        };

        let mut split = rest.splitn(2, char::is_whitespace);
        let command = split.next().unwrap_or_default();
        let args = split.next().unwrap_or_default().trim();

        match command {
            "help" | "start" => Self::Help,
            "ls" | "list" => Self::List,
            "s" | "session" => one_id(args)
                .map(|id| Self::Session { id })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            "tail" => {
                let parts = args.split_whitespace().collect::<Vec<_>>();
                if parts.is_empty() {
                    return Self::Unknown {
                        text: text.to_string(),
                    };
                }
                Self::Tail {
                    id: parts[0].to_string(),
                    count: parts
                        .get(1)
                        .and_then(|count| count.parse().ok())
                        .unwrap_or(12),
                }
            }
            "screen" => one_id(args)
                .map(|id| Self::Screen { id })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            "watch" => one_id(args)
                .map(|id| Self::Watch { id })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            "unwatch" => one_id(args)
                .map(|id| Self::Unwatch { id })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            "watches" => Self::Watches,
            "prompt" => {
                let mut parts = args.splitn(2, char::is_whitespace);
                match (parts.next(), parts.next()) {
                    (Some(id), Some(prompt)) if !prompt.trim().is_empty() => Self::Prompt {
                        id: id.to_string(),
                        text: prompt.trim().to_string(),
                    },
                    _ => Self::Unknown {
                        text: text.to_string(),
                    },
                }
            }
            "queue" => Self::Queue,
            "send" => parse_queue_id(args)
                .map(|queue_id| Self::Send {
                    queue_id,
                    force: false,
                })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            "force" | "send!" => parse_queue_id(args)
                .map(|queue_id| Self::Send {
                    queue_id,
                    force: true,
                })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            "cancel" => parse_queue_id(args)
                .map(|queue_id| Self::Cancel { queue_id })
                .unwrap_or_else(|| Self::Unknown {
                    text: text.to_string(),
                }),
            _ => Self::Unknown {
                text: text.to_string(),
            },
        }
    }
}

fn one_id(args: &str) -> Option<String> {
    args.split_whitespace().next().map(ToString::to_string)
}

fn parse_queue_id(args: &str) -> Option<i64> {
    args.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prompt_command() {
        assert_eq!(
            UserCommand::parse("/prompt 12 hello world"),
            UserCommand::Prompt {
                id: "12".to_string(),
                text: "hello world".to_string()
            }
        );
    }
}
