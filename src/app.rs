use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::time::sleep;
use tracing::{error, info, warn};

use crate::agents::{AgentKind, AgentRegistry, AgentSession, AgentStatusKind};
use crate::commands::UserCommand;
use crate::config::Config;
use crate::connectors::signal::SignalConnector;
use crate::connectors::telegram::TelegramConnector;
use crate::connectors::{ChatConnector, IncomingCommand};
use crate::renderer;
use crate::state::{PromptStatus, QueuedPrompt, StateStore, Watch};
use crate::tmux::Tmux;

pub struct GatewayApp {
    pub config: Config,
    pub tmux: Tmux,
    pub registry: AgentRegistry,
    pub state: StateStore,
}

impl GatewayApp {
    pub fn new(config: Config) -> Result<Self> {
        let tmux = Tmux::new(&config.tmux);
        let state = StateStore::open(&config.state_path)?;
        Ok(Self {
            config,
            tmux,
            registry: AgentRegistry::default_adapters(),
            state,
        })
    }

    pub fn scan(&self) -> Result<Vec<AgentSession>> {
        let sessions = self.registry.scan(&self.tmux, &self.config)?;
        for session in &sessions {
            self.state.upsert_session(session)?;
        }
        Ok(sessions)
    }

    pub fn find_session(&self, id: &str) -> Result<AgentSession> {
        let sessions = self.scan()?;
        let pane_id = normalize_pane_id(id);
        sessions
            .into_iter()
            .find(|session| session.id == id || session.pane.pane_id == pane_id)
            .ok_or_else(|| anyhow!("session {id} not found"))
    }

    pub fn parse_tail(&self, id: &str, count: usize) -> Result<String> {
        let session = self.find_session(id)?;
        let Some(transcript) = session.transcript else {
            return Ok("No transcript matched for this pane.".to_string());
        };
        let adapter = self
            .registry
            .adapter(session.kind)
            .ok_or_else(|| anyhow!("no adapter for {}", session.kind))?;
        let events = adapter.parse_history(&transcript.path, Some(count))?;
        Ok(renderer::events_tail(&events))
    }

    pub fn screen(&self, id: &str) -> Result<String> {
        let session = self.find_session(id)?;
        let screen = self
            .tmux
            .capture_pane(&session.pane.pane_id, self.config.gateway.max_screen_lines)?;
        Ok(renderer::screen(&session.pane.pane_id, &screen))
    }

    pub fn queue_prompt(
        &self,
        id: &str,
        text: &str,
        requested_by: &str,
        approved: bool,
    ) -> Result<i64> {
        let session = self.find_session(id)?;
        self.state.enqueue_prompt(
            &session.pane.pane_id,
            session.kind,
            text,
            requested_by,
            approved,
        )
    }

    pub fn approve_prompt(&self, queue_id: i64, force: bool) -> Result<String> {
        let Some(prompt) = self.state.approve_prompt(queue_id)? else {
            return Ok(format!("Prompt #{queue_id} not found."));
        };

        if force {
            self.inject_prompt(&prompt)?;
            return Ok(format!(
                "Injected prompt #{} into {}.",
                prompt.id, prompt.pane_id
            ));
        }

        Ok(format!(
            "Approved prompt #{}. It will inject when {} is idle. Use /force {} to bypass.",
            prompt.id, prompt.pane_id, prompt.id
        ))
    }

    pub fn cancel_prompt(&self, queue_id: i64) -> Result<String> {
        match self.state.cancel_prompt(queue_id)? {
            Some(prompt) => Ok(format!("Canceled prompt #{}.", prompt.id)),
            None => Ok(format!("Prompt #{queue_id} not found.")),
        }
    }

    pub fn render_queue(&self) -> Result<String> {
        Ok(renderer::queue(&self.state.open_prompts()?))
    }

    pub fn flush_approved_prompts(&self) -> Result<Vec<QueuedPrompt>> {
        let sessions = self.scan()?;
        let by_pane = sessions
            .into_iter()
            .map(|session| (session.pane.pane_id.clone(), session))
            .collect::<HashMap<_, _>>();
        let mut sent = Vec::new();

        for prompt in self.state.prompts_by_status(PromptStatus::Approved)? {
            let Some(session) = by_pane.get(&prompt.pane_id) else {
                continue;
            };
            let can_inject = match session.status.kind {
                AgentStatusKind::Idle => true,
                AgentStatusKind::Unknown => self.config.gateway.inject_when_unknown,
                AgentStatusKind::Running
                | AgentStatusKind::WaitingApproval
                | AgentStatusKind::Dead => false,
            };
            if can_inject {
                self.inject_prompt(&prompt)?;
                sent.push(prompt);
            }
        }

        Ok(sent)
    }

    pub fn inject_prompt(&self, prompt: &QueuedPrompt) -> Result<()> {
        self.tmux
            .send_prompt(&prompt.pane_id, &prompt.text)
            .with_context(|| format!("failed to inject prompt #{}", prompt.id))?;
        self.state.mark_prompt_sent(prompt.id)?;
        Ok(())
    }

    pub fn handle_command(&self, incoming: &IncomingCommand) -> Result<String> {
        match &incoming.command {
            UserCommand::Help => Ok(renderer::help()),
            UserCommand::List => Ok(renderer::session_list(&self.scan()?)),
            UserCommand::Session { id } => Ok(renderer::session_card(&self.find_session(id)?)),
            UserCommand::Tail { id, count } => self.parse_tail(id, *count),
            UserCommand::Screen { id } => self.screen(id),
            UserCommand::Watch { id } => {
                let session = self.find_session(id)?;
                self.state.add_watch(
                    &incoming.connector,
                    &incoming.chat_id,
                    &session.pane.pane_id,
                )?;
                Ok(format!(
                    "Watching {}. Status changes will be sent here.",
                    session.pane.pane_id
                ))
            }
            UserCommand::Unwatch { id } => {
                let pane_id = normalize_pane_id(id);
                self.state
                    .remove_watch(&incoming.connector, &incoming.chat_id, &pane_id)?;
                Ok(format!("Stopped watching {pane_id}."))
            }
            UserCommand::Watches => Ok(renderer::watches(
                &self
                    .state
                    .watches_for_chat(&incoming.connector, &incoming.chat_id)?,
            )),
            UserCommand::Prompt { id, text } => {
                let approved = !self.config.gateway.require_prompt_confirmation;
                let queue_id = self.queue_prompt(id, text, &incoming.requester(), approved)?;
                Ok(renderer::queued_prompt(
                    queue_id,
                    self.config.gateway.require_prompt_confirmation,
                ))
            }
            UserCommand::Queue => self.render_queue(),
            UserCommand::Send { queue_id, force } => self.approve_prompt(*queue_id, *force),
            UserCommand::Cancel { queue_id } => self.cancel_prompt(*queue_id),
            UserCommand::Unknown { .. } => Ok(format!("Unknown command.\n\n{}", renderer::help())),
        }
    }

    pub async fn run_daemon(&self) -> Result<()> {
        let mut connectors = self.build_connectors()?;
        if connectors.is_empty() {
            warn!("no connectors enabled; daemon will only flush approved prompts");
        }

        loop {
            match self.flush_approved_prompts() {
                Ok(sent) => {
                    for prompt in sent {
                        info!("injected prompt #{} into {}", prompt.id, prompt.pane_id);
                    }
                }
                Err(err) => warn!("failed to flush approved prompts: {err:#}"),
            }

            match self.status_notifications() {
                Ok(notifications) => {
                    for notification in notifications {
                        for connector in &connectors {
                            if connector.name() == notification.watch.connector
                                && let Err(err) = connector
                                    .send_message(&notification.watch.chat_id, &notification.text)
                                    .await
                            {
                                warn!("watch notification send failed: {err:#}");
                            }
                        }
                    }
                }
                Err(err) => warn!("failed to build status notifications: {err:#}"),
            }

            for connector in &mut connectors {
                let connector_name = connector.name();
                let commands = match connector.poll().await {
                    Ok(commands) => commands,
                    Err(err) => {
                        warn!("{connector_name} poll failed: {err:#}");
                        continue;
                    }
                };

                for incoming in commands {
                    let response = match self.handle_command(&incoming) {
                        Ok(response) => response,
                        Err(err) => {
                            error!("command failed: {err:#}");
                            format!("Error: {err:#}")
                        }
                    };
                    if let Err(err) = connector.send_message(&incoming.chat_id, &response).await {
                        warn!("{connector_name} send failed: {err:#}");
                    }
                }
            }

            if let Some(offset) = connectors
                .iter()
                .find_map(|connector| connector.as_any_telegram_offset())
            {
                let _ = self.state.set_kv("telegram.offset", &offset.to_string());
            }

            sleep(Duration::from_millis(self.config.poll_interval_ms)).await;
        }
    }

    fn build_connectors(&self) -> Result<Vec<Box<dyn RuntimeConnector>>> {
        let mut connectors: Vec<Box<dyn RuntimeConnector>> = Vec::new();
        if self.config.connectors.telegram.enabled {
            let offset = self
                .state
                .get_kv("telegram.offset")?
                .and_then(|text| text.parse().ok());
            connectors.push(Box::new(TelegramRuntimeConnector(TelegramConnector::new(
                self.config.connectors.telegram.clone(),
                offset,
            ))));
        }
        if self.config.connectors.signal.enabled {
            connectors.push(Box::new(SignalRuntimeConnector(SignalConnector::new(
                self.config.connectors.signal.clone(),
            ))));
        }
        Ok(connectors)
    }

    fn status_notifications(&self) -> Result<Vec<StatusNotification>> {
        let sessions = self.scan()?;
        let mut notifications = Vec::new();
        for session in sessions {
            let key = format!("session-status.{}", session.pane.pane_id);
            let status = status_key(&session.status.kind);
            let previous = self.state.get_kv(&key)?;
            self.state.set_kv(&key, status)?;

            if previous.as_deref() == Some(status) {
                continue;
            }

            for watch in self.state.watches_for_pane(&session.pane.pane_id)? {
                notifications.push(StatusNotification {
                    watch,
                    text: format!(
                        "Status changed: {} is now {}.\n{}",
                        session.pane.pane_id,
                        status,
                        renderer::session_card(&session)
                    ),
                });
            }
        }
        Ok(notifications)
    }
}

struct StatusNotification {
    watch: Watch,
    text: String,
}

pub fn normalize_pane_id(id: &str) -> String {
    if id.starts_with('%') {
        id.to_string()
    } else {
        format!("%{id}")
    }
}

pub fn transcript_path_for_session(session: &AgentSession) -> Option<PathBuf> {
    session
        .transcript
        .as_ref()
        .map(|transcript| transcript.path.clone())
}

fn status_key(status: &AgentStatusKind) -> &'static str {
    match status {
        AgentStatusKind::Idle => "idle",
        AgentStatusKind::Running => "running",
        AgentStatusKind::WaitingApproval => "waiting_approval",
        AgentStatusKind::Dead => "dead",
        AgentStatusKind::Unknown => "unknown",
    }
}

#[async_trait::async_trait]
trait RuntimeConnector: Send {
    fn name(&self) -> &'static str;
    async fn poll(&mut self) -> Result<Vec<IncomingCommand>>;
    async fn send_message(&self, chat_id: &str, text: &str) -> Result<()>;
    fn as_any_telegram_offset(&self) -> Option<i64> {
        None
    }
}

struct TelegramRuntimeConnector(TelegramConnector);

#[async_trait::async_trait]
impl RuntimeConnector for TelegramRuntimeConnector {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    async fn poll(&mut self) -> Result<Vec<IncomingCommand>> {
        self.0.poll().await
    }

    async fn send_message(&self, chat_id: &str, text: &str) -> Result<()> {
        self.0.send_message(chat_id, text).await
    }

    fn as_any_telegram_offset(&self) -> Option<i64> {
        self.0.offset()
    }
}

struct SignalRuntimeConnector(SignalConnector);

#[async_trait::async_trait]
impl RuntimeConnector for SignalRuntimeConnector {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    async fn poll(&mut self) -> Result<Vec<IncomingCommand>> {
        self.0.poll().await
    }

    async fn send_message(&self, chat_id: &str, text: &str) -> Result<()> {
        self.0.send_message(chat_id, text).await
    }
}

impl AgentKind {
    pub fn from_session(session: &AgentSession) -> AgentKind {
        session.kind
    }
}
