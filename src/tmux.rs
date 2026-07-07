use std::process::Command;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::config::TmuxConfig;

const SEP: char = '\u{1f}';

#[derive(Debug, Clone)]
pub struct Tmux {
    socket_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pane {
    pub session_name: String,
    pub window_index: String,
    pub window_name: String,
    pub pane_index: String,
    pub pane_id: String,
    pub pane_pid: u32,
    pub pane_current_command: String,
    pub pane_current_path: String,
    pub pane_dead: bool,
    pub pane_active: bool,
    pub pane_title: String,
}

impl Tmux {
    pub fn new(config: &TmuxConfig) -> Self {
        Self {
            socket_name: config.socket_name.clone(),
        }
    }

    pub fn list_panes(&self) -> Result<Vec<Pane>> {
        let format = [
            "#{session_name}",
            "#{window_index}",
            "#{window_name}",
            "#{pane_index}",
            "#{pane_id}",
            "#{pane_pid}",
            "#{pane_current_command}",
            "#{pane_current_path}",
            "#{pane_dead}",
            "#{pane_active}",
            "#{pane_title}",
        ]
        .join(&SEP.to_string());
        let output = self.run(["list-panes", "-a", "-F", &format])?;
        Ok(output
            .lines()
            .filter_map(parse_pane_line)
            .collect::<Vec<_>>())
    }

    pub fn capture_pane(&self, pane_id: &str, history_lines: usize) -> Result<String> {
        let start = format!("-{history_lines}");
        self.run(["capture-pane", "-p", "-J", "-S", &start, "-t", pane_id])
    }

    pub fn pane_option(&self, pane_id: &str, option: &str) -> Option<String> {
        self.run(["show-options", "-p", "-v", "-t", pane_id, option])
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    }

    pub fn send_prompt(&self, pane_id: &str, text: &str) -> Result<()> {
        let buffer_name = format!(
            "tmuxgate_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        );
        self.run(["set-buffer", "-b", &buffer_name, "--", text])
            .context("failed to set tmux paste buffer")?;
        self.run(["paste-buffer", "-t", pane_id, "-b", &buffer_name])
            .context("failed to paste prompt into tmux pane")?;
        self.run(["send-keys", "-t", pane_id, "Enter"])
            .context("failed to press Enter in tmux pane")?;
        let _ = self.run(["delete-buffer", "-b", &buffer_name]);
        Ok(())
    }

    fn run<const N: usize>(&self, args: [&str; N]) -> Result<String> {
        let mut command = Command::new("tmux");
        if let Some(socket_name) = &self.socket_name {
            command.args(["-L", socket_name]);
        }
        command.args(args);
        let output = command.output().context("failed to execute tmux")?;
        if !output.status.success() {
            return Err(anyhow!(
                "tmux exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

fn parse_pane_line(line: &str) -> Option<Pane> {
    let fields = line.split(SEP).collect::<Vec<_>>();
    if fields.len() != 11 {
        return None;
    }

    Some(Pane {
        session_name: fields[0].to_string(),
        window_index: fields[1].to_string(),
        window_name: fields[2].to_string(),
        pane_index: fields[3].to_string(),
        pane_id: fields[4].to_string(),
        pane_pid: fields[5].parse().ok()?,
        pane_current_command: fields[6].to_string(),
        pane_current_path: fields[7].to_string(),
        pane_dead: fields[8] == "1",
        pane_active: fields[9] == "1",
        pane_title: fields[10].to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tmux_pane_line() {
        let line = [
            "repo",
            "1",
            "codex",
            "0",
            "%42",
            "123",
            "codex",
            "/tmp/repo",
            "0",
            "1",
            "repo",
        ]
        .join(&SEP.to_string());

        let pane = parse_pane_line(&line).unwrap();
        assert_eq!(pane.pane_id, "%42");
        assert_eq!(pane.pane_pid, 123);
        assert!(pane.pane_active);
    }
}
