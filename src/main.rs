use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use tmuxgate::app::GatewayApp;
use tmuxgate::config::Config;
use tmuxgate::connectors::IncomingCommand;
use tmuxgate::renderer;

#[derive(Debug, Parser)]
#[command(name = "tmuxgate")]
#[command(about = "Sidecar gateway between tmux coding agents and chat apps")]
struct Cli {
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    InitConfig {
        #[arg(default_value = "tmuxgate.toml")]
        path: PathBuf,
    },
    Scan {
        #[arg(long)]
        json: bool,
    },
    Session {
        id: String,
    },
    Tail {
        id: String,
        #[arg(short, long, default_value_t = 12)]
        count: usize,
    },
    Screen {
        id: String,
    },
    Prompt {
        id: String,
        #[arg(long)]
        approve: bool,
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    Queue,
    Send {
        queue_id: i64,
        #[arg(long)]
        force: bool,
    },
    Cancel {
        queue_id: i64,
    },
    Daemon,
    HelpText,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "tmuxgate=info,warn".into()),
        )
        .init();

    let cli = Cli::parse();
    if let Command::InitConfig { path } = &cli.command {
        Config::write_example(path)?;
        println!("wrote {}", path.display());
        return Ok(());
    }

    let config = Config::load(cli.config.as_deref())?;
    let app = GatewayApp::new(config)?;

    match cli.command {
        Command::InitConfig { .. } => unreachable!(),
        Command::Scan { json } => {
            let sessions = app.scan()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&sessions)?);
            } else {
                println!("{}", renderer::session_list(&sessions));
            }
        }
        Command::Session { id } => {
            println!("{}", renderer::session_card(&app.find_session(&id)?));
        }
        Command::Tail { id, count } => {
            println!("{}", app.parse_tail(&id, count)?);
        }
        Command::Screen { id } => {
            println!("{}", app.screen(&id)?);
        }
        Command::Prompt { id, approve, text } => {
            let text = text.join(" ");
            let queue_id = app.queue_prompt(&id, &text, "cli", approve)?;
            println!("{}", renderer::queued_prompt(queue_id, !approve));
        }
        Command::Queue => {
            println!("{}", app.render_queue()?);
        }
        Command::Send { queue_id, force } => {
            println!("{}", app.approve_prompt(queue_id, force)?);
        }
        Command::Cancel { queue_id } => {
            println!("{}", app.cancel_prompt(queue_id)?);
        }
        Command::Daemon => {
            app.run_daemon().await?;
        }
        Command::HelpText => {
            println!("{}", renderer::help());
        }
    }

    Ok(())
}

#[allow(dead_code)]
fn command_for_text(text: &str) -> IncomingCommand {
    IncomingCommand::new("cli", "cli", None, text)
}
