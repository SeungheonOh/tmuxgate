use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::util::{default_state_path, expand_tilde, home_dir};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub poll_interval_ms: u64,
    pub state_path: PathBuf,
    pub codex_home: Option<PathBuf>,
    pub claude_home: Option<PathBuf>,
    pub tmux: TmuxConfig,
    pub gateway: GatewayConfig,
    pub connectors: ConnectorsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TmuxConfig {
    pub socket_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GatewayConfig {
    pub require_prompt_confirmation: bool,
    pub max_screen_lines: usize,
    pub tail_messages: usize,
    pub transcript_scan_limit: usize,
    pub running_mtime_secs: i64,
    pub inject_when_unknown: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ConnectorsConfig {
    pub telegram: TelegramConfig,
    pub signal: SignalConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramConfig {
    pub enabled: bool,
    pub token: String,
    pub api_base: String,
    pub allowed_chat_ids: Vec<i64>,
    pub long_poll_timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SignalConfig {
    pub enabled: bool,
    pub signal_cli_path: String,
    pub account: String,
    pub recipients: Vec<String>,
    pub receive_timeout_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            poll_interval_ms: 2500,
            state_path: default_state_path(),
            codex_home: std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| Some(home_dir().join(".codex"))),
            claude_home: Some(home_dir().join(".claude")),
            tmux: TmuxConfig::default(),
            gateway: GatewayConfig::default(),
            connectors: ConnectorsConfig::default(),
        }
    }
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            require_prompt_confirmation: true,
            max_screen_lines: 120,
            tail_messages: 12,
            transcript_scan_limit: 300,
            running_mtime_secs: 12,
            inject_when_unknown: false,
        }
    }
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            token: String::new(),
            api_base: "https://api.telegram.org".to_string(),
            allowed_chat_ids: Vec::new(),
            long_poll_timeout_secs: 20,
        }
    }
}

impl Default for SignalConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            signal_cli_path: "signal-cli".to_string(),
            account: String::new(),
            recipients: Vec::new(),
            receive_timeout_secs: 3,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut config = if let Some(path) = path {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read config {}", path.display()))?;
            toml::from_str::<Config>(&text)
                .with_context(|| format!("failed to parse config {}", path.display()))?
        } else {
            Self::default()
        };
        config.normalize_paths();
        Ok(config)
    }

    pub fn write_example(path: &Path) -> Result<()> {
        let config = Self::default();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        std::fs::write(path, toml::to_string_pretty(&config)?)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }

    pub fn normalize_paths(&mut self) {
        self.state_path = expand_tilde(&self.state_path);
        self.codex_home = self.codex_home.as_ref().map(expand_tilde);
        self.claude_home = self.claude_home.as_ref().map(expand_tilde);
        if self
            .tmux
            .socket_name
            .as_ref()
            .is_some_and(|socket| socket.trim().is_empty())
        {
            self.tmux.socket_name = None;
        }
    }

    pub fn codex_home(&self) -> PathBuf {
        self.codex_home
            .clone()
            .unwrap_or_else(|| home_dir().join(".codex"))
    }

    pub fn claude_home(&self) -> PathBuf {
        self.claude_home
            .clone()
            .unwrap_or_else(|| home_dir().join(".claude"))
    }
}
