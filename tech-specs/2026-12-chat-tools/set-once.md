# MCP servers and skills, set once

Status: design. Nothing here is built. It builds on the contract in
[README.md](README.md).

Goal: add an MCP server or a skill once, and every harness has it, with
switches per project.

## In short

- **Servers: the contract does most of it.** A server in `mcp-client` is a set
  of iii functions, and the contract gives every harness iii's functions. The
  switch per project is missing, and so is a way to bring in servers a person
  already has.
- **Skills: nothing does it yet.** Only skills in a kit's `claude-code` folder
  reach other agents, as copies in the person's home folder.
- **Proposal: five pull requests.** The first four make the point true. The
  fifth saves typing.

## 1. Today

What a person does to give an agent one server and one skill:

| Agent | Server | Skill |
|---|---|---|
| iii's own | Adds it on the MCP client page, approves it | Writes it on the skills page, or puts it in `~/.agents/skills` |
| Claude Code | `claude mcp add`, or the project's `.mcp.json` | `~/.claude/skills` or the project's `.claude/skills` |
| Codex | `config.toml` | `~/.agents/skills` or the project's `.agents/skills` |
| Other ACP agent | Its own config | Its own folder, often `~/.agents/skills` |

What each one reads by itself, and what iii's way of starting it changes:

- **Claude Code in the Chat** is the person's real CLI, started with `--bg`
  (`provider-claude-code/src/cli/bg.rs:617`). It reads its user, project and
  plugin settings. iii adds one settings file per chat
  (`provider-claude-code/src/cli/settings.rs:86`) and no MCP server. It does not
  read `.agents/skills` (tried). It reads `AGENTS.md` only where there is no
  `CLAUDE.md` (its docs, from 2.1.277).
- **Codex and other ACP agents in the Chat** get `"mcpServers": []`
  (`acp-client/src/turn.rs:796`, `acp-client/src/wire.rs:99`). They still read
  their own config.
- **A second account** links `skills` from the first. Claude Code's servers are
  copied once and drift from then on (`tmux/src/accounts/shared.rs:36`, `:123`).
  Codex's `config.toml` is linked.
- **`claude::run`** is different: it reads local settings only, and none without
  the iii plugin (`claude-code/src/run.ts:523`). So the person's own servers and
  skills are missing there. `codex::run` starts plain `codex exec`
  (`codex/src/codex/mod.rs:176`), which reads its config.

iii already reads `~/.agents/skills` (`iii-directory/src/config.rs:600`), so a
skill there reaches iii and Codex today. Claude Code is the one left out.

## 2. Servers, once the contract is built

| Subject | State |
|---|---|
| Names, schemas | Fine. Agents see iii's few tools and find `mcp::<server>::<tool>` by search. A tool whose name is over 64 characters with its prefix, or has other characters, is skipped, and the page says so (`mcp-client/src/reconcile.rs:107`) |
| `list_changed` | Fine. `mcp-client` listens (`server.rs:524`) and registers again. The agent holds no list that could go stale |
| Sign-in | Fine, and better than today: one sign-in in `mcp-client` serves every agent, and no agent sees the token |
| Resources, prompts | Work as functions. They don't show up as `@` mentions or slash commands. Good enough |
| Images | **To check while building.** iii's image block says `mime` (`translate.rs:216`), MCP's says `mimeType`. The chat endpoint must translate it |
| MCP Apps views | Missing everywhere: nothing in this repository shows them. Not part of this |
| Elicitation | Missing everywhere: `mcp-client` does not announce it (`server.rs:445`). Not part of this |
| Knowing it is there | **Gap.** The agent is not told that a server such as `linear` exists. See the last section |

## 3. How a skill reaches the others

| | Files in a folder of the chat | Skills over MCP | Files in the home folder |
|---|---|---|---|
| Claude Code finds it | Yes (tried) | From 2.1.331, not in `claude -p` or the SDK. Off for Team and Enterprise sign-ins until 21 January 2027 | Yes |
| Codex finds it | Yes, from the adapter's source | No sign of it in Codex's source | Yes |
| Asks before loading | No | Yes, in Manual and `acceptEdits` | No |
| Stale | Until the next message | No | Until the next sync |
| Name clash | We leave ours out | Prefixed with the server's name | We would overwrite, or give up |
| Off for one project | Not in the folder | Not in the list | Also turns off the person's own skill of that name |
| Left behind | One folder, deleted with the chat | Nothing | Files in every session, outside iii too |

**Choice: a folder per chat.** Skills over MCP is the cleaner idea and now a
final MCP extension. It reaches too few sessions today. Look at it again when
Codex has it.

```
<worker's state folder>/chat-skills/<chat>/
  .claude/skills/<name>   -> the skill's folder
  .agents/skills/<name>   -> the skill's folder
```

- **Claude Code** gets it with `--add-dir`. Tried with 2.1.357 in print mode:
  its skills are listed, linked folders are followed, and a name the person
  already uses gets a prefix. Two other ways failed: `additionalDirectories` in
  the settings file loads no skills, and a skill from `--plugin-dir` ignores the
  off switch.
- **Codex** gets it as a second `additionalDirectories` entry, beside the
  uploads folder (`acp-client/src/turn.rs:855`). The pinned adapter 2.13.0 reads
  `<folder>/.agents/skills`. Newer adapters fix the folder when the
  chat starts, so its path must stay the same for the chat's whole life.
- **An agent that takes no extra folder** finds skills with iii's search and
  reads them with `directory::skills::get`.
- **The person's own skill wins.** The adapter leaves out a name the agent
  already finds by itself. That also avoids showing a skill from
  `~/.agents/skills` to Codex twice.
- **Links for skills that are folders, copies for single files.** A skill
  written on the skills page is a single file `<name>.md`, and agents want
  `<name>/SKILL.md`.
- **Only valid skills go:** `name` and `description` as
  `iii-directory/src/kits/claude.rs:286` already checks.
- **What it costs in text:** Claude Code lists names and descriptions within 1%
  of the context window, Codex names within 2%. Both load the body on use. With
  many skills, descriptions get dropped. So workers' own docs stay out: search
  finds them.

## 4. The switches

**Where:** on the project's record, next to `skip_permissions`
(`harness/src/projects.rs:94`), saved by `harness::projects::update`:

```json
{ "tools_off": { "servers": ["linear"], "skills": ["deploy"] } }
```

It names what is off. A new server or skill is on, and nothing in it can grant
anything.

**Whose project:** that of the conversation at the top, as for
`skip_permissions` (`harness/src/skip_permissions.rs:201`). A sub-agent and a
side chat follow it.

**Servers.** `linear` becomes the deny pattern `mcp::linear::*`, added when the
policy is compiled. It is never saved in the chat's options, or switching the
server on again would not bring it back. Deny wins over every allow
(`harness/src/policy.rs:236`).

**What "off" does to a running chat:**

- The next call is refused, and search no longer lists it.
- A call that already runs finishes.
- A call that waits for a person is refused when it is released. That needs a
  new check: today a released call runs without one (`harness/src/deferred.rs:409`
  compiles the policy, but does not refuse the call with it).
- The project can't be read: every `mcp::*` call is refused, as in the contract's
  rule 5.

**Skills.** Off means not offered: gone from iii's own list at the next step and
from the chat's folder at the next message. It is not a ban. Text the agent
already read stays, and `directory::skills::get` still answers for that id.

**What a switch is not.** A wall. `fp::pipe`, `fp::batch` and a shell with
`iii call` run their steps past the chat's policy, as the harness README says
for every deny. The page must not claim more.

A harness older than this keeps the field and ignores it. After a downgrade,
everything is on again.

## 5. What the person already has

**Servers: offer to import, never do it unasked.** The page already imports
pasted JSON (`mcp-client/ui/src/importer.ts`). New: it finds the entries in
`~/.claude.json`, a project's `.mcp.json` and Codex's `config.toml`.

Never copied, and never sent over the engine, because payloads are kept in
traces:

- values of `env` and headers, unless the whole value is a `${NAME}` reference
- URLs and arguments that look as if they hold a secret
- OAuth tokens, client secrets, `.credentials.json`, the keychain, `auth.json`
- `headersHelper` commands

The person types those in again, and they go to the vault. The imported server
still needs approval before it starts.

iii never edits the agent's own config. So an imported server is there twice:
once through iii, with approval, and once directly, without. The page says so
and names the file to remove it from.

**Skills: no import.** iii reads `~/.agents/skills` already. For one in
`~/.claude/skills`, the skills page can say where to move it.

## 6. T3 Code

| Take | Leave |
|---|---|
| Finding servers in the agents' own files, with the list of values to enter again (`AgentMcpServers.ts`) | Handing each server to each agent (`resolveAgentTools.ts`). There every agent connects by itself, outside a common gate |
| Checking the switch at every request, not only at the start (`mcpGatewayPolicy.ts`) | The gateway per server (`McpGateway.ts`). `mcp-client` already holds the sign-ins |
| Keys kept as hashes (`McpSessionRegistry.ts`). The contract does this | A project switch that turns on what is off globally. Ours only takes away |
| | Turning a skill off by name in the agent's settings. It hits the person's own skill too |

T3 does not distribute skills. It only lists and switches those the agents find.

## The pull requests

"n23-a" is the harness part of the contract, "n23-c" the part in the adapters.

### 1. harness: a project can turn servers and skills off

- **Files:** new `harness/src/tools_off.rs`; a few lines in `projects.rs`,
  `functions/projects.rs`, `turn_loop.rs` (`:918`, `:2527`), `deferred.rs`,
  `functions/function_call.rs`, `skills.rs` and n23-a's `harness::tools::*`.
- **The person sees:** nothing yet.
- **Proof:** a made-up server with one tool. Off: iii's agent and Claude Code are
  both refused, in a running chat too. On: both work. A chat whose policy denies
  the server stays denied.
- **Depends on:** n23-a.

### 2. ade: the switches in the project dialog

- **Files:** new `ade/web/src/components/projects/ProjectToolsSection.tsx`; a few
  lines in `ProjectDialog.tsx` and `lib/backend/projects.ts`.
- **The person sees:** "MCP servers and skills" in the project's settings, one
  switch each. A server that is off everywhere shows as off and can't be turned on
  here.
- **Proof:** screenshots before and after; switch one off, and the open chat is
  refused.
- **Depends on:** 1.

### 3. iii-directory, provider-claude-code: iii's skills in Claude Code

- **Files:** new `iii-directory/src/functions/for_agents.rs` (internal: names and
  paths of the skills that go to agents); new crate `crates/chat-skills` (writes
  the folder); `provider-claude-code/src/cli/turns.rs` (`launch_flags`); the turn's
  payload in `harness/src/functions/ext_turn.rs` carries the skills that are off.
- **The person sees:** a skill written on iii's page works in Claude Code as
  `/name`.
- **Proof:** write a skill, ask for it in a new Claude Code chat, edit it, ask
  again. Turn it off, and it is gone from `/`. Delete the chat, and the folder is
  gone. `~/.claude` is unchanged throughout.
- **Depends on:** 1 for the switch. Without it, on `main` alone.

### 4. acp-client: the same for Codex and other ACP agents

- **Files:** `acp-client/src/turn.rs` (`allow_uploads` and its callers), with the
  crate from 3.
- **The person sees:** the same skill in Codex as `$name`.
- **Proof:** as in 3, with Codex, plus one agent that takes no extra folder and
  finds the skill by search.
- **Depends on:** 3.

### 5. mcp-client: bring in the servers you already have

- **Files:** new `mcp-client/src/found.rs`, internal like every `mcp-client::*`
  function; new `ui/src/FoundServers.tsx`; a few lines in `ImportDialog.tsx`.
- **The person sees:** "Found in Claude Code and Codex" in the import dialog,
  with the values to enter.
- **Proof:** made-up config files with fake secrets. No secret appears in the
  answer, the log or the trace.
- **Depends on:** nothing.

**Overlaps:** no open pull request in `iii-hq/workers` does any of this. Two
touch the same places: #2366 removes the iii plugin from `claude-code`, which we
don't build on, and #2590 changes `iii-directory`'s search, in other files.

## Decisions for the owner

1. **Should iii's skills also show up outside iii,** in a Claude Code the person
   starts in a terminal? Recommended: no. It would put files in their home
   folder. Kits do that already, and that stays.
2. **Which skills go to other agents?** Recommended: the person's own and those
   of kits. Not the workers' docs, which would crowd out the rest.
3. **Is a new server on in every project?** Recommended: yes. That is what "add
   once" means. The gate still asks.
4. **Should iii also switch the servers an agent has from its own config?** T3
   does. Recommended: not now. They never pass iii's gate, and a switch next to
   ours would look as if they did.

## In the contract since draft 4

The server's name is `iii-chat`, an empty search answers the servers a chat may
use, a released call is checked against the policy again, and the endpoint
translates images.

## Not tried

- `--add-dir` together with `--bg`, and on a chat that is resumed.
- Codex and any other ACP agent live. What stands here is from source and docs.
- Skills over MCP against a real server.
