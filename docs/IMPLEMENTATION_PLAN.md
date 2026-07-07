# tmuxgate Implementation Plan

## Core invariant

tmuxgate is a sidecar. It does not launch, wrap, or proxy Codex or Claude Code by default. The real agent remains the interactive process inside tmux, so using the machine directly behaves the same as before.

The gateway only:

- discovers tmux panes,
- reads native transcript files,
- captures tmux screen state when needed,
- queues remote prompts,
- injects approved prompts into the existing pane with tmux paste/send-keys.

## Module boundaries

### tmux module

- List panes with `tmux list-panes`.
- Capture current visual state with `tmux capture-pane`.
- Read optional pane hints like `@tmuxgate.platform`.
- Inject text with a tmux paste buffer and `send-keys Enter`.

### process module

- Reads `ps` output.
- Builds pane descendant process trees.
- Helps classify panes without relying only on tmux `pane_current_command`.

### agents module

Common adapter interface:

- `detect`
- `locate_transcript`
- `parse_history`
- `probe_status`

Implemented adapters:

- `CodexAdapter`
  - Detects `codex` / `codex-*` pane/process signals.
  - Reads `~/.codex/sessions/**/*.jsonl`.
  - Parses user prompts, assistant messages, tool calls, and tool outputs.
- `ClaudeAdapter`
  - Detects `claude`, Claude Code pane titles, and version-like commands used by Claude panes.
  - Reads `~/.claude/projects/**/*.jsonl` and `~/.claude/transcripts/**/*.jsonl`.
  - Parses user prompts, assistant messages, tool uses, and tool results.

### normalizer

Native transcript records become normalized events:

- `user_prompt`
- `assistant_message`
- `tool_call`
- `tool_result`
- `status`
- `approval_wait`
- `error`

### state module

SQLite persists:

- pane/session bindings,
- transcript read offsets,
- Telegram update offsets,
- prompt queue state.

Prompt states:

- `pending`: remote user requested it, but has not confirmed.
- `approved`: user confirmed; daemon will inject when pane is idle.
- `sent`: already injected.
- `canceled`: explicitly canceled.

### connectors module

Common connector interface:

- `poll`
- `send_message`

Implemented connectors:

- Telegram Bot API
- Signal via `signal-cli`

The app layer is connector-agnostic; new connectors only need to emit `IncomingCommand` and send text responses.

### renderer module

Produces ergonomic chat-sized text:

- session list,
- session card,
- transcript tail,
- current screen snapshot,
- queue list,
- command help.

## Remote workflow

### Discovery

1. Run tmux pane scan.
2. Classify Codex/Claude panes via tmux hints, process names, pane titles, and child processes.
3. Match transcript candidates by cwd, path slug, title/session hints, and mtime.
4. Persist pane-to-transcript bindings.

### Reading history

1. Prefer native transcript JSONL.
2. Normalize records into compact chat events.
3. Use tmux capture only for current visual state or when transcript matching fails.

### Prompting

1. `/prompt <id> <text>` creates a queued prompt.
2. `/send <queue_id>` approves it.
3. Daemon injects approved prompts only when the pane is idle.
4. `/force <queue_id>` bypasses idle gating.

This preserves local behavior and avoids typing into a running agent unless explicitly forced.

## Command UX

- `/ls`: list detected panes.
- `/s <id>`: show one session card.
- `/tail <id> [n]`: show normalized transcript tail.
- `/screen <id>`: show tmux screen snapshot.
- `/watch <id>`: subscribe this chat to status changes.
- `/unwatch <id>`: remove a status subscription.
- `/watches`: list status subscriptions.
- `/prompt <id> <text>`: queue a remote prompt.
- `/send <queue_id>`: approve queued prompt.
- `/force <queue_id>`: inject immediately.
- `/queue`: show pending/approved prompts.
- `/cancel <queue_id>`: cancel a prompt.

## Future improvements

- Passive Codex/Claude hooks to write exact transcript paths into state.
- Inline Telegram session cards with update/edit support.
- Optional summaries and diff extraction.
- Rich approval detection per agent/version.
- SimpleX connector.
- Event fanout alerts for long-running tools and completion.
