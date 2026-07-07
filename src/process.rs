use std::collections::{HashMap, VecDeque};
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub command: String,
    pub args: String,
}

pub fn load_process_table() -> Result<Vec<ProcessInfo>> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,ppid=,comm=,args="])
        .output()
        .context("failed to run ps")?;

    if !output.status.success() {
        return Ok(Vec::new());
    }

    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_ps_line)
        .collect())
}

pub fn descendants(processes: &[ProcessInfo], root_pid: u32) -> Vec<ProcessInfo> {
    let mut by_parent: HashMap<u32, Vec<&ProcessInfo>> = HashMap::new();
    for process in processes {
        by_parent.entry(process.ppid).or_default().push(process);
    }

    let mut result = Vec::new();
    let mut queue = VecDeque::from([root_pid]);
    while let Some(parent) = queue.pop_front() {
        for child in by_parent.get(&parent).into_iter().flatten() {
            result.push((*child).clone());
            queue.push_back(child.pid);
        }
    }
    result
}

pub fn process_text(processes: &[ProcessInfo]) -> String {
    processes
        .iter()
        .map(|process| format!("{} {}", process.command, process.args))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_ps_line(line: &str) -> Option<ProcessInfo> {
    let fields = line
        .trim()
        .splitn(4, char::is_whitespace)
        .collect::<Vec<_>>();
    if fields.len() < 3 {
        return None;
    }
    Some(ProcessInfo {
        pid: fields[0].parse().ok()?,
        ppid: fields[1].parse().ok()?,
        command: fields[2].to_string(),
        args: fields.get(3).copied().unwrap_or_default().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ps_line() {
        let process = parse_ps_line("123 1 /bin/zsh zsh -l").unwrap();
        assert_eq!(process.pid, 123);
        assert_eq!(process.ppid, 1);
        assert_eq!(process.command, "/bin/zsh");
        assert_eq!(process.args, "zsh -l");
    }
}
