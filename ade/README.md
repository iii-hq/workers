<div align="center">

# ade

**A single binary. A chat. A trace explorer. The whole [iii](https://github.com/iii-hq) engine in your browser.**

<p>
  <a href="#install"><img alt="Install: iii call compose::add worker=ade" src="https://img.shields.io/badge/install-iii%20call%20compose%3A%3Aadd%20worker%3Dade-0a84ff?style=flat-square"></a>
  <a href="../LICENSE"><img alt="License: Apache 2.0" src="https://img.shields.io/badge/license-Apache%202.0-blue.svg?style=flat-square"></a>
  <a href="https://www.rust-lang.org"><img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-rust-orange?style=flat-square&logo=rust&logoColor=white"></a>
  <a href="https://react.dev"><img alt="React 19" src="https://img.shields.io/badge/react-19-149eca?style=flat-square&logo=react&logoColor=white"></a>
  <a href="https://vitejs.dev"><img alt="Vite 8" src="https://img.shields.io/badge/vite-8-646cff?style=flat-square&logo=vite&logoColor=white"></a>
</p>

</div>

<p align="center">
  <a href="https://raw.githubusercontent.com/iii-hq/workers/main/ade/docs/images/console-traces.webp">
    <img src="https://raw.githubusercontent.com/iii-hq/workers/main/ade/docs/images/console-traces.webp" alt="ADE — chat and OpenTelemetry trace explorer in a single binary" width="100%" />
  </a>
</p>

## Notice: renamed from `console`

This worker used to be called `console`. Its worker identity and function namespace now use `ade`:

- worker name, binary, Cargo package and registry entry: `console` → `ade` (`iii call compose::add worker=ade`, `npx skills add iii-hq/workers --skill ade`)
- source directory: `console/` → `ade/`; dependents pin `ade` in their `iii.worker.yaml`
- function IDs: `console::*` → `ade::*` (case-sensitive), including `ade::status`, `ade::ui-manifest`, `ade::configuration-id`, `ade::ui-content`, `ade::ui::asset`, `ade::ui::on-assets-changed`, `ade::workspace::*` and `ade::compose::*`; the observable change functions `ade::workspace::on-changed` and `ade::compose::on-changed` also use `ade::`
- the `iii::console::*` stream topics, the `console` configuration entry and the asset paths shared through `iii-console-ui` / `@iii-dev/console-ui` keep their existing names

Update consumers, observers, permissions and agent function lists together with ADE. The old function IDs are no longer registered; there are no compatibility aliases.

## Install

```bash
iii call compose::add worker=ade
```

This resolves the worker, writes its declaration to `worker-compose.yaml`, and reconciles the Compose project.

## Quickstart

```bash
curl -fsSL https://install.iii.dev/iii/main/install.sh | sh
iii project init iii-app && cd iii-app
iii compose --up                 # engine on ws://127.0.0.1:49134
```

```bash
# New terminal, same folder
iii call compose::add worker=ade # UI + /ws proxy on :3113
open http://127.0.0.1:3113
```

The browser hits `/` for the SPA shell and upgrades `/ws` to the engine WebSocket — one origin, no CORS, no API base URL to configure.

### Bring up the chat stack

Chat runs on the [`harness`](https://github.com/iii-hq/workers/tree/main/harness) durable turn loop. Its manifest declares the core chat dependencies — [`session-manager`](https://github.com/iii-hq/workers/tree/main/session-manager) (the conversation store the sidebar, transcripts, and live token rendering are backed by), [`llm-router`](https://github.com/iii-hq/workers/tree/main/llm-router) (generation + the model catalog), [`context-manager`](https://github.com/iii-hq/workers/tree/main/context-manager) (the `/compact` summariser), [`document`](https://github.com/iii-hq/workers/tree/main/document) (the text of attached office documents), and the provider workers — so a single command resolves and installs all of it:

```bash
iii call compose::add worker=harness
```

For human approval of tool calls, add [`approval-gate`](https://github.com/iii-hq/workers/tree/main/approval-gate) separately. The console works without `harness`; the chat offers **Add harness** when it is missing and waits for the worker to connect before enabling messages.

Dictation is optional. Opening the console does not install `voice`. Click the microphone in the composer to install it through Compose and start dictating once the microphone is ready.

### Connect a model: the setup wizard

The provider workers install with the harness, but they need credentials before any model appears — until then the model picker reads **no models** and chat won't generate. The first time a person loads the ADE on a machine it opens a setup wizard that does this for you — never in a browser under automation (an e2e run, an agent's browser session), which gets the page it asked for. Reopen it any time from the command palette: **Set up the harness**; once setup is finished it reopens on Models, past the welcome.

1. **Models** — `ade::onboarding::scan` looks for the Claude Code and Codex CLIs and whether each is signed in (presence and paths only, never a credential), and the step recommends what it found: a signed-in Claude Code or Codex adds [`provider-claude-code`](https://github.com/iii-hq/workers/tree/main/provider-claude-code) / [`provider-openai-codex`](https://github.com/iii-hq/workers/tree/main/provider-openai-codex) and needs no key; a CLI installed but not signed in says what to do, then **Scan again**. Ticking Claude Code on a machine where it is neither installed nor signed in installs its CLI (a sign-in that works needs no CLI, so it installs nothing): the wizard adds `provider-claude-code` if it is not running, starts `provider::claude-code::install` (Anthropic's own installer, which puts the program in `~/.local/bin` and needs no terminal, sudo or Node.js) and scans again when it is done. If the install fails, or the worker is too old to have it, the row shows the command to run by hand: `curl -fsSL https://claude.ai/install.sh | bash`. A row that started checked, because of a sign-in found without the CLI, never installs by itself: if Anthropic rejects that sign-in, it offers **Install Claude Code**. The [`secrets`](https://github.com/iii-hq/workers/tree/main/secrets) worker comes with `llm-router` (a dependency, so the wizard never asks to add it), and `secrets::detect` looks for provider keys in your shell profile and the project's `.env`, shows them masked (`sk-ant…9f2c`) and recommends their providers. Each key is kept where you choose: **Encrypted** (the default; a found key is imported by the secrets worker itself, a pasted one is stored there) or **Environment variable** (the variable already in `.env` is shared as it is, or a pasted key is written to `.env`). Either way only a reference, `secret://ANTHROPIC_API_KEY` or `env://ANTHROPIC_API_KEY`, is written to the `llm-router` configuration, so no key lands in `./config`. The same choice is in each provider's key field in the model picker and in **Settings → Workers → llm-router**. Every other provider worker in the registry is listed too.
2. **Browser** (shown only when the [`browser`](https://github.com/iii-hq/workers/tree/main/browser) worker is installed and `browser::chromium::status` finds no Chromium) — one click on **Download Chromium** runs `browser::chromium::install` (about 200 MB, once per machine) and follows its progress through `browser::on-chromium-install-progress`; **I'd rather install it myself** shows the command for the OS and **Check again**. The command palette's **Install Chromium for the browser worker** and an **Install Chromium** action on a failed `browser::*` call (`chromium_missing`) open the wizard on this step.
3. **Explore iii** — setup is recorded as finished, and the step offers the project's example prompts, the learn-iii tour, or closing the wizard to explore alone. Explore on my own is already picked and its button has the focus, so Enter closes setup into a chat. The prompts come from `onboarding.yaml` in the project folder (`ade::onboarding::prompts`, read on each call; a missing or invalid file shows none): each one has a `title`, an optional `description`, the `agent` profile it runs with, the `prompt`, and `models`, a priority list of `{ provider, model, effort? }`. Clicking one opens a new chat with the prompt in the message box (not sent), its agent profile selected, and the first listed model the router serves here, at that effort; with none available the chat keeps its usual model.

   `onboarding.yaml` may also list registry kits under `kits:` (`<handle>/<name>`, optionally `@<version>`; the harness template lists `iii/deepwork`). The wizard installs them in the background as soon as it opens, one at a time, with `directory::download-kit {kit, apply: true}`; the install keeps going if setup is skipped or closed, and runs once per page load. After setup has been finished or skipped on a machine, every page load checks the kits again, wizard open or not, so a failed kit is retried by a reload. A kit already installed is `up_to_date`; one whose plan was not applied automatically (for example because a profile with the same id exists) is reviewed in Agents & Skills → Kits. A kit that fails before the Directory saves a plan is named on Explore iii and, once setup is closed, in a corner notice, each with **Try again**. A project whose iii-directory has no kit support installs nothing.

Nothing is added without a click, and every worker a step adds is named before it runs and logged as it is added: iii is composable, and each worker adds behavior to the project (`worker-compose.yaml`). The wizard keeps everything else in plain words (no function ids, configuration entries, key references or paths); the actions behind each step are `compose::add`, `secrets::import` / `secrets::set` and a configuration write. Finishing or skipping is remembered per machine in `<data_dir>/onboarding.json` (`ade::onboarding::get` / `::set`).

The wizard opens by itself only where it can help: never once a model is connected (the router already serves one from a running provider worker), never when the router cannot answer, and never where it is turned off. A deployed ADE starts with an empty data directory, which reads as a first run, so turn it off there: `onboarding.auto_open: false` in the ADE configuration (**Settings → Workers → ADE → Setup**), or `III_CONSOLE_ONBOARDING_AUTO_OPEN=false` in the worker's environment for one environment whatever the configuration says. `ade::onboarding::get` reports the result as `auto_open`. The command palette opens the wizard either way.

After setup, every place that takes a provider key uses the same field: **Configure** in the model picker (applied at once, then checked — a key the provider refuses lists no models and is flagged as such), **Settings → Workers → llm-router**, and **Settings → Workers → judge-typesafe** (both apply on Save). It shows the reference and the masked key with **Replace** and **Remove**, offers a key found on the machine, and moves a plain-text or `${VAR}` value into the secrets worker. Where the consumer resolves `env://` references (the `environment` prop; `llm-router` does, `judge-typesafe` does not yet), it also offers keeping the key as an environment variable in the project's `.env`. Injected worker forms get it as `host.components.SecretKeyField`. A configured provider that lists no models stays in the picker, so its key can be fixed from there.

Keys can come from the environment two ways. An `env://ANTHROPIC_API_KEY` reference is read by the secrets worker from the project's env file each time it is resolved, so an edit applies without a restart; the file is `.env` unless the secrets worker's `env_file` names another (one per environment or namespace, e.g. `.env.staging`), and the key field and the wizard name the configured file. Without any reference, `llm-router` falls back to a provider's credential env var (e.g. `ANTHROPIC_API_KEY`), read in the router's own process — in the harness template that means the project's `.env` plus `iii call compose::restart worker=llm-router`. See [`llm-router`](https://github.com/iii-hq/workers/tree/main/llm-router#configuration) for the credential model.

Pick a model in the composer and send — the turn streams back through the harness loop.

<details>
<summary><strong>Programmatic check from the SDK</strong></summary>

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let result = iii.call(CallRequest {
        function_id: "ade::status".into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(5_000),
    }).await?;

    println!("{result:#?}");
    Ok(())
}
```

Returns `{ http_port, engine_url, version }` — useful for liveness and readiness probes.

</details>

## Why `ade`

- **One port, one binary.** The React UI is baked into the executable with [`rust-embed`](https://docs.rs/rust-embed), and the engine WebSocket is reverse-proxied at `/ws` on the same origin. No CORS preflight, no side-car static server, no `dist/` directory to deploy. See [`src/assets.rs`](src/assets.rs) and [`src/proxy.rs`](src/proxy.rs).
- **Live engine, live UI.** Functions, models, traces, and chat sessions all stream over a single WebSocket via the iii browser SDK. Mention any registered function with `@`, switch models on the fly, and watch the trace appear in the panel next to you. See [`web/src/lib/iii-client.ts`](web/src/lib/iii-client.ts).
- **Built for production.** SIGINT *and* SIGTERM graceful shutdown (so `docker stop` and `kubectl delete` actually drain), URL credentials redacted from logs, immutable cache headers on content-hashed assets, and a fully self-contained binary with no runtime filesystem deps. See [`src/main.rs`](src/main.rs).

## Features

### Chat

A purpose-built agentic chat UI on top of [Lexical](https://lexical.dev). Lives in [`web/src/components/chat/`](web/src/components/chat).

- **Two modes** — `ask` and `agent` toggle right in the composer
- **Harness** — on an engine with `harness::harnesses::list` (chat harnesses), the composer's bar starts with the chat's harness: iii by default, the catalogue in a menu with each harness's state (Ready, Sign in, Install, Soon; only a Ready one can be picked). Between turns, a started chat can move to another agent that supports switching (`harness::switch`, after a confirm): the new agent gets the earlier messages as text, and the menu says why a row can't take the chat. The session records it (`session::ensure`, then `harness::send`), its mark shows in the chat list, the header and each answer's footer ("iii · Claude Opus 5.5"), and the composer shows only the controls the harness describes (model, effort, profile, attachments, `/compact`). An answer another harness wrote, before a switch or in an imported conversation, names that harness and its model id in its footer ("Codex · gpt-5.5"). **Settings › General › Harnesses** lists them, with iii's models and providers
- **Live model picker** — provider-grouped from the chat's harness (`harness::harnesses::models`, re-read on `harness::harnesses::on-models-changed`; iii's list is the router's), or from `router::models::list` on an engine without it; static fallback (OpenAI, Anthropic, Google) when the catalog is unreachable
- **`@`-mentions** — one paged menu over every function registered against the engine _and_ the files under the session's working directory (the shell worker's `.gitignore`-aware quick-open search); a file pill carries an optional line window (`#file(src/a.ts:12-40)`), opens the shell explorer on those lines when clicked, and is what the shell's "Reference in chat" selection action inserts. A whole-file or folder pill is a reference — the token reaches the model as-is and the agent reads the file or lists the folder on demand; only a line window is read at send time and attached inline as an `<attached-file …>` block
- **`/compact` slash command** — sent to the harness like any message; `harness::send` runs it as a server-side compaction (summarising older history via the `context-manager` worker, keeping a recent tail verbatim) instead of a turn, so it means the same from every client and survives this tab disconnecting. Every device watching the session sees it start (a "compacting the conversation…" row and "compacting context" on the status line) and end (the compaction marker, or a notice saying why not), and the context meter updates. The durable transcript is untouched — the marker renders from the `compaction` session entry and the summary anchors future turns (and the next `/compact`, which updates it in place instead of re-summarising from scratch). Text after the command — `/compact keep the schema decisions, drop the CSS detour` — is one-shot guidance for the summariser on what to keep, drop, or emphasise
- **Attachments** — multi-file picker with text/image previews
- **Function calls** — running / pending / error cards; consecutive calls collapse to the latest and expand as one tight stack, while rich code/screenshot displays, approvals, and live calls stay visible; intermediate agent prose summarizes the completed batch; pending approvals use **approve/deny** gating (`approval::resolve`), and an answer counts only for the request on the card. The approve, deny and always commands answer the row last clicked or focused, a message or a call, and are off while it does not wait; when no row was used yet, they answer the only waiting call, even if it is out of view
- **Background shells and monitors** — a conversation on a harness whose `harness::harnesses::list` row declares `capabilities.background` (iii, for its agents' `shell::exec_bg` jobs, and Claude Code, `claude-code`), on an engine with all four of that harness's background functions (`<harness>::background::list`, `read`, `stop`, `on-changed`; internal; the chat harnesses spec, H26), shows what the agent left running: a row in the composer strip while something runs ("2 shells · 1 monitor", the oldest one's clock) opens the list (a bottom sheet on a phone); an item opens its live output or a monitor's events, with Stop; a shell's call gets a chip ("Running in background · shell 2", "Exited 1", "Lost", "Stopped by you") and a monitor's call a card with its last five events. Only a running item is green; a nonzero exit, a lost item and a failed stop are red. A sub-agent's conversation shows the items it started. Without the capability or any of the four functions, nothing shows
- **Checklist** — the agent's execution list (`harness::todo`, read from `harness::status` → `todo`) is a strip above the composer: the done count and the current step, opening onto the whole list by group. It stays while a step is open; a finished list leaves the strip at once and is kept under **Checklists** in the context pane, newest first, each opening onto its steps. The transcript draws no rows for the todo calls, only one "Checklist started · 4 steps" (or "updated", "completed", "cleared") notice per exchange. A screen reader hears the done count and the current step each time the list moves, and "Checklist completed" when it leaves the strip
- **Streaming** — abortable mid-flight; live thought stream removed from the DOM on completion
- **Markdown** — GFM, code blocks with [prism-react-renderer](https://github.com/FormidableLabs/prism-react-renderer), syntax-highlighted JSON inputs and outputs; a picture from another origin is a chip naming its host until you tap "Show picture"; a link to a pull request, an issue or a ticket (GitHub, GitLab, Bitbucket, Forgejo, Gitea, Jira, Linear) has its symbol in front, green when it is open, purple when a pull request is merged or an issue is done, red when a pull request was closed, and grey for a draft, for an issue closed as not planned or as a duplicate, for one whose state nobody knows, and for one that isn't linked to the chat. Pointing at a linked one shows its title and state, which a screen reader hears too
- **Conversation sidebar** — create, delete, auto-title from the first message; **Conversation details** (F2, a double-click or the row menu) edits the name, the one-line description, the agent's switch and the project in one `session::patch-meta` (`session::set-meta` on an older session-manager). On an engine with chat projects (`harness::projects`, chat-projects phase 1) the list groups by project — the project's icon (the one in its repository, else letters from its name, or the symbol, letters, emoji, picture or coloured folder set in **Edit project**), the folder count, the 3 newest conversations then "N more", "No project" last — with **New project**, **Edit project** and **Move to project**; without them it groups by folder as before. Saved folders live in `harness::folders` ("Add folder"), with the old `harness::projects` ids on an older harness
- **Chat rows** — a chat is a card: its project with its icon, or its folder, and what it does in words ("Working 3m", "Approval", "Input", "Limited", "Failed", "Done", else its age) stand above the title, the harness that runs it beside it, and a line below opens when there is something for it, such as sub-agents at work. Two badges name the chat's pull requests and issues, with the number of the one or how many there are, in the colour of their state and with how the checks stand (`9/22`); several open their list, and the list reads none of it itself: `harness::links::standing` says it, and what an open chat has read. Resting on a row shows the whole title, the folder, the model, the agent and the status; pin and archive are on it while the pointer is. A sub-agent's row keeps one line, and **Rows** in the list's view options gives every chat one line ("Compact"). **Settings › Appearance › Chat rows › Customize** puts each item on the top, middle or bottom line or hides it, by dragging or with the arrow keys; each browser keeps its own layout
- **Chat header** — the name, the description in a muted line with "by agent · 2m" when the agent wrote it (`harness::set-description`, whose calls the transcript hides), the project and folder chips, and the context pane button (⌘⌥0 / Ctrl+Alt+0)
- **Context pane** — Checklists first (the lists the agent finished, read from `harness::status`), then Agents, Pull requests and issues, Links, Attachments and Images, read from `harness::context-items` when the engine has it (the whole conversation, not only the loaded window; the pane parses the loaded transcript otherwise), then Tracking, Project, Tickets and Observers; a row whose item the conversation names has "Show in conversation". With a harness that has `harness::link` and `harness::unlink`, **+ Link** in Pull requests and issues takes the address of a pull request, an issue or a ticket of any service, or a number (`482`, `#482`, `gh pr checkout 482`) of the folder's GitHub repository, and shows which one it is before you link it; **Unlink** in a linked row's menu takes it off. An older harness shows what is linked and offers neither. While the pane is on screen, the running checks of its open pull requests are counted again every 20 seconds, others every two minutes, with `gh`. On a phone it is a drawer from the right with filter chips and the item count on the header button
- **Settings › General › Chat** — Projects (the list, New project) and Session descriptions (`descriptions.agent_writes` through `harness::chat-settings`), shown when the engine has them
- **Context-usage meter** — token estimate with warn / danger thresholds and a `/compact` nudge
- **Session ID** — copyable, deep-links every conversation into the trace explorer via `iii.session.id`
- **Working directory follows the session** — when the harness moves a session's working directory (a metadata event whose `fs_scope.moved_from` equals the chat's folder), the chip, the IDE pane and later sends switch to `fs_scope.root`, and an open chat gets a "moved" row; the ADE writes no metadata for it, and a live metadata event without `moved_from` never re-roots a chat (a session re-list takes the stored root as is)
- **Persistence** — conversations, active id, last model, sidebar state — all in `localStorage`

### Import local conversations

Use **Import conversations** in the chat sidebar to discover, preview, and select histories on the machine running ADE. Codex uses `CODEX_HOME` (default `~/.codex`); Claude Code uses `CLAUDE_CONFIG_DIR` (default `~/.claude`). A container needs read access to these directories. The browser's local filesystem is not scanned.

- Every import creates a new, independent, editable ADE session. Importing the same source again creates another copy. There is no subsequent synchronization with the original.
- The exception is **Continue in Codex** (`continue_in`), shown for a Codex history: the chat runs on Codex, and its first message resumes the session, with everything Codex remembers. The folder is the folder of the thread's latest own settings, else the folder it started in. A session continues in one chat only (an earlier import, or the ADE's own chat on that agent, counts), and the import fails when another chat already continues it or the history names no folder. A Codex session still open in another Codex client fails each message until it is closed there or that client quits (Codex can keep it for up to a minute after its terminal window closes: send the message again); to give up, switch the chat to another harness, or delete it and import the history again as a copy (Continue off). After a message in the chat, a terminal `codex resume` finds the session held (Codex opens it read-only) until the chat's agent process stops (acp-client's `idle_timeout_s`, 10 minutes by default, after it goes quiet; later while its sub-agents run). Codex refuses only while both are open: turns typed in a terminal while the chat's agent is stopped are remembered by the agent but not shown in the chat. When the agent cannot resume the session, a new agent session gets the earlier messages as text. The chat's messages go into the agent's own history, so importing that history again as a plain copy repeats them.
- **Continue in Claude Code**, shown for a Claude Code history when [`provider-claude-code`](https://github.com/iii-hq/workers/tree/main/provider-claude-code) has `claude-code::harness::adopt`: the chat runs on Claude Code, in the folder the session was started in, and works as one that began in the console. Claude Code's worker writes the earlier messages itself, as it draws its own chats (reasoning, commands and sub-agents included; not pictures, nor what `/rewind` took back), so none are copied from the file here. A session that is closed is resumed by the chat's first message, under the same id. One that is open in a terminal shows in the chat as it goes, and a message from the chat goes on in a copy; to go on in the same session, close it in the terminal after the import and before the chat's first message, or type `/bg` there. A session continues in one chat only, the console's own included, and the import fails when another chat has it, its folder is gone or its messages could not be written.
- A Claude Code session that starts in a terminal is also offered without the dialog, once something was said in it: a notice above the chat list's usage footer (a marked button while the list is hidden) continues it with **Continue here**. **Not now** is for that session, in every browser, and Settings › Chat › **New Claude Code sessions** turns the question off. It needs `claude-code::terminals::list`.
- A session of another agent that lists its sessions (such as OpenCode, Grok Build, Antigravity, or an agent you declared) continues through `ade::conversations::attach { harness, agent_session_id, cwd, title, own_title? }`: it creates a chat with the title the dialog shows, on that harness, in the session's folder (`fs_scope.root`), marked as imported (`external_source` is the harness id, `external_session_id` the agent's id), and binds it to the agent's session, so the chat's first message asks the agent to resume it. The chat opens with the session's earlier messages as the agent replays them (`adopt` with `history: true`, up to three minutes), followed by a notice that the agent does not say when each was sent (and after one that its earliest messages are not shown, when the history was cut); when the agent cannot replay them, replays none or fails, it opens empty, with one line in place of the welcome that says the agent keeps them. A listed session may be one the agent cannot resume; the first message then starts a new agent session and the chat shows a notice, and that session gets the earlier messages the chat holds as text. The same one-chat rule applies: attach fails, and leaves no chat behind, when another chat already continues the session, the folder is gone, the agent does not accept the id, the harness does not answer, or the earlier messages could not be written. In the dialog, the source menu lists, after Codex and Claude Code, every ACP agent that is ready or waiting for a sign-in (one that cannot list its sessions says so when picked; Codex and Claude Code keep their own sources). Picking one starts that agent for up to a minute (agents started through npx take longest) to ask it for its sessions. A signed-out agent shows its sign-in sentence with **Check again**; a list that failed shows the error with **Retry**. At most 500 sessions are listed (20 pages, 60 s), and a line under the list says when it was cut. A session with no title is named by its folder's last part and, when the agent gives one, the day of its last update (`workers · Oct 25`); its chat is then named by the first message shown (by the chat's first message when none was copied), while a session's own title stays (`own_title`). The absolute path of a folder, typed in the folder field and applied with Enter, narrows the list; an agent that lists per folder (Grok Build) shows nothing until one is entered. Opening a listed session (a click, Enter or an arrow key; the dialog's own pick of the first row does not count) shows the end of it as the agent replays it, through `acp-client::sessions::preview`: the agent starts for the call (up to a minute) and stops, one session at a time, and an answer is kept until the dialog closes or a continue run ends. An agent that does not replay sessions says so once, and a replay that fails shows the error with **Try again**; the session can still be continued either way. A session a chat already continues is not replayed.
- Copies (Continue off, and Codex histories) include user and assistant text, the commands the agent ran with their recorded output, original message timestamps, and available model metadata. Reasoning, attachments, and subagent histories are omitted. Source files are never changed.
- Commands become the console's own function rows: Codex `CommandExecution`, `FileChange`, `McpToolCall`, and `WebSearch` items, and Claude Code `tool_use`/`tool_result` blocks, are stored as `function_call` blocks with matching `function_result` entries. They keep the source's tool names (`exec`, `apply_patch`, `Bash`, `Read`, …) and never re-run. Planning comes across too: Codex `update_plan` calls become function rows with their recorded output, a Codex plan-mode proposal (its latest revision) becomes an assistant message, and Claude Code's `TodoWrite` and `ExitPlanMode` calls are carried like any other tool. Results the source filed on a sibling branch of a parallel batch are placed right after the call they answer.
- After a plain import, choose an ADE model and working directory to continue through the normal composer; the original project path is provenance only and grants no filesystem access. A continued chat runs in the folder named above. Rename, compact, and delete work normally.
- Native readers support Codex 0.154.0 completed-item events and Claude Code's main conversation branch (checked against Claude Agent SDK 0.3.173). Older Codex histories without completed-item events and rewound Codex histories are unsupported; discovery reports skipped histories.
- Discovery is paginated and reads files incrementally. Preview shows the last 50 messages; import copies the full history. What a Claude Code session said before it was compacted is part of it. A line of the file that was cut in the middle of a write is left out, and the preview says how many were, as it says when a message follows one that is not in the file. A history that cannot be listed is counted under the list, with the reason (`skipped_histories` in the answer of `ade::conversations::discover`). The search finds a title, a folder, or an id by its first eight characters or more.

Deploy the matching ADE and Harness changes so a plain import (a session with imported history and no prior turn) requires its initial ADE model and working directory; a continued or attached chat already has its harness and folder. Sessions that explicitly carry `read_only: true` remain protected.

### Mentions

Workers define what a chat can mention (see
[`crates/mention-contract`](../crates/mention-contract/README.md)). In the
composer, `@` lists the providers beside functions and files, and from two
characters on searches every provider, one group each; Tab (or Enter) on a
provider scopes the menu to `@<provider>:` and its own search. A picked item
is inserted as `@<provider>(id="…")` and shows as a pill with its icon and
name, in the composer and in sent messages; hovering a pill shows the item's
preview card — the generic one, or the worker's own
(`host.mentions.registerRenderer`) — and clicking it opens the item. What
the agent was told about the mentions shows as a quiet "Context for the
agent" row in the turn. The ADE worker itself provides `@trace`:
`ade::mentions::trace::search` / `ade::mentions::trace::get` wrap
`engine::traces::list`, and a trace pill opens the traces screen on that
trace.

### Traces

Full-fledged OpenTelemetry explorer over `engine::traces::*` and `engine::logs::list`. Lives in [`web/src/pages/TracesV2/`](web/src/pages/TracesV2).

- **Live timeline strip masthead** — every span streamed in real time, with a shared funnel as the volume control
- **Two detail visualizations** — lane timeline (same visual grammar as the strip) and a waterfall tree virtualized for huge traces
- **Rich filtering** — status, time presets, min/max duration, arbitrary attribute key/value pairs, debounced free-text search, saved views
- **Group by** — server-side aggregation with lazy per-group member expansion
- **Span detail tabs** — info, attributes, events, errors, OTel logs, context (baggage), links
- **Live updates** — the engine's coalesced `observability::on-span` source (trace ids only) drives a re-read of the touched traces; one seed read, then notify-then-query, no polling and no stream worker

### Worktrees

The human window into the [`worktree`](https://github.com/iii-hq/workers/tree/main/worktree) worker: parallel agent checkouts, ownership, and land outcomes. Lives in `web/src/pages/Worktrees/` and [`web/src/components/chat/`](web/src/components/chat). The whole surface is presence-gated: it appears only while the worktree worker is connected to the engine (the nav entry and picker tab hide; a direct `#/worktrees` hit lands on an install notice).

- **Graph page** (`#/worktrees`) — repo, worktree, and owning-session nodes from `worktree::list { include_status: true }`, refreshed live off all six `worktree::on-*` lifecycle functions (poll fallback while observers are unavailable), with a per-worktree detail panel: branch, base, advisory dev port, clean / ahead / behind, diffstat, and the integrated marker for squash- or rebase-landed branches
- **Picker tab** — the chat working-directory picker grows a **worktrees** tab next to directory browsing: picking a managed worktree validates the path and claims it for the conversation's session; the console-made claim auto-releases when the conversation points elsewhere (best-effort; the worker's prune sweep is the durable backstop). Worktrees with a land in progress are listed but not retargetable
- **Working-dir badge** — a conversation rooted in a managed worktree shows branch, short id, dirty `*` / ahead `+n` indicators, and a lifecycle dot instead of the plain path chip; the raw path stays reachable as the tooltip
- **Live land notices** — `worktree::on-landed` / `worktree::on-land-blocked` events surface in the chat as notices (target branch and merged sha, or the block reason and conflicted files) and refresh the badge

### Memory

The human window into the [`memory`](https://github.com/iii-hq/workers/tree/main/memory) worker: named banks of always-injected markdown rules and auto-extracted memories. Lives in `web/src/pages/Memory/`. Presence-gated like Worktrees: the page appears only while the memory worker is connected (a direct `#/memory` hit lands on an install notice).

- **Bank rail** — every bank with live memory / pinned / rule counts and inline create
- **Rules tab (first)** — the bank's markdown rules as in-place editors (save appears only on edit; delete asks to confirm); the agent appends learned standing instructions to the auto-managed `learned` rule as you correct it in chat
- **Memories tab** — server-paged newest-first list with pin / edit-in-place / tombstone delete, a show-history toggle, and search that runs `memory::recall` (the ranked scorer, not a client filter)
- **Graph tab** — entity hubs with memories as spokes: level-of-detail for large banks, draggable nodes, wheel zoom/pan, click a node for an inspect card
- **Preview tab** — the whole turn before it happens: `memory::preview` composes the exact system-prompt rules section and the appended memories (relevance cut + budgets applied) for a hypothetical question, with clickable example questions from the bank's own content
- **Live** — the page re-reads off `memory::on-item-changed` / `memory::on-bank-changed` (poll fallback), so memories appear the moment they're learned
- **In chat** — a bank picker in the composer (session metadata `memory_bank`) and a memory chip on each assistant reply naming the bank, how many rules and memories fed the turn, and whether recall ran semantic; click it to expand the exact records

### Live catalogs

The composer's `@`-mentions and the model picker pull from the engine in real time.

- `coder::search` (shell worker, path-only, fuzzy, `respect_gitignore`, no dot-entries) — the files half of the `@` menu, one call per settled keystroke → [`web/src/lib/file-search.ts`](web/src/lib/file-search.ts)
- `engine::functions::list` — TTL-cached function list (`VITE_FUNCTIONS_LIST_CACHE_MS`, default 10s) → [`web/src/lib/functions-catalog.ts`](web/src/lib/functions-catalog.ts)
- `router::models::list` — provider-grouped model catalog, refreshed live by observing `router::models::on-changed` → [`web/src/lib/models-catalog.ts`](web/src/lib/models-catalog.ts)

### Theming

Light and dark themes via `data-theme` + CSS custom properties. Persisted to `localStorage` with an inline init script in `index.html` to prevent flash-of-wrong-theme on first paint. Settings, Appearance has colour themes beside them, and reads and writes theme files; the format is in [`docs/iii-theme.md`](docs/iii-theme.md).

### Worker SDK surface

`ade` registers a health probe for `engine::workers::info` smoke tests, plus the workspace functions that let an agent show the human a screen next to the conversation:

| Function | Input | Output |
|---|---|---|
| `ade::status` | `{}` | `{ url, http_port, engine_url, version }` |
| `ade::workspace::list` | `{}` | `{ tabs: [{ id, name?, columns, screens, sizes, active }], active_tab_id }` |
| `ade::workspace::open` | `{ screen, session_id?, relative_to?, direction?, sizes?, activate? }` | `{ tab_id, column, placement, screens, sizes, activated }` |
| `ade::workspace::close` | `{ screen, session_id? }` | `{ tab_ids }` |
| `ade::workspace::get` (internal) | `{}` | `{ value, path }` — the raw layout document and the file it lives in |
| `ade::workspace::set` (internal) | `{ value, expected_revision? }` | `{ ok }` — replaces the document wholesale (the SPA's read-modify-write path). Every write stamps the document's `revision`; with `expected_revision` older than the stored one, nothing is written and the call fails `WORKSPACE_CONFLICT` |
| `ade::themes::list` | `{ id? }` | `{ themes: [{ id, name, made_by, can_change, light, dark }], color_names, theme? }` — with `id`, `theme` has its colours in the form `set` takes |
| `ade::themes::set` | `{ id?, name?, light?, dark?, session_id? }` | `{ id, shown, adjusted, note }` |
| `ade::themes::read` (internal) | `{}` | `{ themes, change? }` — the added themes with their colours, and the one an agent wants to show right now |
| `ade::themes::save` (internal) | `{ theme }` | `{ ok }` — a person's save |
| `ade::themes::delete` (internal) | `{ id }` | `{ ok }` |
| `ade::themes::shown` (internal) | `{ change, adjusted, visible }` | `{ ok }` — a window is about to show an agent's theme; `false` when it is too late for that |
| `ade::chat-rows::arrange` | `{ items?: [{ item, line, before?, at? }], same_height?, title_wraps?, reset?, session_id? }` | `{ shown, changed, arrangement?, note }` — `arrangement` is what the rows have now, in the form `arrange` takes |
| `ade::chat-rows::read` (internal) | `{}` | `{ changes: [{ id, session_id, items, same_height?, title_wraps?, reset }] }` — what agents wanted to change in the last 4 seconds, oldest first |
| `ade::chat-rows::shown` (internal) | `{ change, arrangement, changed, compact, unplaced? }` | `{ ok }` — a window is about to show one of the `changes`; `false` when it is too late for that. With `unplaced`, a move whose `before` isn't on its line, it shows nothing and the agent's call is refused. The agent hears what the first window says |

A screen is `chat`, `chat:<session-id>`, `traces`, `workers`, or `ext:<page-id>` for a worker page (`ext:ide`, `ext:browser`, `ext:editor`, ...). Call `open` with `{ screen: "chat", session_id: "<id>" }` to open a panel pinned to one conversation; the structured input is persisted as `chat:<session-id>`, and opening that exact session again reuses its existing panel. The workspace layout is stored by the ADE worker in `<data_dir>/workspace.json` (`data_dir` is a `console` configuration setting, default `data/ade`) and every write calls `ade::workspace::on-changed` (no args, empty event: re-read with `list`), which each browser pointed at this engine observes to pick the change up at once (every observer also gets one ring of its own when it is accepted, which catches a browser up after its first read and after each reconnect; a tab polls only until that first ring arrives, and re-reads when it regains focus); it is ephemeral per-instance state and is deliberately kept out of the committed configuration YAML. `open` stays on the active tab when it already shows the screen, else switches to the tab that does, else places the screen beside an anchor column (adjacent empty column, any empty column, new column), else opens a fresh tab; `placement` reports which (`existing`, `empty_column`, `new_column`, `new_tab`). The anchor is `relative_to` — a screen in the same vocabulary, defaulting to `chat`, which matches whichever chat panel the active tab shows — and `direction` (`right`, the default, or `left`) picks the side of it. A named anchor (anything but `chat`) is looked for in every tab, the active one first, because the active pointer is whichever browser clicked last; an anchor mounted nowhere puts the column at the end of the active tab. `activate` (default `true`) stamps a function activation every time, pointer moved or not, so every open console switches to the tab holding the screen. `sizes` sets the tab's column widths — one positive number per column of the tab AFTER the call, normalized by their sum — in the same write that places the screen, so no other writer can land between placement and sizing; `list` reports the current widths to compute them from, and a list that does not match the column count fails with `WORKSPACE_INVALID_SIZES` rather than being ignored. It never replaces a mounted screen. `close` detaches the screen everywhere it is mounted and is idempotent; pass the same `screen: "chat"` and `session_id` to close one pinned conversation panel. Unknown screens fail with `WORKSPACE_INVALID_SCREEN`; an unreadable or unwritable `data_dir` with `WORKSPACE_UNAVAILABLE`.

`ade::themes::set` makes or changes a colour theme, or with `id` alone shows one that is there. A theme is names and plain colours (`#rrggbb` or `oklch(L C H)`), nothing else; `background` and `primary` are enough. A field or colour name that isn't there is refused with `THEMES_INVALID`, which names it; so is an `id` to show, or to list the colours of, that no theme has. It shows in the browsers that have the asking chat open, over the theme the person chose, with Undo and Keep (in every tab of such a browser, like a theme the person chooses); without such a browser, or with one in the mode the theme has no colours for, `shown` is `false` and `note` says which. Which chat asks comes from the harness, else from `session_id`, and decides only where it shows. The window paints it through the same guard as every theme, so text, buttons and warnings can be read and told apart; `adjusted` names the colours it moved. [`tests/asks_for_a_look/run.sh`](tests/asks_for_a_look/run.sh) tries on a real model whether it is called when a person asks for a look, and only then: at least 21 of 24 calls right, at most 1 of 24 that nobody asked for. It runs every Monday (`.github/workflows/ade-look-eval.yml`). An agent can change a theme an agent made until a person keeps it (`THEMES_NOT_YOURS` otherwise), and a mode in the change replaces all colours of that mode; agents have at most 10 such themes and change the look and the chat rows at most 4 times a minute, counted together (`THEMES_TOO_MANY`); a theme counts when it is saved or a window shows it. The themes are in `<data_dir>/themes.json`; a broken file fails with `THEMES_UNAVAILABLE` and is never written over. Which theme is chosen is each browser's own.

`ade::chat-rows::arrange` moves what a row of the chat list shows, and takes the same way to the window as a theme: it shows where the asking chat is open, over what the person arranged, with Undo and Keep. A call names only what moves. The items are `title`, `project_icon`, `project_name`, `pull_request`, `issues`, `harness`, `sub_agents`, `time` and `spacer`, the lines `top`, `middle`, `bottom` and `hidden`; what comes after a spacer stands on the right. `time` is the age of the chat. Its status (working, waits for you, done) always stands at the end of the top line and can't be moved or hidden. `at` is the place in the line, counted from 0, `before` the item on that line to stand in front of; without them an item goes to the end, or in front of `time` where that ends the line, so `[{"item": "pull_request", "line": "top"}]` puts the pull request at the top. `reset` starts from iii's own arrangement, not from what the person had. Whatever isn't there is refused with `CHAT_ROWS_INVALID`, which names it and what there is; so are `title` and `spacer` on `hidden`, and a `before` that isn't on the line when its item goes there, which the window finds out. What a window took counts, together with changes of the look, at most 4 in a minute (`CHAT_ROWS_TOO_MANY`); a refused call or one no window shows costs nothing. Nothing is stored here: the arrangement is each browser's own, and `arrangement` is what the window says it has. It is missing when it has more than the 24 entries `arrange` takes. Sending it back at once changes nothing, but it is no copy to go back to later: spacers added meanwhile stay on a line it names none for. Undo brings back what the person had. The look's eval (`tests/asks_for_a_look`) tries this function too, by the same limits.

Defined in [`src/functions/status.rs`](src/functions/status.rs), [`src/functions/workspace.rs`](src/functions/workspace.rs), [`src/functions/themes.rs`](src/functions/themes.rs) and [`src/functions/chat_rows.rs`](src/functions/chat_rows.rs); the file stores are [`src/workspace_store.rs`](src/workspace_store.rs) and [`src/theme_store.rs`](src/theme_store.rs).

### Observable functions

The console hosts six private functions other workers and its own tabs observe. Each handler returns the event it is called with; none can be called from outside the console.

| Function | Args | Delivery | Event |
|---|---|---|---|
| `ade::ui::asset` | `{ kind: 'script' \| 'style' \| 'module', path }` | its own: when the observer is accepted, the console calls the function with `{ path }` for that observer alone, its deliver hook calls the target (the worker's content function) through the observer with `{ path }`, and the console serves the bytes the target answers. An observer announced again after its worker reattached is fetched again. A later observer of the same path supersedes it (`UI_ASSET_SUPERSEDED`); a failed fetch rejects it (`UI_ASSET_FETCH_FAILED`, `UI_ASSET_TOO_LARGE`); an invalid `kind` or `path` is `INVALID_ARGS` | the target receives `{ path }` and answers `{ content, content_type? }` |
| `ade::ui::on-assets-changed` | none | iii delivers every call; each new observer also gets one call of its own once it is accepted (metadata `for_observer`), `{ op: 'sync', assets }`, delivered like every call | `{ op: 'sync', assets }`, `{ op: 'set', asset: { path, kind, hash } }` or `{ op: 'delete', path }` |
| `ade::workspace::on-changed` | none | iii delivers every call (store writes, throttled); each new observer also gets one call of its own once it is accepted (metadata `for_observer`), delivered like every call | `{}` — re-read `ade::workspace::list` |
| `ade::themes::on-changed` | none | as `ade::workspace::on-changed`, after every change to the added themes and when an agent shows one | `{}` — re-read `ade::themes::read` |
| `ade::chat-rows::on-changed` | none | as `ade::workspace::on-changed`, when an agent arranges the chat rows | `{}` — re-read `ade::chat-rows::read` |
| `ade::compose::on-changed` | none; filter on `input.kind`, `input.file`, `input.namespace` | iii delivers every call; the first observer starts the state watch, the last one closes it | `{ kind, file, namespace, state_dir, path, captured_at }` |

```ts
// ship a script asset (iii-console-ui does this for Rust workers)
iii.observe(
  { function_id: 'ade::ui::asset', args: { kind: 'script', path: 'mywork/page.js' } },
  'mywork::ui-content',
)

// follow the workspace layout from a page
iii.observe('ade::workspace::on-changed', 'mywork::layout-changed')

// follow one compose file
iii.observe(
  { function_id: 'ade::compose::on-changed', filters: { 'input.file': { $eq: '/srv/worker-compose.yaml' } } },
  'mywork::compose-changed',
)
```

The console itself observes `configuration::on-updated` (its own entry, with `ade::on-config-change` as the target), `harness::hook::on-pre-call` (args `{ functions: ['ade::working-directory::propose'] }` and the context-tracking functions) and `harness::hook::on-pre-generate` (working-directory and context-tracking guidance).

### Workers screen and the compose project

The `workers` screen lists every worker the compose daemon runs, grouped into what needs attention, registry packages and local-path workers, plus the workers connected to the engine outside compose. A container opens on its followed log (`compose::logs`), its Source (pin another registry version through `compose::add`, which restarts only that container, or point a local worker at another checkout), its Settings (run script, `start_after`, environment, `config_override`) and, while connected, the functions it registered. The project view shows the start order, which packages have newer releases, the compose file and the daemon; **Add worker** declares one from the registry or a local directory. Lifecycle is the daemon's own `compose::*` functions; `add`, `update` and `remove` run as compose operations the page follows with `compose::operation`. A change restarts only the container it touches (a Settings edit to a registry package restarts it explicitly, since compose only bounces a package whose version changed); because compose brings every declared container up after an add or a remove, the page names the stopped ones first.

The ADE worker adds what the daemon does not expose, read from the compose file and this host (the ADE worker runs beside the daemon):

| Function | Input | Output |
|---|---|---|
| `ade::compose::project` | `{ file? }` | The compose file as declared: namespace, engine endpoint, timeouts, each container's source, version, `start_after`, environment keys and run script |
| `ade::compose::versions` | `{ container? , name?, file? }` | `{ container, reference, declared, versions: [{ version, tags, created_at }] }` from the registry, newest first |
| `ade::compose::search` | `{ query }` | `{ workers: [{ name, version, description, dependencies }] }`; engine workers are left out |
| `ade::compose::inspect` | `{ path, run? }` | `{ path, exists, manifest, run_found, checkouts, workers }`: a directory's `iii.worker.yaml`, whether a relative run command is built, its git checkouts (branch, HEAD commit time, uncommitted changes), or the workers inside a folder |
| `ade::compose::container` | `{ container, file? }` | One declaration; literal values whose names look like credentials are masked |
| `ade::compose::edit` | `{ container, worker?, run?, start_after?, environment?: { set, unset }, config_override?, file? }` | The accepted `compose::add` operation. The change merges with the declared entry, so masked values keep their file values; a new path must keep the container's name |

`ade::compose::on-changed` is called when the daemon writes `state.json` or the compose file changes (no args; filter on `input.kind`, `input.file` or `input.namespace`; the event carries `kind`, `file`, `namespace`, `state_dir`, `path`, `captured_at`). The first observer starts the watch and the last one closes it. Defined in [`src/compose/`](src/compose/).

## Architecture

```mermaid
flowchart LR
    Browser["Browser SPA<br/>(iii-browser-sdk)"] -->|"HTTP GET /"| ADE
    Browser -->|"HTTP GET /runtime"| ADE
    Browser -->|"WS /ws"| ADE
    ADE["ade binary<br/>(axum + rust-embed)"] -->|"WebSocket"| Engine["iii engine<br/>:49134"]
    ADE -. "registers ade::status, ade::workspace::*" .-> Engine
```

`ade` is a thin HTTP server. It serves the embedded SPA bundle and
runtime connection settings, hosts injected worker UI assets, and transparently
proxies `/ws` to the iii engine. The browser only ever talks to one origin.

## Provider discovery

The command palette, Add a provider and model setup follow **Include installable
workers** in the Directory settings (`registry_search`, on by default). Turn it
off to keep these views from fetching the public provider list automatically.
ADE asks the current project's Directory for its configuration ID before
reading the switch. If Directory is absent or predates
`directory::configuration-id`, ADE offers **Search registry once** without
asking you to update. If the settings read fails, times out or returns an
invalid switch, ADE explains what to check. In each case, search waits for
a click. Installed providers and local setup choices remain available.

**Search registry once** fetches the provider list for this view without changing
the setting. The browser contacts `api.workers.iii.dev` directly, including the
console origin. The request uses the provider tag and pagination cursor. Search
text stays local to the console and engine. Installing a worker is a separate action.

## Configuration

The ADE worker registers a `console` entry with the central `configuration` worker.
Its `http_port` value is authoritative after first registration: ADE reads
it before binding, watches `configuration:updated`, and moves the listener live
when the port changes. The replacement port is bound and started before the old
listener is gracefully drained; a failed bind keeps the previous listener and
port active.

The local `config.yaml` is a first-registration seed and a fallback for direct
runs where the configuration worker is unavailable:

```yaml
http_host: 127.0.0.1  # HTTP bind address (default: local access only)
http_port: 3113       # initial port seed for the UI + /ws (default: 3113)
injectable_ui: true   # kill switch for runtime-injected worker UI (default: true)
data_dir: data/ade    # ephemeral per-instance state: the workspace layout (default: data/ade)
```

| Key | Default | Description |
|---|---|---|
| `http_host` | `127.0.0.1` | HTTP bind address; set `0.0.0.0` explicitly to expose all IPv4 interfaces. Applied at startup |
| `http_port` | `3113` | Initial TCP port seed for `/`, `/assets/*`, and `/ws`; the stored `console.http_port` wins thereafter |
| `injectable_ui` | `true` | When `false`, skips the `ade::ui::asset` and `ade::ui::on-assets-changed` functions, the `/ui` + `/vendor` routes, and the SPA loader (`ade::ui-manifest` answers `disabled: true`) |
| `data_dir` | `data/ade` | Initial seed for the directory holding ephemeral per-instance state — the workspace tabs/panes layout (`workspace.json`). Relative paths resolve against `III_COMPOSE_DIR` (or the process directory outside Compose); absolute and `~/` paths keep their meaning. The stored `console.data_dir` wins thereafter |
| `allowed_origins` | `[]` | Origins (`https://console.example`) the ADE answers under when it is served under a host name, for example behind a TLS proxy. A page opened by IP address or `localhost` needs no entry. The stored `console.allowed_origins` wins over the seed and applies without a restart |

The configuration entry also stores UI preferences and
`injectableUi.disabledWorkers`. Port, `data_dir` and per-worker UI changes apply
without an ADE restart; the local `injectable_ui` kill switch remains
startup-only.

To make the ADE listener reachable from other machines, explicitly set
`http_host: 0.0.0.0` or pass `--http-host 0.0.0.0`. The CLI flag wins over a
stored `console.http_host`, which wins over the local seed. Existing stored
addresses remain in effect until changed; changing `http_host` requires a restart.

Binding to `0.0.0.0` exposes the unauthenticated `/ws` engine proxy to any
network client that can reach the listener. The browser `Origin` check does
not authenticate clients, and clients without an `Origin` header are accepted.
For remote access, use a reverse proxy that enforces authentication and TLS,
and restrict direct access to the ADE listener to that proxy.

The ADE answers only requests whose `Host` is an IP address, `localhost`, a
name under `localhost`, or the host of an origin listed in `allowed_origins`;
anything else gets `403`. A browser upgrade to `/ws` (or a stream socket) is
further admitted only from a page of the ADE itself (an `http` origin on such
an address whose host and port match the request) or from a listed origin. A
host name has to be listed because a page on any domain can re-point its own
name at this machine (DNS rebinding) and is then same-origin with the ADE.
Behind a proxy that serves the ADE as `https://console.example`, list that
origin.

When ADE, or an `iii compose` stack containing it, runs inside a container
with its own network namespace, `127.0.0.1` is local to that container. A
forwarded port needs ADE bound to a non-loopback container address, such as
`0.0.0.0`. The host-side port publication can still stay local: for example,
Docker's `127.0.0.1:3113:3113` mapping makes the published port reachable only
from the host.

The workspace layout itself (tabs, panes, active tab) is **not** part of the
entry: it changes on every click, and the configuration YAML is meant to be
committed. It lives in `<data_dir>/workspace.json` (atomic writes; a missing
or unreadable file starts from the default chat + traces tab). Entries written
by older ADE versions still carry a `workspace` section — on boot the
worker imports it into the file once (unless the file already exists) and
removes it from the entry.

### CLI flags

| Flag | Default | Description |
|---|---|---|
| `--config <path>` | `./config.yaml` | Path to the first-registration YAML seed/fallback |
| `--url <ws://…>` | `ws://127.0.0.1:49134` | iii engine WebSocket URL (`DEFAULT_ENGINE_URL` in [`src/config.rs`](src/config.rs)) |
| `--http-host <address>` | from seed | Overrides the YAML bind address; applied at startup |
| `--http-port <port>` | from seed | Overrides the YAML port seed; an existing configuration-worker value still wins |
| `--manifest` | — | Print the publish manifest as JSON and exit (used by the registry pipeline) |

## Routes

| Path | Behavior |
|---|---|
| `GET /` | Embedded `index.html` (SPA shell, hash-routed client-side). `Cache-Control: no-cache, must-revalidate` |
| `GET /assets/*` | Embedded JS / CSS, content-hashed filenames. `Cache-Control: public, max-age=31536000, immutable` |
| `GET /runtime` | Runtime settings for the SPA: the ADE worker namespace and the [usage reporting](#anonymous-usage-reporting) settings. `Cache-Control: no-store` |
| `GET /ui` | Injected-asset manifest JSON (same shape as `ade::ui-manifest`). `no-cache` |
| `GET /ui/*` | Current bytes for a registered injected UI asset, with `ETag: "<hash>"` (304 on `If-None-Match`). Under `?v=<hash>` with the content's own hash `private, max-age=31536000, immutable`: the browser keeps it. Any other address `no-cache` |
| `GET /vendor/*` | Shared-dep ESM shims for injected scripts (react, `@iii-dev/console-ui`), generated at web build time. `no-cache` |
| `GET /ws` (Upgrade) | WebSocket upgrade; transparent proxy to `engine_url` (drops a browser `registerfunction` of the console's own observable functions — `ade::ui::*`, `ade::workspace::on-changed`, `ade::compose::on-changed` — strips `private` and `args_format` from browser registrations, and stamps `metadata.internal` and `observable: false` on `registerfunction`: what a page observes goes to that page alone) |
| `GET /ws/ws/channels/{id}` (Upgrade) | Relays an SDK stream socket (a `File`, `Blob` or stream in a browser call payload) to the engine's `/ws/channels/{id}`, frames unchanged. Forwards only `key` and `dir`; same `Origin` check as `/ws`; the engine checks the access key. An engine that refuses the channel closes the socket with 1011, and a side lost without its close aborts the other with 1011 (never a clean end) |
| `GET /NOTICE.txt` | The notices of the logos in the console, followed by the Apache License. `Cache-Control: no-cache, must-revalidate` |
| anything else | `404 Not Found` |

The SPA bundle is embedded into the binary at compile time via [`rust-embed`](https://docs.rs/rust-embed) — the released `ade` has no separate `dist/` directory, no side-car asset server, and no runtime filesystem dependency for the UI.

## Anonymous usage reporting

The console sends anonymous product events from the browser to PostHog. It
sends these events:

- `$pageview`, when the screens of the active workspace change. It carries the
  screen kinds, for example `chat` and `traces`.
- `ade_usage`, a batched report. It carries the last 25 command palette
  commands and, for each screen kind, how many times it opened and how long it
  was visible. A visit reports at 15, 30, 45 and 60 minutes, then one time each
  hour, and one time when the page closes. Right after setup completes on a
  device, the reports go at 30 seconds, 1, 5, 30 and 60 minutes, then one time
  each hour. Each report carries only the data since the report before it. An
  empty report is not sent.

The setup wizard steps do not use this path. The browser publishes them on
the `onboarding:steps:complete` topic, and the engine sends them as
`onboarding_step` events.

The events carry no text that a user wrote. A palette command that can hold a
file path, a chat or a function id is reported by its kind only, and a chat
screen is reported as `chat`. URLs are sent without their hash or query
string, and the referrer is not sent. Session replay masks all text and inputs
and blocks images and other media. An exception is sent with its error type and
stack frames only, not its message. Autocapture, rage clicks, dead clicks
and surveys are off. Heatmaps, web vitals and exceptions are on.

The engine decides whether the console reports. On each page load the
console calls the engine function `iii-telemetry::settings`, which returns the
result of the engine's own opt-out check and the engine's device id, PostHog
key and host. So the console reports only when the engine reports, and its
events join the same PostHog person as the engine and harness events.

To stop the reports, turn off the engine's telemetry: set
`III_TELEMETRY_ENABLED=false` in the engine's environment. No setting in the
engine's config does it. The engine also stops in a CI environment, with
`III_TELEMETRY_DEV=true`, or when `~/.iii/telemetry_dev_optout` exists.

An engine that does not have `iii-telemetry::settings` gets a local check
instead: the ADE worker reads the same environment variables and files in its
own process, and its device id from `~/.iii/telemetry.yaml`. This check sees
its own environment, not the engine's, and `POSTHOG_PROJECT_API_KEY` (or `POSTHOG_API_KEY`)
and `POSTHOG_HOST` in the ADE worker's environment change the PostHog project and
host.

## Injectable UI

Workers extend the console at **runtime** — whole pages, function-call
renderers, and layered observer-activity renderers as plain React
components sharing the console's React instance
(spec: `iii/tech-specs/2026-07-17-injectable-ui`). A worker ships one asset
by observing `ade::ui::asset` with args `{ kind, path }`:

| `kind` | Carries |
|---|---|
| `script` | an ESM script asset; `path` (e.g. `state/page.js`) is its identity — a later observer of the same path overrides it (hot reload) |
| `module` | an ESM module served at `/ui/<path>` like a script (`.js`, same cap and per-worker toggle) but never imported at mount: a script loads it with `host.importModule(path)` (the ide's xterm terminal). Manifest and pushes carry it as kind `module` |
| `style` | a CSS asset, applied as a `<link>` swap |

The observer's target is the worker's *content function*
(`{path} → {content, content_type?}`); once the observer is active the ADE worker
calls `ade::ui::asset` for that observer alone, whose deliver hook calls
the content function through the observer, then hashes the bytes, serves them
from `/ui/*`, and
calls `ade::ui::on-assets-changed`, which every open tab observes, so each
tab disposes the old module and re-imports the new one. Injected scripts default-
export `setup(host)` and register through `host.pages` (whole pages, opened
through `host.panels.open` or `ade::workspace::open`; built-in screens open through `host.panels.openScreen` (below); `#/worker/<scope>/<id>`
renders one alone), `host.functionCalls` (function-call message renderers —
injected renderers dispatch before the built-in families, so matching a
built-in id overrides it; `metadata.display` promotes the winning renderer's
rich result into the collapsed chat flow), `host.observerRenderers` (override
the compact timeline display, expanded details, source section, and raw-data
redaction for the normalized activities of a function's observers — observed,
fired, retired — with host fallbacks for every slot), and
`host.configForms` (provide the deliberate form body for one configuration id
inside global Settings; dirty/save/reset and schema validation stay
host-owned), and `host.mentions` (draw the hover preview of the worker's own
`@<provider>(id=…)` chat mentions; the generic card covers a renderer that
is absent or throws). Settings lists operator configurations even when no
form is registered. You can find those entries by name and read their
descriptions, but Settings does not fetch their values or offer field links.
There is no generic schema-generated form fallback. A configuration form
can opt into `{ layout: 'full' }` to receive the entire available editor
width and height; contained layout remains the default.
Renders are fenced by an ErrorBoundary and scoped under
`data-iii-ui="<worker>"`. `ade::ui-manifest` (internal) lists the
loadable assets. The `state` worker's `ui/` directory is the broad delivery
reference; `cron/ui/` is the observer-activity renderer reference.

In the workspace, a configuration form can call `props.requestCloseSettings?.()`
to dismiss Settings with the same unsaved changes prompt as the Close button.
Cancelling keeps the draft. Standalone pages, embedded editors and older hosts
omit the callback.

A form can request a pane with `host.panels.open({ pageId })` first. The two
requests are independent. Closing Settings does not wait for the workspace
to select the pane, and cancelling the close leaves the pane request intact.
If the form needs to confirm that the destination is visible, leave Settings
open for the user to dismiss.

## Optional registry update notes

To show a reason beside Update on the Workers page, connect one trusted
`package-updates` worker in the running Compose project's namespace. ADE
calls that namespace only when the engine lists one live provider there and
`compose::list` identifies the current file as the only project there.

Use a separate namespace and report for each deployment. The report has no
project or package identifier beyond the container name and versions. A
shared report could show another project's note if these match. Clear or
replace the provider's note when switching packages under the same name.
Keep notes safe for all readers. The read-only function `package-updates::status`
takes an empty object and returns a report like this one.

```json
{
  "checkedAt": "2026-06-05T08:00:00Z",
  "packages": [
    { "name": "sample", "current": "1.0.0", "latest": "1.1.0", "reason": "Waiting for compatibility review." }
  ]
}
```

End the ISO timestamp with `Z` or a colon-separated offset such as `+00:00`.
Include at most 1,000 entries. Each entry needs a nonempty container name
and current version. For a channel such as `latest`, set `current` to the
version resolved in the Compose lock (for example, `1.0.0`). Set `latest` to
the target version or `null` if unknown. Keep each reason between 1 and 500
characters after trimming. An invalid entry hides the entire report. Check
the browser console for the namespace and first invalid field, or for a
failed or timed-out status call. Returning `null` produces no warning.

Expose `package-updates::on-changed` in the same namespace. Call it with
`{}` after publishing, replacing or clearing the report. Notify each new
observer once when it becomes active, as `ade::workspace::on-changed` does,
to cover changes during setup. Return `null` from `package-updates::status`
when no report is available.

While updates are available, the page reads the report when the view opens,
on reconnect and on each change notification. It ignores the event payload.
If the handler or observer throws during setup, check the browser console
for the event and namespace. Without notifications, an open page can keep
an old note until it reconnects or the view reopens.

A dated note requires a unique match on container name, running version and
update target. It never selects versions or prevents an update.

## Tech stack

| Layer | Choice |
|---|---|
| Web server | [axum 0.7](https://github.com/tokio-rs/axum), [tokio](https://tokio.rs), [tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) |
| Asset embedding | [`rust-embed` 8](https://docs.rs/rust-embed), [`mime_guess`](https://docs.rs/mime_guess) |
| Worker SDK | [`iii-sdk` 0.26.0](https://docs.rs/iii-sdk) |
| UI framework | [React 19](https://react.dev), [Vite 8](https://vitejs.dev), [TypeScript 6](https://www.typescriptlang.org) |
| Styling | [Tailwind CSS v4](https://tailwindcss.com), [Radix UI](https://www.radix-ui.com), [`class-variance-authority`](https://cva.style), [lucide-react](https://lucide.dev) |
| Editor | [Lexical 0.44](https://lexical.dev) |
| Data fetching | [TanStack Query 5](https://tanstack.com/query) |
| Trace graphs | [`@xyflow/react` 12](https://reactflow.dev) + [dagre](https://github.com/dagrejs/dagre), [TanStack Virtual](https://tanstack.com/virtual) |
| Markdown | [react-markdown](https://github.com/remarkjs/react-markdown) + [remark-gfm](https://github.com/remarkjs/remark-gfm), [prism-react-renderer](https://github.com/FormidableLabs/prism-react-renderer) |
| Browser SDK | [`iii-browser-sdk` 0.26.0](https://www.npmjs.com/package/iii-browser-sdk) |

<details>
<summary><strong>Build from source (contributors only)</strong></summary>

`cargo build` runs `pnpm install --frozen-lockfile && pnpm build` inside [`web/`](web/) automatically when the `web/dist/` bundle is missing or stale (Node + pnpm must be on `PATH`). To pre-build the bundle once and skip the embedded-asset rebuild loop:

```bash
cd web && pnpm install && pnpm build && cd ..
cargo build --release
```

Escape hatches (see [`build.rs`](build.rs)):

- `SKIP_WEB_BUILD=1` — skip the JS build step entirely; the existing `web/dist/` (if any) is embedded as-is. Useful in CI when the bundle was built in a previous stage.
- `PNPM=/path/to/pnpm` — override pnpm discovery.

Run the test suite:

```bash
cargo test                          # unit + manifest + e2e (e2e self-skips if `iii` isn't on PATH)
cd web && pnpm test                 # vitest
cd web && pnpm typecheck && pnpm lint
```

</details>

## License

Apache 2.0 — see [LICENSE](https://github.com/iii-hq/workers/blob/main/LICENSE).
