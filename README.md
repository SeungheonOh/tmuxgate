# tmuxgate

tmuxgate is a sidecar gateway between tmux-hosted coding agents and chat apps.

It keeps Codex and Claude Code running as normal interactive tmux sessions. The gateway observes panes, reads native transcript files, and injects confirmed prompts into the same pane only through tmux.

## Build

```sh
cargo build
```

## Quick start

```sh
tmuxgate scan
tmuxgate tail <pane-id>
tmuxgate screen <pane-id>
tmuxgate prompt <pane-id> "write a status update"
tmuxgate send <queue-id>
```

Pane IDs are shown without `%` in chat output. Both `128` and `%128` are accepted.

## Configuration

Create a config:

```sh
tmuxgate init-config tmuxgate.toml
```

Run the daemon:

```sh
tmuxgate --config tmuxgate.toml daemon
```

## Telegram

Set:

```toml
[connectors.telegram]
enabled = true
token = "123:bot-token"
allowed_chat_ids = [123456789]
```

Then message the bot:

```text
/ls
/s 128
/tail 128 10
/watch 128
/prompt 128 add tests for the parser
/send 1
```

## Signal

tmuxgate shells out to `signal-cli`.

```toml
[connectors.signal]
enabled = true
signal_cli_path = "signal-cli"
account = "+15551234567"
recipients = ["+15557654321"]
```

## Optional tmux hints

Detection works automatically, but hints can pin a pane:

```sh
tmux set -pt %128 @tmuxgate.platform codex
tmux set -pt %129 @tmuxgate.platform claude
```

## Transcript sources

- Codex: `~/.codex/sessions/**/*.jsonl`
- Claude Code: `~/.claude/projects/**/*.jsonl`, `~/.claude/transcripts/**/*.jsonl`

tmux screen capture is used for visual state and fallback only.
