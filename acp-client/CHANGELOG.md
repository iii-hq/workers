# Changelog

## Unreleased

acp-client no longer runs Claude Code. Claude Code is now the `claude-code`
Chat harness of the [provider-claude-code](https://github.com/iii-hq/workers/tree/main/provider-claude-code) worker.

### Removed

- **The `claude` built-in** (`acp-claude`), with its `npx` fallback that
  downloaded `@agentclientprotocol/claude-agent-acp`. The other built-ins are
  unchanged; Codex keeps its own `npx` fallback.
- **Background shells and monitors.** The functions
  `acp-client::background::list`, `read`, `stop` and `on-changed` are gone,
  with the state scopes `acp-client::background` and
  `acp-client::background-epoch`. They followed what only Claude Code's
  adapter sends (`_meta.claudeCode`, its tasks folder, `_session/steering`).
  Rows already in those scopes stay where they are and are no longer read.
- **The idle hold for background items.** An agent process now stops after
  `idle_timeout_s` with none of its sub-agents working; a shell the agent left
  running no longer keeps it up.

### Changed

- **Claude Code's ACP adapter is refused.** An entry that runs
  `claude-agent-acp`, `@agentclientprotocol/claude-agent-acp`,
  `claude-code-acp` or `@zed-industries/claude-code-acp` (as its command, in
  its `args`, with or without a version or a path, through `npx` or
  `npm exec`), or that sets `CLAUDE_CODE_EXECUTABLE` in its `env`, is skipped
  under any key. The worker logs a warning for it, and
  `acp-client::agents::list` shows it in `issues`. There is no setting that
  turns it back on. The key `claude` stays usable for another agent, and
  `"claude": {"disabled": true}` still loads.
- A conversation that ran on `acp-claude` is refused by the harness
  (`harness_unavailable`) unless `claude` names another agent. Start a new
  conversation on the `claude-code` harness.
