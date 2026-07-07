use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::agents::{AgentKind, AgentSession, AgentStatusKind};

#[derive(Debug)]
pub struct StateStore {
    conn: Connection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedPrompt {
    pub id: i64,
    pub pane_id: String,
    pub agent_kind: AgentKind,
    pub text: String,
    pub status: PromptStatus,
    pub requested_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watch {
    pub connector: String,
    pub chat_id: String,
    pub pane_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptStatus {
    Pending,
    Approved,
    Sent,
    Canceled,
}

impl StateStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open sqlite {}", path.display()))?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO kv(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_kv(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM kv WHERE key = ?1", params![key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(Into::into)
    }

    pub fn upsert_session(&self, session: &AgentSession) -> Result<()> {
        self.conn.execute(
            "INSERT INTO session_bindings(
                pane_id, agent_kind, transcript_path, session_id, cwd, status, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(pane_id) DO UPDATE SET
                agent_kind = excluded.agent_kind,
                transcript_path = excluded.transcript_path,
                session_id = excluded.session_id,
                cwd = excluded.cwd,
                status = excluded.status,
                updated_at = excluded.updated_at",
            params![
                session.pane.pane_id,
                session.kind.to_string(),
                session
                    .transcript
                    .as_ref()
                    .map(|transcript| transcript.path.to_string_lossy().to_string()),
                session
                    .transcript
                    .as_ref()
                    .and_then(|transcript| transcript.session_id.clone()),
                session
                    .transcript
                    .as_ref()
                    .and_then(|transcript| transcript.cwd.as_ref())
                    .map(|cwd| cwd.to_string_lossy().to_string()),
                status_to_str(&session.status.kind),
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn enqueue_prompt(
        &self,
        pane_id: &str,
        agent_kind: AgentKind,
        text: &str,
        requested_by: &str,
        approved: bool,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO prompt_queue(
                pane_id, agent_kind, text, status, requested_by, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                pane_id,
                agent_kind.to_string(),
                text,
                if approved { "approved" } else { "pending" },
                requested_by,
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn approve_prompt(&self, id: i64) -> Result<Option<QueuedPrompt>> {
        self.conn.execute(
            "UPDATE prompt_queue SET status = 'approved' WHERE id = ?1 AND status = 'pending'",
            params![id],
        )?;
        self.prompt(id)
    }

    pub fn cancel_prompt(&self, id: i64) -> Result<Option<QueuedPrompt>> {
        self.conn.execute(
            "UPDATE prompt_queue SET status = 'canceled' WHERE id = ?1 AND status IN ('pending', 'approved')",
            params![id],
        )?;
        self.prompt(id)
    }

    pub fn mark_prompt_sent(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE prompt_queue SET status = 'sent', sent_at = ?2 WHERE id = ?1",
            params![id, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn prompt(&self, id: i64) -> Result<Option<QueuedPrompt>> {
        self.conn
            .query_row(
                "SELECT id, pane_id, agent_kind, text, status, requested_by, created_at
                 FROM prompt_queue WHERE id = ?1",
                params![id],
                row_to_prompt,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn prompts_by_status(&self, status: PromptStatus) -> Result<Vec<QueuedPrompt>> {
        let mut statement = self.conn.prepare(
            "SELECT id, pane_id, agent_kind, text, status, requested_by, created_at
             FROM prompt_queue WHERE status = ?1 ORDER BY id ASC",
        )?;
        let rows = statement.query_map(params![prompt_status_to_str(status)], row_to_prompt)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn open_prompts(&self) -> Result<Vec<QueuedPrompt>> {
        let mut statement = self.conn.prepare(
            "SELECT id, pane_id, agent_kind, text, status, requested_by, created_at
             FROM prompt_queue WHERE status IN ('pending', 'approved') ORDER BY id ASC",
        )?;
        let rows = statement.query_map([], row_to_prompt)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn add_watch(&self, connector: &str, chat_id: &str, pane_id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO watches(connector, chat_id, pane_id, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(connector, chat_id, pane_id) DO NOTHING",
            params![connector, chat_id, pane_id, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn remove_watch(&self, connector: &str, chat_id: &str, pane_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM watches WHERE connector = ?1 AND chat_id = ?2 AND pane_id = ?3",
            params![connector, chat_id, pane_id],
        )?;
        Ok(())
    }

    pub fn watches_for_chat(&self, connector: &str, chat_id: &str) -> Result<Vec<Watch>> {
        let mut statement = self.conn.prepare(
            "SELECT connector, chat_id, pane_id
             FROM watches WHERE connector = ?1 AND chat_id = ?2
             ORDER BY pane_id ASC",
        )?;
        let rows = statement.query_map(params![connector, chat_id], row_to_watch)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn watches_for_pane(&self, pane_id: &str) -> Result<Vec<Watch>> {
        let mut statement = self.conn.prepare(
            "SELECT connector, chat_id, pane_id
             FROM watches WHERE pane_id = ?1
             ORDER BY connector, chat_id",
        )?;
        let rows = statement.query_map(params![pane_id], row_to_watch)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn get_read_offset(&self, transcript_path: &Path) -> Result<u64> {
        self.conn
            .query_row(
                "SELECT offset FROM read_offsets WHERE transcript_path = ?1",
                params![transcript_path.to_string_lossy().to_string()],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map(|value| value.unwrap_or_default().max(0) as u64)
            .map_err(Into::into)
    }

    pub fn set_read_offset(&self, transcript_path: &Path, offset: u64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO read_offsets(transcript_path, offset, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(transcript_path) DO UPDATE SET
                offset = excluded.offset,
                updated_at = excluded.updated_at",
            params![
                transcript_path.to_string_lossy().to_string(),
                offset as i64,
                Utc::now().to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS kv (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS session_bindings (
                pane_id TEXT PRIMARY KEY,
                agent_kind TEXT NOT NULL,
                transcript_path TEXT,
                session_id TEXT,
                cwd TEXT,
                status TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS read_offsets (
                transcript_path TEXT PRIMARY KEY,
                offset INTEGER NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS prompt_queue (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                pane_id TEXT NOT NULL,
                agent_kind TEXT NOT NULL,
                text TEXT NOT NULL,
                status TEXT NOT NULL,
                requested_by TEXT NOT NULL,
                created_at TEXT NOT NULL,
                sent_at TEXT
            );

            CREATE TABLE IF NOT EXISTS watches (
                connector TEXT NOT NULL,
                chat_id TEXT NOT NULL,
                pane_id TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY(connector, chat_id, pane_id)
            );
            ",
        )?;
        Ok(())
    }
}

fn row_to_watch(row: &rusqlite::Row<'_>) -> rusqlite::Result<Watch> {
    Ok(Watch {
        connector: row.get(0)?,
        chat_id: row.get(1)?,
        pane_id: row.get(2)?,
    })
}

fn row_to_prompt(row: &rusqlite::Row<'_>) -> rusqlite::Result<QueuedPrompt> {
    let agent_kind_text: String = row.get(2)?;
    let status_text: String = row.get(4)?;
    let created_at_text: String = row.get(6)?;
    let agent_kind = agent_kind_text
        .parse()
        .map_err(|_| rusqlite::Error::InvalidQuery)?;
    let status = parse_prompt_status(&status_text).ok_or(rusqlite::Error::InvalidQuery)?;
    let created_at = DateTime::parse_from_rfc3339(&created_at_text)
        .map_err(|_| rusqlite::Error::InvalidQuery)?
        .with_timezone(&Utc);
    Ok(QueuedPrompt {
        id: row.get(0)?,
        pane_id: row.get(1)?,
        agent_kind,
        text: row.get(3)?,
        status,
        requested_by: row.get(5)?,
        created_at,
    })
}

fn status_to_str(status: &AgentStatusKind) -> &'static str {
    match status {
        AgentStatusKind::Idle => "idle",
        AgentStatusKind::Running => "running",
        AgentStatusKind::WaitingApproval => "waiting_approval",
        AgentStatusKind::Dead => "dead",
        AgentStatusKind::Unknown => "unknown",
    }
}

fn prompt_status_to_str(status: PromptStatus) -> &'static str {
    match status {
        PromptStatus::Pending => "pending",
        PromptStatus::Approved => "approved",
        PromptStatus::Sent => "sent",
        PromptStatus::Canceled => "canceled",
    }
}

fn parse_prompt_status(text: &str) -> Option<PromptStatus> {
    match text {
        "pending" => Some(PromptStatus::Pending),
        "approved" => Some(PromptStatus::Approved),
        "sent" => Some(PromptStatus::Sent),
        "canceled" => Some(PromptStatus::Canceled),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queues_and_approves_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let store = StateStore::open(&temp.path().join("state.sqlite3")).unwrap();
        let id = store
            .enqueue_prompt("%1", AgentKind::Codex, "hello", "test", false)
            .unwrap();
        let prompt = store.approve_prompt(id).unwrap().unwrap();
        assert_eq!(prompt.status, PromptStatus::Approved);
    }
}
