# acp-client

Launches the Agent Client Protocol (ACP) agent CLIs you configure, such as OpenCode (`opencode acp`) or Antigravity (`agy acp`), and the known ones it finds installed on this computer, and makes each one a Chat harness named `acp-<agent>`. A conversation started in that harness runs in the agent CLI, with the agent's own models, sign-in and tools, while the Chat keeps the transcript. The worker starts each agent once to learn its models and whether it is signed in, so the harness selector shows them without starting a process. It runs on the host, next to the CLIs and their sign-ins, and needs the [`harness`](https://github.com/iii-hq/workers/tree/main/harness) worker.

## Install

```bash
iii call compose::add worker=acp-client
```

It needs the `configuration`, `state`, `session-manager` (1.4.0 or newer) and `harness` workers. The agent CLIs are not installed by the worker: install them and sign in to them on the same computer. The exceptions are the Claude Code and Codex adapters: when `claude` (or `codex`) and `npx` are installed and the adapter is not, the worker runs it through `npx`, which downloads it from npm, the Claude Code adapter with its own Claude CLI (see [Built-in agents](#built-in-agents)).

## Quickstart

OpenCode, installed and signed in (`opencode auth login`).

```bash
# 1. Add the agent.
iii call configuration::set --json '{"id":"default-acp-client","value":{"agents":{"opencode":{"name":"OpenCode","command":"opencode","args":["acp"]}}}}'
```

Under Compose the configuration id is `<namespace>-acp-client`, the name Compose puts in `III_CONFIG_NAME` (`default-acp-client` in the default namespace); `iii call configuration::list` shows it.

```bash
# 2. The agent is now a harness.
iii call harness::harnesses::list
```

```json
{"harnesses": [{"id": "iii", …}, {"id": "acp-opencode", "name": "OpenCode", "worker": "acp-client", "state": "ready", …}]}
```

`state` is `ready`, `sign_in` (with a `detail` that says how to sign in), `install` (the command is not found) or `soon` (the first start has not ended, or it failed; `detail` says why).

An agent that can report whether it is signed in is asked when it is probed, so a signed-out agent shows `sign_in` before a turn fails. When the agent lists a terminal sign-in method, the `detail` names the command to run in a terminal, with the method's own hint after it in parentheses. The worker tells every agent that it can show such commands, so an agent that gave only a hint before may now name a command. A `sign_in` agent cannot be picked for a new chat until it is probed again, or a turn in an existing chat opens a session with it. Every 5 minutes the worker probes again each agent that is not `ready` and has no running process or turn (a built-in that failed its probe only once its file changed; for Claude Code through `npx`, the file of `claude`), so after you sign in it usually becomes `ready` at the next recheck with no call; to do it at once, run `acp-client::agents::probe` (step 3).

```bash
# 3. After you sign in or update the CLI, start the agent again to refresh what it offers.
iii call acp-client::agents::probe --json '{"agent":"opencode"}'
```

```json
{"agent": "opencode", "harness": "acp-opencode", "name": "OpenCode", "state": "ready", "agent_name": "OpenCode", "agent_version": "…", …}
```

`acp-client::agents::list` shows every agent the same way, and the entries that were skipped and why. Its rows carry `builtin: true` for the agents the worker found on the agent PATH (see [Built-in agents](#built-in-agents)), and `command`: the command the agent starts with, for a built-in with its arguments.

## Configuration

The worker reads one configuration entry: the name in `III_CONFIG_NAME` (under Compose `<namespace>-acp-client`), or `acp-client` when the worker runs alone.

```json
{
  "agents": {
    "antigravity": { "name": "Antigravity", "command": "agy", "args": ["acp"], "env": {} },
    "opencode":    { "name": "OpenCode",    "command": "opencode", "args": ["acp"] }
  },
  "idle_timeout_s": 600,
  "turn_idle_timeout_s": 900,
  "iii_cli": true,
  "auto_allow": true,
  "auto_detect": true,
  "login_shell_path": true
}
```

The key of an agent is its id: it matches `[a-z][a-z0-9-]*`, `acp-<key>` is at most 64 characters, and `client` is reserved. Each entry is checked on its own: a bad entry is skipped and the others load.

| Field | Meaning |
|---|---|
| `name` | The name the Chat shows, at most 48 characters. |
| `command` | The agent CLI: a name found on the worker's `PATH`, or an absolute path. |
| `args` | Its arguments, usually `["acp"]`. |
| `env` | Extra environment variables for the CLI, stored in plain text in the configuration. See below for what the CLI gets from the worker's own environment. |
| `mode` | One of the agent's own modes, such as Antigravity's `default`, `accept-edits`, `auto` or `plan`. Unset means the agent's default. A mode the agent does not offer fails the turn with the modes it does offer. |
| `cwd` | The working folder of a conversation that has none. The harness gives such a conversation its `default_filesystem_root`, so this applies only when that is `off`. |
| `disabled` | `true` keeps the entry but registers nothing. |
| `idle_timeout_s` | Seconds an agent process stays up after a turn before it is stopped. Default 600. |
| `turn_idle_timeout_s` | Seconds a turn may go without a word from the agent before it fails. Default 900. |
| `iii_cli` | `true` tells each agent how to call iii functions with the `iii` command line tool and points its shell at this engine; see [iii functions for the agent](#iii-functions-for-the-agent). Default `true`. |
| `auto_allow` | `true` answers the permission requests agents make during a turn Allow, with no card; `false` shows each one on a card. See [Allow everything](#allow-everything). Default `true`. A value that is not `true` or `false` reads as `false`. |
| `auto_detect` | `true` makes each known agent CLI found on the agent PATH an agent; see [Built-in agents](#built-in-agents). `false` adds none. Default `true`. A value that is not `true` or `false` reads as `false`. |
| `login_shell_path` | `true` adds the folders your login shell puts on `PATH` to the agent PATH (below); `false` runs no shell. Default `true`. A value that is not `true` or `false` reads as `false`. |

Of the worker's own environment the agent CLI gets only `HOME`, `LOGNAME`, `PATH`, `SHELL`, `TERM`, `USER`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TMPDIR`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` (on Windows: `APPDATA`, `HOMEDRIVE`, `HOMEPATH`, `LOCALAPPDATA`, `PATH`, `PROCESSOR_ARCHITECTURE`, `SYSTEMDRIVE`, `SYSTEMROOT`, `TEMP`, `USERNAME`, `USERPROFILE`), plus `III_URL` while `iii_cli` is on (and, for the built-in `codex`, `CODEX_CONFIG`: see [Codex](#codex)), and, in a conversation's process, `III_SESSION_ID` and `III_HARNESS_ID` (see [iii functions for the agent](#iii-functions-for-the-agent)). Anything else the agent needs goes in the entry's `env`, API keys included: a key exported in the shell that started the worker does not reach the agent. The agent's own sign-in keeps a key out of the configuration.

An agent's command is looked up on the agent PATH, and the agent gets it as its `PATH` unless its entry's `env` sets one. The agent PATH is the worker's own `PATH`, its entries first, unchanged and in order; then the folders your login shell adds; then the usual install folders that exist, belong to you or to root, and that no group or other account can write to (`/home/linuxbrew/.linuxbrew/bin` on Linux or `/opt/homebrew/bin` on macOS, `/usr/local/bin`, `~/.local/bin`, `~/.opencode/bin`; a group-writable `~/.local/bin`, as umask 002 makes it, is skipped). Where this README says "the worker's PATH", it means the agent PATH. To learn the login shell's folders, the worker runs your login shell (`$SHELL -ilc`, with its startup files; when `SHELL` is unset or not an absolute path to a program, `/bin/bash`, or `/bin/zsh` on macOS) once, in the background, when it starts: at most 5 s, and once more with 20 s if that timed out. It runs it again only when `login_shell_path` is turned off and on. Only `PATH` is read from it, and only its absolute entries are used. Lines in your startup files that start programs (such as `eval $(ssh-agent)`) run then too. When a read fails, the last PATH read is kept; when no read has succeeded yet, the agent PATH is the worker's `PATH` and the usual folders. A folder added to your startup files later is used after the worker restarts.

**Warning:** an agent in `auto` mode runs commands on this computer as the worker's user, with no iii approval. The agent's own permission rules are the only check.

Changing `command`, `args` or `env` starts the agent again to learn what it offers; a new `name`, `mode` or `cwd` does not.

## Built-in agents

**Warning:** on a new install the worker looks for each known agent CLI below on the agent PATH, starts each one it finds and can run once to probe it (not Claude Code or Codex without its adapter and without `npx`, below), and makes each a Chat harness `acp-<key>`. With `auto_allow` on (the default), those agents run commands and change files on this computer with no approval from iii. With `claude` and `npx` installed and no adapter, the worker downloads `@agentclientprotocol/claude-agent-acp@0.114.0` from npm at its first start and runs it, with no question asked; to avoid it, install the adapter, set `"agents": {"claude": {"disabled": true}}`, or set `"auto_detect": false`. The same goes for Codex with `codex` and `npx` installed and no `codex-acp`: the worker downloads `@agentclientprotocol/codex-acp@2.13.0` (turn it off with `"agents": {"codex": {"disabled": true}}`). `"auto_detect": false` in the entry turns detection off.

Nothing is downloaded, with two exceptions: Claude Code and [Codex](#codex) through `npx` (below). Only a command already on the agent PATH is used, and the worker runs the file it found there by its absolute path, with that file's folder first on the agent's `PATH`. The usual install folders count only when they belong to you or to root and no group or other account can write to them. Detection never writes the configuration entry.

**Claude Code through `npx`.** Claude Code speaks ACP through its adapter, `claude-agent-acp`. When the adapter is on the agent PATH, the worker runs it. When it is not, but `claude` and `npx` both are, the worker runs `npx --prefix=<prefix> -y @agentclientprotocol/claude-agent-acp@0.114.0`, by `npx`'s absolute path and with `npx`'s folder first on the agent's `PATH`, so the `node` beside it is found. `<prefix>` is the folder above `npx`'s folder (`/usr` for `/usr/bin/npx`). npm takes it as the project, so it reads no `.npmrc` or `node_modules` from the conversation's folder, from the probe's temporary folder, or from the folders above them, which other accounts may write. The version is pinned. The adapter does not run your `claude`: npm downloads the adapter and its own Claude CLI (about 190 MB compressed), and the adapter runs that CLI. Your `claude` only shows that Claude Code is installed, and a recheck watches its file. To run your own `claude`, write a `claude` entry with `CLAUDE_CODE_EXECUTABLE` in its `env` (see [Claude Code](#claude-code)).

The first download can take longer than the 30 s the worker waits for `initialize`. The worker then stops `npx`, and npm does not resume a partial download, so a new start on a slow link fails the same way. Offline or behind a proxy, the download fails, and the `detail` shows npm's last error line; the agent gets no proxy settings from the worker, so proxy settings need your own `claude` entry with `env`. In both cases Claude Code shows `soon`, with a `detail` that names the download, and the 5-minute recheck does not start it again until `claude` changes. On a slow link, install the adapter with `npm install -g @agentclientprotocol/claude-agent-acp`: the next recheck runs it. After the network is back, run `acp-client::agents::probe` with `{"agent":"claude"}`.

To avoid the download, install the adapter, turn the `claude` built-in off with `"agents": {"claude": {"disabled": true}}`, or set `"auto_detect": false`. When you install the adapter later, the entry runs it from the next recheck on. As for any entry whose command changes, the agent is probed again, a running turn finishes on the old process, and the next turn in an existing conversation starts a new agent session that does not remember the earlier messages; the transcript says that Claude Code now starts with another command. While Claude Code has a running process, an adapter that is missing (as during `npm install -g`) does not move the entry to `npx`: it moves at the first recheck after that process has stopped. When `claude` is removed, the built-in goes away at the next recheck; when only `npx` is removed, Claude Code shows as below.

**Claude Code without its adapter and without `npx`.** With `claude` on the agent PATH and neither `claude-agent-acp` nor `npx`, Claude Code still shows, as `soon`, with a `detail` that says to download the `claude-agent-acp` archive for this computer from the adapter's [releases](https://github.com/agentclientprotocol/claude-agent-acp/releases), unpack it into its own folder, and put a symlink to its `claude-agent-acp` in a folder on the PATH; those standalone executables for Linux and macOS need no Node.js. The archive's other file is the adapter's own Claude CLI, named `claude`, which must stay beside it; the symlink keeps that `claude` off the PATH. Nothing is downloaded or started, not even by the recheck, and a turn sent to it ends with the same `detail`. Once the symlink is on the agent PATH, the next recheck runs it and probes it (when `npx` appears instead, it runs the adapter through `npx`); the same entries and settings that hide the other forms hide this one.

- **Turn one off** with `"agents": {"<key>": {"disabled": true}}` (a disabled entry needs no `command`); all of them with `"auto_detect": false`. A turn that is running on a built-in you turn off this way, or hide with your own entry, ends at once with a reason.
- **Your own entry wins.** An entry with a built-in's key replaces it and keeps its harness id and its conversations. If that entry fails a check (such as `"args": "acp"`), it is skipped and still hides the built-in, so `acp-<key>` goes away; `acp-client::agents::list` says why. An entry under another key that runs the same command (by name, by path, or another name for the same file) hides the built-in, enabled or not; the built-in's conversations then say it is not available when sent to, until it comes back. An entry that runs the Claude Code adapter another way hides the `claude` built-in in the same way: its `args` name the adapter's package, `@agentclientprotocol/claude-agent-acp` or the earlier `@zed-industries/claude-code-acp` (with or without a version, after an `=` such as `--package=`, as an `npm:` alias, or as a folder in a path), whatever its command (`npx`, `bunx`, `node`, …); its command is `claude-code-acp`, the adapter's earlier name; its file lies in the adapter's package folder; or its `env` sets `CLAUDE_CODE_EXECUTABLE`. For Claude Code through `npx`, the command that counts is `claude-agent-acp`, not `npx`: another `npx` entry does not hide it. Any other wrapper script that runs the adapter is not recognized: give it the key `claude`, or Claude Code gets a second harness, which downloads the adapter at its first start when only `claude` and `npx` are installed.
- **A CLI installed or removed later** is seen within 5 minutes. One removed while it runs goes once its process has stopped (no running turn and no running process); its conversations say it is not available until it is installed again.
- **A program that only shares a command's name** (another `goose`, `copilot` or `kilo`) is started for its probe, fails it, and shows as `soon` with a `detail` that says how to turn it off. The 5-minute recheck does not start a built-in that failed its probe again until its file changes (an update or a reinstall; for Claude Code or Codex through `npx`, the file of `claude` or `codex`); a worker restart, or the built-in coming back after it was turned off or hidden, probes it again.

The agent CLIs the worker knows:

| Key | Name | Command | Source |
|---|---|---|---|
| `antigravity` | Antigravity | `agy acp` | Verified live |
| `opencode` | OpenCode | `opencode acp` | Verified live |
| `claude` | Claude Code | `claude-agent-acp`, else `npx --prefix=<prefix> -y @agentclientprotocol/claude-agent-acp@0.114.0` when `claude` and `npx` are found | Verified live |
| `auggie` | Auggie CLI | `auggie --acp` | ACP registry |
| `autohand` | Autohand Code | `autohand --acp` | ACP registry |
| `cline` | Cline | `cline --acp` | ACP registry |
| `codebuddy` | Codebuddy Code | `codebuddy --acp` | ACP registry |
| `codex` | Codex | `codex-acp`, else `npx --prefix=<prefix> -y @agentclientprotocol/codex-acp@2.13.0` when `codex` and `npx` are found | ACP registry |
| `copilot` | GitHub Copilot | `copilot --acp` | ACP registry |
| `corust` | Corust Agent | `corust-agent-acp` | ACP registry |
| `crow` | crow-cli | `crow-cli acp` | ACP registry |
| `cursor` | Cursor | `cursor-agent acp` | ACP registry |
| `devin` | Devin | `devin acp` | ACP registry |
| `dimcode` | DimCode | `dimcode acp` | ACP registry |
| `dirac` | Dirac | `dirac --acp` | ACP registry |
| `droid` | Factory Droid | `droid exec --output-format acp-daemon` | ACP registry |
| `gemini` | Gemini CLI | `gemini --acp` | ACP registry |
| `glm-acp` | GLM ACP Agent | `glm-acp-agent` | ACP registry |
| `goose` | goose | `goose acp` | ACP registry |
| `grok` | Grok Build | `grok agent stdio` | ACP registry |
| `harn` | Harn | `harn serve acp` | ACP registry |
| `junie` | Junie | `junie --acp=true` | ACP registry |
| `kilo` | Kilo | `kilo acp` | ACP registry |
| `kimchi` | Kimchi | `kimchi --mode acp` | ACP registry |
| `kimi` | Kimi Code | `kimi acp` | ACP registry |
| `kiro` | Kiro CLI | `kiro-cli acp` | ACP registry |
| `minimax` | MiniMax Code | `code-acp acp` | ACP registry |
| `qoder` | Qoder CLI | `qodercli --acp` | ACP registry |
| `qwen` | Qwen Code | `qwen --acp --experimental-skills` | ACP registry |
| `stakpak` | Stakpak | `stakpak acp` | ACP registry |
| `vibe` | Mistral Vibe | `vibe-acp` | ACP registry |

## Conversations

A Chat conversation in the harness `acp-<agent>` runs in that agent's CLI. The harness starts each turn with `acp-<agent>::harness::turn`, stops it with `acp-<agent>::harness::cancel` and hands it a question's answer with `acp-<agent>::harness::answer`. These three are internal: only the harness calls them.

- **Process and session.** The first turn starts the agent in the conversation's folder and opens an ACP session. The process stays up for the next turn, and stops once it has sat idle for `idle_timeout_s` with none of the agent's [sub-agents](#sub-agents) working and none of its [background shells and monitors](#background-shells-and-monitors) running; what the agent sends after a turn counts as activity. The next turn starts it again and resumes the same ACP session when the agent can resume or load sessions; when it cannot, the transcript says the agent does not remember the earlier messages.
- **Permission requests.** By default the worker allows every permission request an agent makes during a turn, with no card; see [Allow everything](#allow-everything). With `"auto_allow": false`, when the agent asks before it runs a tool, the Chat shows a question card with the agent's options, and the person's choice goes back to the agent. A request that cannot be a card (fewer than two options, or one that comes while another card is open) is declined, with a notice in the transcript. With `auto_allow` off, the worker never answers "allow" on the person's behalf. Stopping the turn declines the open request and withdraws its card, and so does the agent taking its request back.
- **Questions from the agent.** An agent that asks the person a multiple-choice question (an ACP form elicitation) gets a question card, and the person's picks and "Other" text go back to the agent. `auto_allow` never answers a question. Dismissing the card declines the question. A question the card cannot show (other kinds of fields, more than four questions, fewer than two or more than four options, a second question while a card is open, or a card that failed to open) is answered `cancel`, so the agent is told the question was cancelled, and goes on. The transcript gets a notice for the first three such questions in a turn. A question while the worker probes the agent, while a loaded session's earlier messages are replayed, or outside any session is answered `cancel` with no notice. Stopping the turn cancels an open question and withdraws its card, and so does the agent taking its question back. The worker tells every agent it can show such questions, so an agent that asked in plain text before may now ask this way.
- **The agent's plan.** An agent's plan (its checklist of steps) shows as one `agent::plan` item per turn whose result is the checklist, updated as the agent works (at most once every 100 ms). At most 50 steps are listed.
- **Chat cards.** The worker ships Chat cards for its agents' tool calls. A command shows as a command line with its description, its output and its exit code; the plan shows as a checklist; other tools show their title, paths, input and result, with a diff for an edit. A tool call whose output the agent reports while it runs shows that output in its card until the result comes, and the result keeps the last output reported when the final update carries none. A [sub-agent](#sub-agents) shows as its own card. A call whose data a card cannot read keeps the console's generic card.
- **Model, effort and mode.** A turn sets the model, then the effort, then the entry's `mode`, each only where it differs from the session's. When the agent answers a change with its updated options (a new model can bring other effort levels), those replace what the worker knew before the next one is set.
- **Modes.** The agent's `mode` decides what it may do without asking. In `auto` it runs commands with no iii approval and no card.
- **Slash commands.** `acp-<agent>::harness::commands {}` answers `{commands: [{name, description, input_hint?}]}`: the slash commands the agent last reported (ACP's `available_commands_update`), names without the `/`, an empty list when it reported none. Only names that are one token of at most 64 characters are kept, at most 200 of them, with the description and hint on one line of at most 200 characters. The probe waits up to 2 s for that list, and a running agent's later list replaces it, in a turn or between turns. The list is kept with the probe's result, so it survives a restart, and a probe that hears no list keeps the one it had. It is internal, like `describe` and `models`: the harness reads it for `harness::harnesses::commands`, and the Chat lists those commands when you type `/`. A message that starts with `/` goes to the agent as it is, which reads it as its command.

### Allow everything

**Warning:** on a new install `auto_allow` is on: every agent's permission requests are allowed with no card, so an agent runs commands and changes files on this computer as the worker's user with no approval from iii. `"auto_allow": false` in the entry brings the cards back.

With `auto_allow` on (the key absent, or `true`), every permission request an agent makes during a turn is answered at once with its first `allow_once` option, or its first `allow_always` option when it has no `allow_once`. No card opens, no notice is written, and the agent's own tool call shows in the Chat as usual. Nothing about the request is looked at: not the tool, not the command. A request with no allow option still gets a card, or is declined, as above. A request that comes after the turn was stopped, while the worker probes the agent, or while a loaded session's earlier messages are replayed is still answered `cancelled`. Between turns, when a sub-agent still works and no card can open, a permission request is allowed the same way; with `auto_allow` off it is answered `cancelled`.

The setting is read when each request arrives, so a change reaches the next request, also in agents that are already running. If the worker cannot re-read the entry after a change, it turns the setting off until it reads a later change to the entry. A value that is not `true` or `false` also reads as off. A card that is already open stays open until the person answers it or the turn ends.

The agent's own permission rules are then the only check: the same as an agent's `auto` mode, but for every agent, including one that has no such mode. `auto_allow` does not change an agent's mode: an agent that does not ask (already in its own automatic mode) is unaffected, and an agent may still sandbox what it runs.

### Sub-agents

An agent that runs sub-agents of its own and reports them (ACP's sub-agents capability, which the worker declares to every agent) shows each one in the Chat:

- **A session per sub-agent.** Each sub-agent is an iii session of its own, nested under the conversation (a sub-agent's sub-agent under that sub-agent), read-only, and named after the sub-agent. Its transcript starts with its task as a user message, then its text, thinking and tool calls, written as a turn's are. Codex can send a task encrypted, with no text the worker can read: that transcript starts with the sub-agent's own text. Its status is working while it works, then done, done as stopped when it was cancelled, or error with the reason: it failed, the agent stopped reporting it, or the agent's process ended while it worked. A sub-agent the agent resumes works again in the same session. When a resumed or loaded conversation brings the agent's report of its earlier sub-agents, an ended one keeps its session, card and result and gets the status it ended with, and one the agent no longer knows keeps its status; what the agent replays of their transcripts is dropped, as the conversation's is.
- **A card in the conversation.** The conversation gets one `agent::subagent` item per sub-agent, where the agent started it, with its title and description, which follow the agent's changes. It shows working until the sub-agent ends, then its reply to the agent, or a line that says how it ended; a failed sub-agent is an error. On a console that can open a session beside the chat, the card has an Open button. A resumed sub-agent keeps its first card and its first result. A sub-agent the agent starts after the conversation was deleted gets no session.
- **After the turn.** An agent may answer a prompt while its sub-agents still work. The worker goes on reading the agent after the turn: the sub-agents' sessions and cards keep being written, and the agent process stays up while any of them works until the agent has said nothing for the longer of `idle_timeout_s` and `turn_idle_timeout_s`: then the sub-agents still working end as lost.
- **Which agents.** By their adapters' code, Claude Code through `claude-agent-acp` 0.114.0 and Codex through `@agentclientprotocol/codex-acp` 2.13.0 (as your own entry) report their sub-agents this way. Both were run live: a sub-agent started in a turn, and with Claude Code one that finished after its turn had ended. The cards were not looked at in a console; the rest of the behaviour above comes from the fake agent's tests. An agent that reports no sub-agents works as before.

Limits:

- **No control.** The Chat cannot cancel a sub-agent or type into one; stopping the turn stops only what the agent itself stops.
- **Requests after the turn are not shown.** A permission request or question that comes while no turn runs has no card to open: see [Allow everything](#allow-everything) for permission requests; a question is answered `cancel`. The debug log records each one.
- **Claude Code's workflow progress** is sent only to ACP v2 clients, and the worker speaks v1, so it does not show.
- **A worker that is killed** cannot end what its sub-agents were doing: a sub-agent working at that moment keeps the status working, and its card stays working. A worker that stops normally ends them as lost.

### Between turns

What the agent says on its own after a turn, with no prompt open (for example Claude Code when a background task ends), is written to the conversation as an assistant message of its own: one per message the agent names, else one per burst, closed after 2 s of quiet or when the next turn starts. Nothing is lost or written twice when a turn starts while the agent talks. An agent that sends nothing after its turns works as before.

### Background shells and monitors

Claude Code can leave a command running in the background (a Bash call with `run_in_background`, or one it moved there) and watch a command with its Monitor tool. Claude Code starts and owns those processes, and ACP gives a client no list of them and no stop, so the worker follows them from what does reach it: each call's `_meta.claudeCode` (the tool's name and the hook's `backgroundTaskId` or `taskId`), the result's text as a fallback for a call that asked for the background (`run_in_background`), and the `.output` file Claude Code writes on this host, under `<TMPDIR>/claude-<uid>/<folder>/<session>/tasks/` (the agent's `CLAUDE_CODE_TMPDIR` or `TMPDIR`, from its entry's `env`, else the worker's `TMPDIR`, else `/tmp`). A file ends with a blank line and `[exited with code N]` or `[killed]`; a monitor's lines are its events.

- **What is read.** Only a regular file named `<id>.output` in a `tasks` folder of the agent's own ACP session under that `claude-<uid>` folder. A path a result's text names gives only the working folder's name (no `..`, no other session, nothing outside that `claude-<uid>` folder, no link on the way: such a path is dropped), and the file is opened from `claude-<uid>` down, one name at a time, so a link on the way or by that name is never followed. Only a regular file is read: the name is checked before it is opened and the file again once open, so a FIFO or a device swapped in between is opened without blocking and never read. A path named wins over the folder by Claude Code's formula until a file was read; with no path named and no file in the formula's folder after 2 s, the session's other working folders are looked through, every 2 s. Files are read off the async runtime, with no lock held. A task id is letters and digits only; another is ignored. Off unix, no file is read.

- **The items.** Each shell and monitor of a conversation is an item:

  ```
  {id, kind: "shell" | "monitor", n, tool_call_id,
   transcript_session_id, subagent_session_id?,
   command?, ws_url?, description?,
   state: "running" | "stopping" | "exited" | "stopped" | "lost",
   exit_code?,            // exited only; null when Claude Code wrote "unknown"
   stopped_by?,           // stopped only: "user" | "agent" | "timeout" | null
   stop_error?,           // why the last stop failed, until the state changes
   started_at_ms, ended_at_ms?, deadline_ms?, stop_requested_at_ms?,
   last_line?, bytes, event_count?,  // event_count: monitors only
   output_gen?,           // shells only: up when the output starts over
   rev}                   // up on every change of the item, kept across restarts
  ```

  `id` is Claude Code's task id. `command`, `description` and `ws_url` are cut to 2 KiB. `n` numbers the shells and the monitors of the conversation apart (shell 1, shell 2, monitor 1). `tool_call_id` is the call that started it, the id of its `function_call` in the transcript, so a chip on that call finds its item. `transcript_session_id` is the iii session whose transcript holds that call: the conversation's, or a sub-agent's (then also in `subagent_session_id`). `stopped` is `[killed]` (TaskStop, its timeout, or a monitor with too much output) or TaskStop's result; `stopped_by` says who: `user` (this worker's `stop`), `agent` (a TaskStop the agent called by itself) or `timeout`, else null. `timeout` is inferred: Claude Code writes only `[killed]` and tells only the model why it killed a task, so with no stop under way a `[killed]` read within 10 s of the deadline, or later, is taken as the timeout's. Any other `[killed]` with no stop under way (a monitor with too much output, among others) is null: nothing that reaches the worker tells. `lost` is an item the worker can no longer follow: its agent process stopped (idle, a crash, the entry removed or the worker stopping), the worker restarted, or its file had no ending and no new output for 30 s after its deadline (output after the deadline puts it off). `deadline_ms` is when Claude Code stops it: a background shell's `timeout` (30 min by default, 2 h at most), a monitor's `timeoutMs`; a persistent monitor has none. `last_line` is the output's last line with something in it, without escape sequences (colors, cursor moves, titles, links) and only what its last `\r` left, at most 200 characters. `bytes` is how much output `read` can serve. `output_gen` (shells) goes up by one when the output read so far is gone and it starts over: Claude Code's file was replaced or rewritten, so `bytes` may drop, and new output may already follow in the same notice. A viewer that holds output drops it and reads again from offset 0 when `output_gen` changes; `bytes` going down alone does not tell. `rev` goes up (by one or more) on every change of the item and is kept with it, so it never goes back for the same item, not even across a restart: each start of the worker takes a new epoch (kept in scope `acp-client::background-epoch`, at least its minutes since 1970), and its changes have revs from that epoch shifted 24 bits up, above any an earlier worker gave. Until the worker could read and keep its epoch and the conversation's kept items, it tells nothing of that conversation (it still follows its items, and `list` answers them); then it sends a `state` notice for each.
- **`acp-client::background::list {session_id, all?}`** answers `{items: [Item], now_ms}`, oldest first: what runs and what ended in the last minute, or with `all: true` every item the worker has, with those kept in state. `now_ms` is the worker's clock, for elapsed times. It answers from state when the worker does not run the conversation.
- **A sub-agent's session.** `list`, `read` and `stop` take the conversation's `session_id` or a sub-agent's: a sub-agent's items belong to the conversation (one agent process runs them), and with the sub-agent's session `list` answers only those whose call is in its transcript, and `read` and `stop` only reach those. So a client that shows a sub-agent's transcript maps a `function_call` id there with `list {session_id: <that transcript's session>, all: true}` and the item whose `tool_call_id` is that id; its live updates are the notices whose `transcript_session_id` is that session. The store keeps a pointer from each such sub-agent session to its conversation, so this also works once the worker no longer runs it.
- **`acp-client::background::read {session_id, id, after?, limit?}`** reads an item's output:
  - a shell: `{id, kind, state, exit_code?, stopped_by?, stop_error?, rev, output_gen, from, next, text, more, truncated}`, the bytes from the offset `after` (default: the last `limit` bytes; `limit` 65536 by default, 262144 at most), cut to whole UTF-8 characters, without the ending; read on from `next`. `truncated` says that bytes before `from` are no longer served. The file is read while it is there; the worker keeps the last 256 KiB of each shell for when it is gone;
  - a monitor: `{id, kind, state, exit_code?, stopped_by?, stop_error?, rev, events: [{seq, at_ms, line, stderr?}], next, more, truncated}`, the events after the `seq` `after` (default 0). The worker keeps a monitor's last 500 events; a line has at most 500 characters, and a `[stderr] ` line is an event with `stderr: true`. An event's `line` has no escape sequences and is what its last `\r` left, as `last_line`; a line of escape sequences only is no event. A shell's `text` is the output as written, escape sequences included.

  An item from before the worker's last start has no output to read.
- **`acp-client::background::stop {session_id, id}`** asks the agent to stop the item: it sends `_session/steering` with `Stop background task <id> (<description or command>) now with TaskStop, task_id "<id>". Then carry on.` During a turn the message joins it; with no turn running, Claude Code starts a short turn of its own for it, which costs a model step and is written like the agent's other words between turns. The answer comes at once: `{id, state: "stopping", via}`, with `via` `steering` (joined the turn), `turn` (a turn of its own), `after_call` (a tool call was running: the message waits for it to end, up to 60 s, since a steer moves a running foreground command to the background) or `pending` (the worker's own stop is already on its way; a stop while the agent's own TaskStop runs is sent too). The item reads `stopping` until its file ends or TaskStop's result says so. It goes back to `running`, with `stop_error` on the item and its notice until the next state change, when TaskStop fails (whoever asked for it), when the agent refuses the steer, or when nothing ended it in 2 minutes. An item that ended, one the worker does not know, and one whose agent process is gone are errors; so is a steer the agent refuses.
- **`acp-client::background::on-changed`** is called on each change, for observers (`iii observe`, `IiiClient.observe`) that filter on `input.session_id`: the item as `list` answers it, plus `session_id` (the conversation), `change` (`added`, `output`, `events` or `state`), `now_ms` (the worker's clock) and, for a monitor's events, `events` (the new ones, at most 20) and `next` (the last `seq`). A sub-agent's transcript filters on `input.transcript_session_id`. The engine may deliver two notices out of order (a `stopping` and the `running` that follows it ms later, say): apply a notice, or a `list` item, only when its `rev` is above the last one applied for that item. Prefer `rev`; `now_ms` is only a fallback, since two changes can share a millisecond. Output and events notices come at most 4 times a second per item; read the rest with `read`.
- **Kept in state.** Scope `acp-client::background`, key the session id: `{session_id, items}`, without their output: every item that runs, then the newest ended, 50 in all (more when more run), written when an item is added or ends, in the order of the changes. At startup the worker marks the ones still `running` or `stopping` as `lost`, and sends a `state` notice for each once an observer is known (it waits up to 3 s for one), so an open client sees them end; this runs on its own, without holding up the startup, and a conversation that starts meanwhile does it for its own items. When reading a conversation's items fails, nothing is written over them: the worker reads them again (a `list` with `all`, its next turn, or every 2 s while an item runs) and then writes both. A write that fails is tried again, after 0.5 s and then twice as long each time up to 30 s, until a newer one replaces it; once its conversation is gone (its agent turned off, the worker stopping), 5 times more at most. The boot sweep's write is not tried again. A transition such a write missed (a task that ended) is not in the store: the items still `running` there are marked `lost` when the conversation starts again or at the next start of the worker. A conversation removed and started again (its agent turned off and on) reads the items once what the old one queued is written (until then it reads again later), and from then on the old one writes nothing more. A `list` that answers from the store while the worker has no epoch yet fails, asking to try again, when an item there still runs. A sub-agent's session key holds `{session_id, root_session_id}`, the pointer to its conversation; a pointer whose write failed is written again with that sub-agent's next item, or when the conversation's items are read again.
- **The idle stop waits.** While an item runs, the agent process does not stop for being idle, up to the item's deadline and 30 s; once nothing runs, the usual `idle_timeout_s` counts from the agent's last message.

Limits:

- **Claude Code's internals.** The `.output` path, its ending and the result texts are not an API; they were checked with Claude Code 2.1.333 through `claude-agent-acp` 0.114.0, live, and anything the worker cannot read ends as `lost` rather than a guess. A session without that folder (Claude Code run remotely) gives no output and no events, and its items end `lost` at their deadline.
- **Shells outlive the agent process.** Claude Code runs each shell in a process group of its own, so stopping the agent process (idle, the entry removed, the worker stopping) does not stop them: they run on, unfollowed, and their item is `lost`.
- **A stop relies on the model** calling TaskStop; it costs a model step, and a turn when none runs.
- **A WebSocket monitor** (`ws`) was not run live: its id starts with `s`, and its file is read the same way.
- **Output with no last newline.** The ending counts only after a blank line, so a command's own `[killed]` line does not end it; but a command whose output does not end with a newline leaves no blank line before the ending, and its item ends at TaskStop's result or as `lost` at its deadline.
- **64 at once.** At most 64 items run per conversation; a newer one is not followed, with a warning in the log.
- **A line longer than 64 KiB** is taken as output in parts; a monitor's event is its first 500 characters.

## iii functions for the agent

An agent can call iii functions from its shell with the `iii` command line tool. The worker tells it how, once per agent session, and points its shell at this engine.

- **What the agent is told.** The first message of a new agent session starts with a short note from iii: how to call a function with `iii call`, how to find functions and what they take, that its session id is in `$III_SESSION_ID`, how to run a sub-agent on iii's own harness with `harness::spawn` (naming `$III_SESSION_ID` as `parent_session_id`, so the sub-agent's final reply comes back as a new message when the response's `report` is `all`) and how to be woken when the turn of another session on iii's own harness ends (a `harness::observe` on `session::on-status-changed`, filtered on that session, `previous_status: working` and `status` `done` or `error`, then `harness::status` with `verbose: true` for its reply, final only when its `status` is terminal and `expects_wake` is false), how to wait for the next call of a function with `iii observe`, where the full guide is, and how to add, remove and restart a worker with the `compose::` functions (the agent is told to say what it will change first, to restart one worker at a time, and to leave to the person what can end the conversation: a restart of `acp-client` or of the whole project, `compose::update`, `compose::down` and `compose::stop`). A session the agent resumes or loads gets no note; it has one only if an earlier prompt carried it. A first message that starts with `/` (a slash command) is sent without the note, so the agent reads it as a command; the note goes in front of the next message instead, while the agent process runs. The note is not in iii's transcript; the person sees only their own message.
- **The engine address.** The agent's environment has `III_URL`, the address of the engine this worker is connected to, so `iii call` reaches this engine and not another stack by default. An entry's own `env.III_URL` wins: set it to point the agent somewhere else. When the worker's own engine URL carries a credential (a user name or password before `@`, or a query string such as `?token=`), the feature stays off for every agent: the worker sets no `III_URL` and sends no note (an entry's own `env.III_URL` still reaches its agent), and logs one warning at startup that does not show the URL.
- **The session.** The agent process of a conversation has `III_SESSION_ID`, the iii session id of that conversation, and `III_HARNESS_ID`, its harness (`acp-<agent>`, such as `acp-codex`). A process serves one conversation for its whole life, so both stay right while it runs. The agent passes `$III_SESSION_ID` as `session_id` where a function asks for its conversation: `iii call harness::observe` with it wakes this conversation. A probe's process has neither. An entry's own `env` wins over both. They are set whether `iii_cli` is on or off.
- **`iii` must be on the agent's PATH.** That is the entry's `env.PATH`, else the agent PATH (see [Configuration](#configuration)); relative entries are read from the conversation's folder, where the agent runs. When `iii` is not found there, the agent gets no note, and the worker logs a warning that names the agent; the PATH it searched is in the debug log. `III_URL` is still set.
- **Turning it off.** `"iii_cli": false` sends no note and sets no `III_URL` (nor the built-in `codex`'s `CODEX_CONFIG`). A change reaches agent processes started after it: a process that is already running keeps its `III_URL` until it stops, and a session that was opened with the note keeps it. Off is not a policy: it only decides what the agent is told and which engine its shell addresses by default.

Limits:

- **No access policy.** `iii_cli` and `III_URL` decide only what the agent is told and which engine its shell addresses by default. The agent has a shell on this machine: it can pass `--engine` or unset `III_URL`, and without `III_URL` the `iii` tool uses the working directory's compose file, then the default local engine. So an agent can reach any engine this machine can connect to, and call any function there, including the ones that answer a Chat question card. Whether the agent asks before it runs a command is its own permission mode. An `rbac-proxy` address in `env.III_URL` is a policy only where the agent cannot reach the engine's own listener.
- **The note costs tokens** once per agent session.
- **A session opened without the note keeps going without it** when it is resumed or loaded: when `iii` was not on the agent's PATH then, `iii_cli` was off then, its first message never reached the agent, or its first message was a slash command and the agent process stopped before the next one.

## Delegating a task

`acp-<agent>::task` hands one task to the agent, from another agent or a script, the way `claude::task` does for Claude Code (iii-directory's `agent-delegation` skill). Unlike the `harness::*` functions, it is not internal: agents can find it with `engine::functions::list {"search":"task"}` and call it.

```bash
iii call acp-claude::task --json '{"session_id": "<an id you choose>", "task": "Read src/auth.ts and list every caller of verifyToken", "parent_session_id": "<your session id>", "cwd": "/path/to/repo"}'
# → {"session_id": "…", "started": true}
```

- **What it does.** It sends the task with `harness::send` to the harness `acp-<agent>`, in the session `session_id` (minted when left out), and returns `{session_id, started: true}` once the harness has accepted it, without waiting for the turn. The harness owns the session and its transcript, as for a person's message. `parent_session_id` goes into a new session's metadata with `spawned_by: "agent"`, as `claude::task` links its child, so the console nests it. `cwd` is the folder the agent runs in (the send's `options.metadata.fs_scope.root`), and `model` is the send's `model`. In a session with a running turn, the task is queued and runs after the messages queued before it. The send carries a new `idempotency_key`, and the turn whose user entry is the one the harness makes from that key is the task's turn.
- **A refused send** (no such harness, its worker not running, the session in another harness) is the call's error, and nothing is written. An agent that is not signed in is not refused: its turn fails, and the outcome says why.
- **The outcome.** When that turn ends, the worker writes state scope `agent_tasks`, key the session id: `{session_id, parent_session_id, agent, task, status, result, error, updated_at_ms}`, with `agent` the harness, `acp-<agent>`. `status` is `done` when the turn completed and `error` when it failed or was stopped; `result` is the agent's last reply (the text of the last message it wrote text in), or null; `error` is the failure's text, or null. To be woken by it, observe `state::on-changed` with filters on `input.scope` and `input.key` before calling. A turn that no task started writes nothing, also a person's next message in the task's session.
- **Limits.** One task at a time in a session, until its turn ends and the worker has tried to write its outcome. When that write fails, the session is free and the task's outcome is missing (a reused session still shows its last task's outcome), so give the observer an expiry. Which turns are tasks is kept in the worker's memory only: when acp-client restarts during the task, no outcome is written, so give the observer an expiry. A queued task whose turn never starts keeps its session from taking another task until acp-client restarts: use a new `session_id`. A send that fails before its turn starts is sent once more with the same `idempotency_key`, so a send the harness did take answers deduplicated and keeps its outcome. When that fails too and the turn has not started, the call returns its error, and if the harness still starts that turn later, it writes no outcome. When the turn started meanwhile, the call returns `started: true` and the outcome is written as usual.

An agent this worker runs can delegate the other way too, to a sub-agent on iii's own harness, from its shell:

- **`harness::spawn`** with `task`, `model` and `parent_session_id: $III_SESSION_ID` returns the child's ids at once. When the response's `report` is `all`, the child's final reply wakes the agent's conversation as a new message, once; when it is `capacity` or `off`, no message comes. The child already runs, so arm the observe for any other session (below) now (on `capacity`, `harness::unobserve` one you no longer need first), then read its `harness::status` once: if that read is final, use it and remove that observer (below), else wait for the wake. The child takes no policy from the conversation.
- **Any other session on iii's own harness** (one started with `harness::send` and harness `iii`): before the send, arm `harness::observe {"session_id": "$III_SESSION_ID", "function_id": "session::on-status-changed", "filters": {"input.session_id": {"$eq": "<child session>"}, "input.previous_status": {"$eq": "working"}, "input.status": {"$in": ["done", "error"]}}}`. The change from `working` to `done` or `error` is the end of the child's turn, success or error (a change of reason alone stays `working`); read the reply with `harness::status {"session_id": "<child session>", "verbose": true}`, field `result` (without `verbose` it is cut at 600 characters). A failed turn may have no `result` (a hook refused it before it ran, say): its reason is in `result_error` and `failure`. It is final only when `status` there is `completed`, `failed` or `cancelled` and `expects_wake` is false: a turn that waits on a wake of its own, or one followed at once by a queued message's turn, is not the last. Otherwise arm the observe again, then read it once more. When a read right after arming an observe is final, that observe has nothing left to wait for but stays armed (it counts toward the session's 64 observers and sends an expiry notice later): remove it with `harness::unobserve {"session_id": "$III_SESSION_ID", "id": "<the observer_id harness::observe returned>"}`. A task given to another agent reports through its `agent_tasks` outcome instead (above): `harness::status` has no `result` for a session another harness runs.

## Claude Code

Claude Code runs through its ACP adapter, `@agentclientprotocol/claude-agent-acp`. Install it once with `npm install -g @agentclientprotocol/claude-agent-acp` and use `"command": "claude-agent-acp", "args": []`. Or download the standalone executable for your system from the adapter's GitHub releases: it needs no Node.js, and its two files (`claude-agent-acp` and the Claude CLI it runs) stay together in one folder. Use its absolute path as the `command`. `npx -y @agentclientprotocol/claude-agent-acp` also works, with two limits. Its first start downloads the adapter and its Claude CLI (about 190 MB compressed), which can take longer than the 30 s the worker waits for `initialize`; on a slow link, install the adapter instead. And npm reads the `.npmrc` and `node_modules` of the conversation's folder and of the folders above it; put `--prefix=<a folder of yours>` before `-y` to stop that.

Its key `claude` is a [built-in](#built-in-agents) too: with `claude-agent-acp` on the agent PATH and no entry, the worker adds it by itself. With `claude` and `npx` installed and no adapter, the worker runs the adapter through `npx`, which downloads `@agentclientprotocol/claude-agent-acp@0.114.0` and its own Claude CLI from npm the first time; your `claude` only shows that Claude Code is installed. To avoid that download, install the adapter as above, turn the `claude` built-in off with `{"agents": {"claude": {"disabled": true}}}`, or set `"auto_detect": false`. With `claude` and neither the adapter nor `npx`, Claude Code shows as `soon`, and its `detail` says to download the adapter's archive from its GitHub releases and put a symlink to its `claude-agent-acp` on the PATH; nothing is downloaded or started, and the next recheck after you install it runs it. An existing `claude` entry keeps working and wins.

```json
{ "agents": { "claude": { "name": "Claude Code", "command": "claude-agent-acp", "args": [] } } }
```

- **`CLAUDE_CODE_EXECUTABLE`** in the entry's `env` makes the adapter run a Claude CLI you already have. It must be Claude Code 2.1.328 or newer.
- **Sign-in.** A Claude login made on this computer with `claude` needs nothing in the entry. When the agent is not signed in, its state is `sign_in` and the `detail` names the command to run in a terminal, such as `claude-agent-acp --cli auth login --claudeai` (through `npx`: the `npx` path, then `--prefix=<prefix> -y @agentclientprotocol/claude-agent-acp@0.114.0 --cli auth login --claudeai`). When the entry's `env` sets `NO_BROWSER` (or an SSH variable such as `SSH_CONNECTION`), the command is only `claude-agent-acp --cli`: it opens Claude, where you type `/login` (the `detail` says so after the command). The worker does not pass its own SSH variables to the agent, so a worker started over SSH still shows the browser sign-in command unless the entry sets one. Until the agent is probed again after you sign in, it cannot be picked for a new chat. An entry that sets `CLAUDE_CONFIG_DIR` needs the same variable set in that terminal.
- **Credentials in `env`.** API keys and other providers do not come from the shell that started the worker. Put `ANTHROPIC_API_KEY` (or `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`), `CLAUDE_CODE_USE_BEDROCK` or `CLAUDE_CODE_USE_VERTEX` with their cloud variables, `CLAUDE_CONFIG_DIR`, and proxy settings in the entry's `env`. They are stored in plain text, as the [configuration](#configuration) table says.
- **What works.** Models, effort, and the modes the agent offers: `default`, `acceptEdits`, `plan`, and, where the adapter allows them, `auto` and `bypassPermissions`. `auto` needs a model that supports it and settings that do not turn it off; `bypassPermissions` is not offered to a root user outside a sandbox, or when settings disable it. Also images, reopening a conversation with `session/resume`, permission cards, multiple-choice questions as question cards, the plan as an `agent::plan` item, and slash commands at the start of a message.
- **What is limited.** Cost and token totals are not shown. When no model is chosen, the model shown is `default`. With `auto_allow` on, approving a plan from plan mode picks "manually approve edits", so the next turns ask again for each edit (set `mode` to bring a mode back each turn). Refusing a plan ends the turn as stopped. A question with one option, more than four options or questions, or one that comes while a card is open (for example two subagents asking at once) is not shown: the worker answers it `cancel`, and Claude sees its question tool call fail, not an unanswered question. The worker gives the agent no MCP servers.

The probe and turns were run live through `npx -y @agentclientprotocol/claude-agent-acp@0.114.0`; the rest of this section comes from the adapter's code (version 0.114.0) and the fake agent's tests.

## Codex

Codex runs through its ACP adapter, the npm package `@agentclientprotocol/codex-acp`, whose command is `codex-acp`. The adapter bundles a Codex CLI of its own. The older `@zed-industries/codex-acp` is archived.

Its key `codex` is a [built-in](#built-in-agents): with `codex-acp` on the agent PATH and no entry, the worker adds it by itself. With `codex` and `npx` installed and no adapter, the worker runs `npx --prefix=<prefix> -y @agentclientprotocol/codex-acp@2.13.0`, which downloads the adapter from npm the first time, as for Claude Code through `npx`. With `codex` and neither the adapter nor `npx`, Codex shows as `soon`, and its `detail` says to install the adapter with `npm install -g @agentclientprotocol/codex-acp` or to install Node.js; nothing is downloaded or started. An entry that runs the adapter another way hides the built-in, as for Claude Code: its `args` name `@agentclientprotocol/codex-acp` or `@zed-industries/codex-acp`, or its `env` sets `CODEX_PATH`.

```json
{ "agents": { "codex": { "name": "Codex", "command": "codex-acp", "args": [] } } }
```

- **`CODEX_PATH`** in the entry's `env` makes the adapter run a Codex CLI you already have instead of the one it bundles.
- **`CODEX_CONFIG`** in the entry's `env` is a JSON object the adapter merges into the Codex session's configuration. **`INITIAL_AGENT_MODE`** is the mode a session starts in: `read-only`, `workspace-write`, `agent` or `agent-full-access`.
- **Network for `iii`.** In the modes `read-only`, `workspace-write` and `agent`, Codex runs commands in a sandbox without network, where `iii call` cannot reach the engine. The adapter sends that sandbox with each turn, so `sandbox_workspace_write.network_access` in Codex's configuration has no effect. The session note tells Codex to run `iii` with network access, so Codex asks to run it outside the sandbox: in `workspace-write` that is a permission card, which `auto_allow` approves; in `agent`, Codex's own review decides. `agent-full-access` needs no request; set it with `INITIAL_AGENT_MODE` in your own `codex` entry.
- **`III_URL` for `iii`.** While `iii_cli` is on, the built-in `codex` gets `CODEX_CONFIG={"shell_environment_policy":{"set":{"III_URL":"<the engine address>"}}}` in its environment. It puts `III_URL` in the shell Codex runs commands in: with `shell_environment_policy.inherit = "core"` in `~/.codex/config.toml`, Codex drops it, and `iii` then addresses the default engine. To leave it out, set `"iii_cli": false`, or write your own `codex` entry: it gets only its own `env`, and its own `CODEX_CONFIG`, when it sets one, is passed as it is.
- **Sign-in.** A ChatGPT login, or `CODEX_API_KEY` or `OPENAI_API_KEY` in the entry's `env`.

Codex has not been run live through acp-client yet: this section comes from the adapter's package and the fake agent's tests.
