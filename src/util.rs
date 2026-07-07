use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use directories::BaseDirs;
use serde_json::Value;
use walkdir::WalkDir;

pub fn home_dir() -> PathBuf {
    BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_path_buf())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_state_path() -> PathBuf {
    BaseDirs::new()
        .and_then(|dirs| {
            dirs.data_local_dir()
                .parent()
                .map(|path| path.to_path_buf())
        })
        .unwrap_or_else(|| home_dir().join(".local").join("share"))
        .join("tmuxgate")
        .join("state.sqlite3")
}

pub fn expand_tilde(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    let text = path.to_string_lossy();
    if text == "~" {
        return home_dir();
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    path.to_path_buf()
}

pub fn modified_at(path: &Path) -> Option<DateTime<Utc>> {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

pub fn sorted_jsonl_files(root: &Path, limit: usize) -> Vec<PathBuf> {
    if !root.exists() {
        return Vec::new();
    }

    let mut files = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .map(|entry| {
            let modified = std::fs::metadata(entry.path())
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (entry.path().to_path_buf(), modified)
        })
        .collect::<Vec<_>>();

    files.sort_by(|left, right| right.1.cmp(&left.1));
    files
        .into_iter()
        .take(limit)
        .map(|(path, _)| path)
        .collect()
}

pub fn read_jsonl_prefix(path: &Path, lines: usize) -> Result<Vec<Value>> {
    let file =
        std::fs::File::open(path).with_context(|| format!("failed to read {}", path.display()))?;
    let reader = BufReader::new(file);
    Ok(reader
        .lines()
        .take(lines)
        .filter_map(|line| {
            line.ok()
                .and_then(|line| serde_json::from_str::<Value>(&line).ok())
        })
        .collect())
}

pub fn truncate_middle(text: &str, max_chars: usize) -> String {
    let char_count = text.chars().count();
    if char_count <= max_chars {
        return text.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }

    let keep = max_chars.saturating_sub(1);
    let left = keep / 2;
    let right = keep - left;
    let prefix = text.chars().take(left).collect::<String>();
    let suffix = text
        .chars()
        .rev()
        .take(right)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    format!("{prefix}…{suffix}")
}

pub fn truncate_end(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    format!("{}…", text.chars().take(keep).collect::<String>())
}

pub fn clean_text(text: &str) -> String {
    text.replace('\r', "")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

pub fn path_relationship_score(candidate: Option<&Path>, pane_cwd: &Path) -> i64 {
    let Some(candidate) = candidate else {
        return 0;
    };

    if candidate == pane_cwd {
        return 120;
    }
    if candidate.starts_with(pane_cwd) || pane_cwd.starts_with(candidate) {
        return 70;
    }
    if candidate.file_name() == pane_cwd.file_name() {
        return 25;
    }
    0
}

pub fn parse_timestamp(value: Option<&Value>) -> Option<DateTime<Utc>> {
    value
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn json_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}
