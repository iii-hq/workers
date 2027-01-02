# iii workers

Workers for the [iii engine](https://github.com/iii-hq/iii). Each top-level
directory is a self-contained worker module: a process that connects to the
engine over WebSocket, registers functions, observes the functions it reacts
to, and does something useful. A worker's events are functions too: private
functions it calls when the event happens, which other workers observe with
`iii.observe`.

Workers are installed via `iii call compose::add worker=<name>`, which
resolves the matching asset for the host from the workers registry API.

## Develop the Harness locally

The [`template/`](template/README.md) project runs the local Harness source with
Harness Medium agent profiles, skills and configuration seeds already in place:

```bash
cd template
iii compose --up
```

It uses the sibling worker directories in this checkout, including `../harness`,
not a published Harness package. See the [template guide](template/README.md) for
authentication, the console URL and restarting a worker after a source change.
With the stack stopped, refresh upstream profiles and skills using
`./template/sync.sh --stack-stopped` (or preview with `--dry-run`). It preserves
local configuration and Compose files and records the exact imported commit.
The original [source-only stack](harness/DEVELOPMENT.md) remains available.

## Skills

Each worker ships an agent skill under `<worker>/skills/`. Install them with the
`skills` CLI (works with Claude Code, Cursor, and 30+ other agents).

```bash
# List every worker skill in this repo
npx skills add iii-hq/workers --list

# Install one worker's skill
npx skills add iii-hq/workers --skill database

# Install several
npx skills add iii-hq/workers --skill database,coder,ide

# Install all worker skills at once
npx skills add iii-hq/workers --all
```

For the iii engine's top-level skills (mental model, SDKs, config, patterns),
see [`iii-hq/iii`](https://github.com/iii-hq/iii):

```bash
npx skills add iii-hq/iii --all
```

## Kits

[`kits/`](kits/) holds kits: agent profiles, skills and the workers they need,
installed together through `iii-directory` (see [Kits](iii-directory/README.md#kits)).
Current kits: [`base`](kits/base/), the Default agent profile and the `iii-backend`
skill every engine with `iii-directory` starts from, [`deepwork`](kits/deepwork/),
dynamic multi-agent workflows on the kanban board, the [`workflow` kit](kits/workflow/),
the same ticket strategy with every wave run by the `workflow` worker, and
[`app-skills`](kits/app-skills/),
Claude Code skills for building lean backends on iii and for bringing an agent's work
to the iii app.

## Modules

| Worker | Kind | Summary |
|---|---|---|
| [`whatsapp`](whatsapp/) | Go | Linked-phone sessions through whatsmeow and official Meta Cloud API messaging, attachments, groups, and filtered events; includes ADE setup and integration tests. |
| [`acp`](acp/) | Rust | Agent Client Protocol surface — stdio JSON-RPC, exposes iii agents as ACP sessions. |
| [`acp-client`](acp-client/) | Rust | Agent Client Protocol client — launches ACP agent CLIs (OpenCode, Antigravity, …) on the host and makes each one a Chat harness, `acp-<agent>`, with its models and sign-in state read from the agent. |
| [`approval-gate`](approval-gate/) | Rust | Human-in-the-loop approval gate — evaluates each function call (continue / deny / hold), holds pending calls for a human, and emits the `approval::on-pending-*` events. Observes the harness `harness::hook::on-pre-call` hook point. See [`approval-gate/architecture/`](approval-gate/architecture/). |
| [`harness`](harness/) | Rust | Thin, durable turn loop that turns a model plus a few iii workers into an agent — persists each message, assembles context, streams a completion, runs the function calls the model requests, and repeats as resumable steps, spawning sub-agents as child sessions. Wires `session-manager` (transcript), `context-manager` (token budgeting) and `llm-router` (generation); approval is delegated to the optional `approval-gate` sibling through the `harness::hook::on-pre-call` hook point. See [`harness/README.md`](harness/README.md). |
| [`ade`](ade/) | Rust | Web console for iii (renamed from `console`) — one binary that serves the React UI and proxies the engine WebSocket on a single port: chat over the harness stack, an OpenTelemetry trace explorer, mentions, worktrees, the Workers screen with the compose project (`ade::compose::*`), and the runtime host other workers inject their pages, renderers and configuration forms into. |
| [`onboarding`](onboarding/) | Node | Guided console tour (the **learn-iii** page) — `learn-iii::tours::*` step content, per-operator progress kept in `state` so a reload resumes mid-tour, and an injected page that spotlights the console element each step talks about. |
| [`eval`](eval/) | Rust | Durable same-model A/B evaluation for prompts and system prompts — runs paired harness sessions, delegates correctness to iii evaluator functions, and reports pass rates with token, cost, latency, function-call, trace, and span metrics. |
| [`workflow`](workflow/) | Rust | Deterministic, crash-resumable multi-agent DAG orchestrator over harness turns — `workflow::start` / `tick` / `stop` / `status`, run state persisted in `state`, nodes fanned out as child harness sessions with deterministic ids, and `workflow::on-run-completed` to observe terminal runs. |
| [`security-scan`](security-scan/) | Rust | **Deprecated**, no longer maintained — Report-only security reviews of operator-configured repositories at immutable Git commits, using a read-only Harness policy and durable deduplication. |
| [`sentinel`](sentinel/) | Rust | Error monitor for the engine: groups failures from trace and log telemetry by deterministic fingerprint, freezes the evidence before the in-memory span ring discards it, and opens assisted harness investigations beside the console page. |
| [`codex`](codex/) | Rust | OpenAI Codex as an iii worker — `codex::*` spawn the codex CLI for headless turns, mirror raw thread events onto `codex::events`, and stream AgentEvent frames onto `agent::events`. |
| [`grok`](grok/) | Rust | xAI Grok CLI as an iii worker — `grok::*` spawn the grok CLI for headless turns (`grok --print --output-format streaming-json`), mirror raw events onto `grok::events`, and stream AgentEvent frames onto `agent::events`. |
| [`devin`](devin/) | Rust | Devin as an iii worker: `devin::run` drives the local devin CLI and streams AgentEvent frames onto `agent::events`, `devin::session::*` wrap the Devin cloud session lifecycle, and `devin::api` reaches any v3 endpoint. |
| [`claude-code`](claude-code/) | Node | Claude Code as an iii worker — `claude::*` runs headless turns, and `claude::terminal::*` runs the same CLI as a TERMINAL on the console (installed on the terminal host, in a workspace equipped with the iii skills). Both mirror raw messages onto `claude::events` and stream AgentEvent frames onto `agent::events`. |
| [`cursor`](cursor/) | Node | Cursor through normal Cursor CLI login as a text-only LLM Router provider plus a coding-agent worker for local ACP turns, with the optional `sdk.v1` Bridge for cloud/API-key agent sessions. |
| [`pi`](pi/) | Node | pi coding agent as an iii worker — `pi::run` drives headless turns, and `pi::terminal::*` runs the same agent as a TERMINAL on the console (installed on the terminal host, in a workspace equipped with the iii skills and the iii activity extension). Both mirror raw events onto `pi::events` and stream AgentEvent frames onto `agent::events`. |
| [`hermes`](hermes/) | Python | Hermes agent as an iii worker — `hermes::run` runs headless turns with the iii runtime context, `hermes::send` delivers to 27+ messaging platforms, and inbound platform/webhook events republish via `hermes::inbound`. |
| [`opencode`](opencode/) | Node | OpenCode as an iii worker — `opencode::*` run headless OpenCode turns via `opencode run --format json`, mirror raw JSON events onto `opencode::events`, and stream AgentEvent frames (with usage + cost) onto `agent::events`. |
| [`session-manager`](session-manager/) | Rust | Durable, reactive, branching conversation store — fourteen `session::*` functions plus six `session::on-*` event functions; the transcript backend for `harness` and `ade`. See [`session-manager/architecture/`](session-manager/architecture/). |
| [`telegram-bot`](telegram-bot/) | Rust | **Deprecated**, no longer maintained — Telegram webhook bridge to the harness stack — live message edits, inline approval keyboards, and configurable verbosity. |
| [`slack`](slack/) | Rust | Slack Web API as `slack::*` functions plus a harness bridge — turns started by an @mention, native `chat.*Stream` replies, Block Kit approvals. See [`slack/architecture/`](slack/architecture/). |
| [`context-manager`](context-manager/) | Rust | Model-ready context assembly — four `context::*` functions for token counting, function-result pruning, and history compaction over caller-supplied messages. Storage-agnostic; summarisation via `llm-router` when installed. |
| [`database`](database/) | Rust | PostgreSQL, MySQL, and SQLite client — query, execute, transactions, prepared statements, and change feeds. |
| [`vscode`](vscode/) | Node | **Deprecated**, no longer maintained — VS Code as an iii worker — `vscode::*` runs the VS Code Server through the `code` CLI per workspace, and a Console page embeds the Workbench for the working directory. |
| [`canvas`](canvas/) | Rust | Screens an agent draws, side by side at their real size — pages of HTML kept in a folder per canvas; a person plays them in the iii app, points and writes notes, and the agent hears each batch once (`canvas::on-notes`), draws and answers. `canvas::look` returns pictures with what looks wrong in them. |
| [`chat-server`](chat-server/) | Rust | Keeps a team's chat on one engine — channels, direct messages, threads and files; private ones arrive encrypted and stay so. Members come in through `identity`. |
| [`chat-client`](chat-client/) | Rust | The team chat on a person's machine — a page of the ADE, a native app in the iii app and `chat-client::*` functions for agents; holds the keys, and sends later what was written offline. |
| [`kanban`](kanban/) | Rust | File-backed kanban board — `kanban::*` tickets, threaded comments and agent assignment, the `kanban::on-change` / `kanban::on-comment` functions agents observe to be notified, an injectable console board and ticket screen, and bundled Product Manager / Tech Lead / Backend / Frontend agent profiles with their skills. |
| [`stories`](stories/) | Rust | **Deprecated**, no longer maintained — Component stories for any React project — builds CSF story files with the project's own Vite (monorepo-aware), indexes components and their states per git line, compares the working tree with a branch, a commit or a chat turn, renders deterministic screenshots and DOM/React trees through `browser`, and injects an explorer and compare page into the console. |
| [`iii-directory`](iii-directory/) | Rust | Engine introspection, workers-registry proxy, filesystem-backed skills, system prompts, and agent profiles, plus one-shot lexical function search — `directory::search_functions` returns compact candidates for the relevant functions (BM25 + coverage pruning, installed + installable-from-registry) and directs callers to batch selected ids through `engine::functions::info`; its search hint is injected at most once per turn. |
| [`judge`](judge/) | Rust | Provider-neutral Noul, Choice and Score evaluations through `judge::evaluate` and caller-scoped cancellation (plus the internal `judge::models::list` for tools that size requests), forwarded to the selected `judge-<provider>` worker. |
| [`judge-laya`](judge-laya/) | Rust | laya provider for `judge`: the ModernBERT typed-decision model downloaded from the Hugging Face Hub and run in-process (encoder and decision head in one llama.cpp graph), no API key or external service, behind `judge-laya::*`. |
| [`judge-decider`](judge-decider/) | Rust | decider provider for `judge`: decider-4b v2 (a Qwen3.5-4B-Base fine-tune for typed decisions, GGUF) downloaded from the Hugging Face Hub and run in-process through llama.cpp, no API key or external service, behind `judge-decider::*`. |
| [`judge-clef`](judge-clef/) | Rust | clef provider for `judge`: Cloudflare's Clef-Flash decision model downloaded from the Hugging Face Hub and run in-process (backbone and joint schema head in one llama.cpp graph), no API key or external service, behind `judge-clef::*`. |
| [`judge-semif`](judge-semif/) | Rust | SemIf provider for `judge`: a frozen open LLM (Qwen3.5-4B GGUF) downloaded from the Hugging Face Hub and run in-process through llama.cpp, answering from the next-token logits of the option letters (Metal, Vulkan or CPU picked automatically), no API key or external service, behind `judge-semif::*`. |
| [`judge-openai`](judge-openai/) | Rust | OpenAI provider for `judge`: Noul, Choice and Score questions answered by OpenAI's Decisions API (`gpt-6-luna`, beta), with worker-owned credentials, configurable limits, per-call retries and a Console configuration form behind `judge-openai::*`. |
| [`judge-typesafe`](judge-typesafe/) | Rust | TypeSafe JEV provider for `judge`: worker-owned credentials, configurable limits, per-call retries and a Console configuration form behind `judge-typesafe::*`. |
| [`lsp`](lsp/) | Rust | **Deprecated**, no longer maintained — Language Server for iii function ids, observers, and worker discovery. Autocomplete / hover across JS/TS, Python, Rust. |
| [`lsp-vscode`](lsp-vscode/) | Node | **Deprecated**, no longer maintained — VS Code extension package `iii-lsp`, embedding the `lsp` server. |
| [`image-resize`](image-resize/) | Rust | Image resize via channel I/O — JPEG/PNG/WebP with EXIF auto-orient, scale-to-fit / crop-to-fit. |
| [`fp`](fp/) | Rust | Lodash-style value transforms (`fp::get`/`pick`/`take`/…) and `fp::pipe` — worker-side pipelines that move big values function→function without routing them through the model. Injects its usage guidance via the harness `pre-generate` hook. |
| [`llm-router`](llm-router/) | Rust | One front door + provider protocol in front of every LLM provider — `router::chat`/`router::complete`/`router::embed`, provider registry + credentials, model catalog, and routing. Its small model writes short texts for every worker: `router::title` names any text and `router::draft` drafts any kind of text, such as a commit message, in your style, and `router::goal-check` says whether an agent's turn shows that a goal is met. See [`llm-router/README.md`](llm-router/README.md). |
| [`mcp-client`](mcp-client/) | Rust | MCP client: connects to Streamable HTTP and stdio MCP servers and registers their tools, resources and prompts as iii functions (`mcp::<server>::<tool>`). Authenticates with an API key, client credentials or a browser sign-in, with credentials read from the `secrets` worker; an MCP client page in the console adds, imports, tests and fixes servers. Operator functions live behind `mcp-client::*`. |
| [`mcp-server`](mcp-server/) | Rust | MCP 2025-06-18 Streamable HTTP server: `iii_call` / `iii_observe` gateway tools for MCP clients, behind rbac-proxy. |
| [`memory`](memory/) | Rust | Durable cross-session agent memory — named banks of always-injected markdown rules and auto-extracted memories, hybrid BM25 + entity + semantic recall, pinning, supersede-never-delete history, and two live event functions (`memory::on-item-changed`, `memory::on-bank-changed`). Plain files on disk; observes the harness `harness::hook::on-pre-generate` hook point for injection and `harness::on-turn-completed` for background capture. |
| [`memory-consolidate`](memory-consolidate/) | Rust | Scheduled hygiene for the memory worker: deterministic dedup of near-duplicate memories and an opt-in verify tier that checks notes against their source transcript; every write goes through memory's supersede and correct seams, pinned untouchable. Removable without touching stored memory. |
| [`identity`](identity/) | Rust | Who is on a team, for the workers that serve one to other machines — members, invites and tokens with no account anywhere, or accounts that an `identity-<provider>` worker vouches for, and the auth function of the `rbac-proxy` in front of the engine. |
| [`rbac-proxy`](rbac-proxy/) | Rust | RBAC boundary proxy for the iii worker protocol — opens its own port and reverse-proxies functions + channels to a trusted engine listener, authenticating each connection, gating every invocation and observer, namespacing registrations, running middleware + registration hooks, and filtering the `engine::*` discovery results to the caller's boundaries. The [`ade`](ade/) reverse-proxy with the engine's RBAC vendored in front, out of process. |
| [`provider-anthropic`](provider-anthropic/) | Rust | Anthropic Messages API provider behind `llm-router` — `provider::anthropic::stream` with prompt caching, thinking, and live model discovery. |
| [`provider-claude-code`](provider-claude-code/) | Rust | Claude Code (Pro/Max subscription) Messages API provider behind `llm-router` — `provider::claude-code::stream` using the OAuth token of each turn's account from the `tmux` worker when it holds the accounts, else from the auth-credentials vault or `~/.claude/.credentials.json`, namespaced `claude-code/*` catalog. Local/personal dev only (ToS caveat). |
| [`provider-command-code`](provider-command-code/) | Rust | Command Code multi-vendor provider behind `llm-router`; Claude ids use Anthropic Messages, other ids use OpenAI Chat Completions, and the live catalog is namespaced `command-code/*`. |
| [`provider-deepseek`](provider-deepseek/) | Rust | DeepSeek Chat Completions provider behind `llm-router` — `provider::deepseek::stream` with thinking-mode toggle + effort, reasoning replay for tool-calling turns, and live model discovery against `api.deepseek.com`. |
| [`provider-elevenlabs`](provider-elevenlabs/) | Rust | ElevenLabs speech provider behind `llm-router` — `provider::elevenlabs::transcribe` (Scribe speech to text) and `provider::elevenlabs::speak` (Eleven voices text to speech) behind `router::transcribe` / `router::speak`, the account's voices behind `router::voices::list`; the `voice` worker uses them through its `router` backends. |
| [`provider-gemini`](provider-gemini/) | Rust | Google Gemini provider behind `llm-router` on the Interactions API — `provider::gemini::stream` with `thinking_level` effort, thought-signature replay, structured output, and live model discovery against `generativelanguage.googleapis.com` (API key via `GEMINI_API_KEY`). |
| [`provider-github-copilot`](provider-github-copilot/) | Rust | GitHub Copilot subscription provider behind `llm-router` — sign in with GitHub once (device-flow login surface, editor-credential import) and the models the plan grants land in the picker; `provider::github-copilot::stream` with worker-owned bearer exchange/refresh and a fully live `copilot/`-prefixed catalog. |
| [`provider-kimi`](provider-kimi/) | Rust | Moonshot (Kimi) Chat Completions provider behind `llm-router` — `provider::kimi::stream` with Kimi's `reasoning_content` thinking stream, plus `provider::kimi::refresh_models` for the model catalog. |
| [`provider-llamacpp`](provider-llamacpp/) | Rust | llama.cpp server (`llama-server`) Chat Completions provider behind `llm-router` — `provider::llamacpp::stream` with optional (no-`--api-key`) auth, real json_schema-constrained output, and live model discovery via `/v1/models` + `/props`. |
| [`provider-openai`](provider-openai/) | Rust | OpenAI Chat Completions provider behind `llm-router` — `provider::openai::stream` with reasoning support and live chat-model discovery, plus `provider::openai::embed` for batch embeddings (OpenAI-compatible endpoints included). |
| [`provider-openai-codex`](provider-openai-codex/) | Rust | OpenAI Codex (ChatGPT subscription) provider behind `llm-router` — `provider::openai-codex::stream` speaks the Responses API at the Codex backend, billed to the ChatGPT plan instead of a pay-per-token API key, with device-code sign-in (`provider::openai-codex::login::*`) and automatic session renewal backed by the encrypted `secrets` vault. |
| [`provider-opencode-go`](provider-opencode-go/) | Rust | OpenCode Go Chat Completions provider behind `llm-router` — `provider::opencode_go::stream`, live models.dev-enriched catalog via `refresh_models` |
| [`provider-openrouter`](provider-openrouter/) | Rust | OpenRouter Chat Completions provider behind `llm-router` — one API key in front of every major vendor; `provider::openrouter::stream` with unified reasoning-effort support, billed-cost usage accounting, and a fully live catalog (context/pricing/capabilities from `GET /api/v1/models`, ids prefixed `openrouter/`). |
| [`provider-sarvam`](provider-sarvam/) | Rust | Sarvam AI provider behind `llm-router` — `provider::sarvam::stream` for the Sarvam chat models (`sarvam-105b`, `sarvam-30b`, `sarvam-m`), plus `provider::sarvam::transcribe` (Saaras: 22 Indian languages and English) and `provider::sarvam::speak` (Bulbul) behind `router::transcribe` / `router::speak`. |
| [`provider-xai`](provider-xai/) | Rust | xAI (Grok) Chat Completions provider behind `llm-router` — `provider::xai::stream` with grok reasoning support and live model discovery against `api.x.ai`. |
| [`provider-zai`](provider-zai/) | Rust | Z.AI (GLM) Chat Completions provider behind `llm-router` — `provider::zai::stream` with GLM thinking/effort support and a curated catalog against `api.z.ai` (no upstream model listing). |
| [`ide`](ide/) | Rust | Unix shell + filesystem worker — `shell::exec` with denylist/timeout/output caps and background jobs; `fs::ls`/`stat`/`mkdir`/`rm`/`chmod`/`mv`/`grep`/`sed`/`read`/`write` with host jail, denylist, and size caps. |
| [`storage`](storage/) | Rust | S3-compatible object storage across AWS S3, GCS, Cloudflare R2, and a managed local rustfs backend. Streamed uploads, presigned URLs, and object change events (`storage::on-object-created`, `storage::on-object-deleted`). |
| [`state`](state/) | Rust | Distributed key-value state addressed by scope and key — `state::set`/`get`/`update`/`delete`/`compare-and-set`/`list`/… over a pluggable `kv` or `redis` adapter, and `state::on-changed`, which observers watch for every committed change. |
| [`queue`](queue/) | Rust | Durable function queues — hosts `queue::on-message`, which topic subscribers observe, plus the queue and dead-letter service functions (`queue::overview`, `queue::stats`, `queue::dead`, `queue::redrive`, …) that replace the legacy built-in queue worker. |
| [`pubsub`](pubsub/) | Rust | **Deprecated**, scheduled for removal — topic-based publish/subscribe: registers the `publish` function, which subscribers observe with a filter on `input.topic`. New code observes a worker-owned event function instead, or uses `queue` when delivery must not be lost. |
| [`cron`](cron/) | Rust | Cron schedules — keeps the ones saved with `cron::schedules::create`, each in its own timezone and with a record of its runs, and hosts `cron::on-tick`; a function that observes it with `{ expression }` as args runs on every fire of that expression, at the next matching UTC time. |
| [`http`](http/) | Rust | Exposes functions as HTTP endpoints — hosts `http::on-request`; each observer declares a route as args and its target answers the matched requests, with path params, per-route and global middleware, CORS, and chunked streaming responses. |
| [`web`](web/) | Rust | Outbound HTTP(S) client on the bus — `web::fetch` returns a parsed `{ ok, status, headers, body }` envelope with size/timeout caps and server-side SSRF protection; the network counterpart to `shell::exec` in `ide`. |
| [`email`](email/) | Rust | SMTP send and real-time IMAP read with `IDLE` push (`email::send`, `email::list`, `email::get`, `email::search`, …); each inbound message is a call of `email::on-new-mail`, and a server without `IDLE` fails fast instead of falling back to polling. |
| [`bridge`](bridge/) | Rust | Bridges two iii engines over a long-lived `iii-sdk` WebSocket connection — `expose` entries make local functions callable from the remote engine, and `forward` / `invoke` entries make remote functions callable from this one. |
| [`secrets`](secrets/) | Rust | Local protected secret store — provider keys and other credentials encrypted under a master key kept outside the project (`secret://NAME`) or kept in the project's `.env` (`env://NAME`), referenced from versioned configuration and resolved only by the workers each secret allowlists; `secrets::on-changed` reports rotations and `.env` edits. |
| [`tailscale`](tailscale/) | Rust | Tailscale as an iii worker — the `tailscale` CLI as 38 typed `tailscale::*` functions (connectivity, peers, exit nodes, preferences, Serve and Funnel publishing, Taildrop, certificates, Taildrive, accounts, tailnet lock, updates) with a Console page: links as QR codes, devices, network diagnostics, settings. |
| [`tmux`](tmux/) | Rust | tmux sessions and windows as `tmux::*` functions — list, create, rename, select and kill; per pane, the agent CLI running there (Claude Code, Codex, …) as working / waiting / idle, the `iii compose` stack with its engine and worker ports, and every listening port traced to its pane; plus a Console page whose terminal is a live tmux client. |
| [`ui-runtime`](ui-runtime/) | Rust | Workers' native-UI scripts run on the engine, for the iii app on iPhone and iPad, which runs no JavaScript — one sandboxed QuickJS VM per open screen (`ui-runtime::open`, `post`, `renew`, `close`), the same C and the same limits as the app's own VM, its batches streamed back through `ui-runtime::on-vm-event`. |
| [`system`](system/) | Rust | The machine the engine runs on — CPU, memory and swap, load, temperatures, GPUs, disk I/O and space, and network, now (`system::snapshot`) and over 24 hours (`system::history`), read from `/proc` and `/sys` on Linux and IOKit on macOS; samples every second only while `system::on-sample` is observed, and draws the System page of the iii app. |
| [`cockpit`](cockpit/) | Rust | What people and agents arrange in the iii app, kept on the engine. The Dashboard, its views and the widgets in each, the same on every device: agents read it with `cockpit::dashboard::look`, change it with `cockpit::dashboard::apply` and point at it with `cockpit::dashboard::show`, every change reaches every device as `cockpit::dashboard::on-changed`, and any of the last 200 can be undone. Its side bar, one list for every device, which `cockpit::sidebar::apply` changes and `cockpit::sidebar::undo` takes back. And, once somebody turns them on, the widgets an agent writes in a conversation: one TSX file, checked and compiled here (`cockpit::widgets::write`), that reads and observes the functions it names and changes something only when the person touches it, by the rules of its conversation. |
| [`home`](home/) | Rust | Brings [`cockpit`](cockpit/), which serves `home::*`, to the projects that name `home`. |
| [`palette`](palette/) | Rust | What a command palette (⌘K) lists, the same for every app — `palette::search` ranks the app's own rows with the engine's chats, workers and functions: the last picks with nothing typed, the best match first, the kinds in a fixed order, words that mean the same; `palette::picked` remembers what was chosen. |
| [`browser`](browser/) | Rust | Interactive Chromium sessions over CDP with console/network capture, a11y-tree snapshots with actionable refs, viewable screenshots, and DevTools element picking for the console UI. |
| [`a2ui`](a2ui/) | Rust | **Deprecated**, no longer maintained — A2UI v0.9.1 generative interfaces for Harness sessions — `a2ui::generate` turns compact intent into validated declarative surfaces, persists them per conversation, renders them inline in chat and on an injectable Console page, and routes user actions back into the originating session. |
| [`computer`](computer/) | Rust | Full-desktop computer use — start a session on this machine, a sandboxed desktop, or a remote one, screenshot it, click and type by coordinate, and stream the live screen into the console. |
| [`ios-simulator`](ios-simulator/) | Rust | iOS Simulators on a Mac — create, boot and watch simulators live in the console as an iPhone you drive with multi-touch (tap, swipe, pinch), hardware buttons and the keyboard; screenshots and recordings; one Mac serves many tenants, each with its own isolated device set and media. |
| [`worktree`](worktree/) | Rust | **Deprecated**, no longer maintained — Git worktree lifecycle for parallel agents — `worktree::*` mint, claim, and track isolated worktrees per repo, emit six lifecycle events (`worktree::on-*`), and land branches back through a per-repo FIFO queue (rebase, test gate, ff-only merge). |
| [`github`](github/) | Rust | GitHub CLI (`gh`) as an iii worker — typed `github::pr/issue/repo/run/workflow/release/search::*` functions, what waits for you across repositories (`github::pending`), the artifacts of a pull request, a native UI for the iii app, plus `github::exec` argv passthrough and `github::api` for any GitHub REST endpoint. |
| [`tunnel`](tunnel/) | Rust | Expiring, durable leases on operator-authorized public tunnels: in-process OpenTunnel (default, stable URL, no binary) or cloudflared Quick Tunnel child processes — `tunnel::acquire` / `release` / `status`, and `tunnel::on-changed` to observe lease changes. Replaces `quick-tunnel`. |
| [`sandbox-libkrun`](sandbox-libkrun/) | Rust | libkrun sandbox adapter — runs sandboxes and worker VMs as libkrun microVMs on the engine's host: the engine's `sandbox::*` router forwards each call as `sandbox-libkrun::<operation>`, and Compose boots `package://` and `path://` VM workers through `sandbox-libkrun::worker::*`. |
| [`sandbox-code-runner`](sandbox-code-runner/) | Rust | Run Node.js and Python in iii-sandbox microVMs — run code, register bus functions from working source, and tear down runtimes on demand. |
| [`code-runner`](code-runner/) | Rust | Run untrusted Node.js and Python in-process — V8 isolates and CPython-on-WebAssembly behind one run/register_function/teardown API, with no microVM and no /dev/kvm. Code gets a global `iii` and a private scratch directory. |
| [`openwiki`](openwiki/) | Node | Source-grounded markdown wiki for any git repository — a lead agent plans the index and writer sub-agents store cited pages via `openwiki::write-page`, with router and heuristic fallback tiers, incremental refresh from git diffs on a per-wiki cron schedule, and a browser UI + JSON API under `/openwiki`. |
| [`opengantry`](opengantry/) | Node | OpenGantry governance — `gantry::verify` runs the repo gate command and mints a verdict token; `gantry::middleware` on the governed port blocks promote-class calls until the token matches the current mission revision. |
| [`pdf`](pdf/) | Rust | Read PDFs locally — `pdf::classify` routes text-based versus scanned in tens of milliseconds and names the pages that still need OCR, `pdf::to-markdown` converts with headings, lists and tables intact, and `pdf::extract-items` / `::extract-regions` expose positions and the text inside a box. Ships a console page. |
| [`document`](document/) | Rust | Read office documents locally — `document::to-markdown` converts Word, PowerPoint, Excel, OpenDocument, RTF, EPUB, CSV and text-based PDFs with their structure intact, `document::detect` names a format from its bytes in microseconds, `document::extract-assets` returns the images markdown cannot carry, and `document::ocr` transcribes a scan by rendering its pages through `browser` and reading them with a vision model. |
| [`voice`](voice/) | Rust | Speak to the console — bundled streaming speech-to-text for live dictation (`voice::dictation::*`), optional host `whisper.cpp` for final-pass and file transcription (`voice::transcribe`), read-aloud (`voice::speak`), and remote speech providers through `llm-router`, with a mic chip and a voice page. |

## SDK

Workers target the `iii-sdk` package on each ecosystem:

- Rust — [crates.io/crates/iii-sdk](https://crates.io/crates/iii-sdk)
- Node — [npmjs.com/package/iii-sdk](https://www.npmjs.com/package/iii-sdk)
- Python — [pypi.org/project/iii-sdk](https://pypi.org/project/iii-sdk/)

Each module pins its exact version in its own manifest (`Cargo.toml`,
`package.json`, or `pyproject.toml`).

### Moving to an iii release

[`scripts/pin-iii-sdk.sh`](scripts/pin-iii-sdk.sh) writes one iii release into
every SDK pin in this repository and re-locks each project that resolves an
SDK package:

- Rust: `iii-sdk`, `iii-helpers`, `iii-observability`, `iii-filter` in every
  `Cargo.toml` and `Cargo.lock`.
- Node: `iii-sdk`, `iii-browser-sdk`, `@iii-dev/helpers`,
  `@iii-dev/observability` in every `package.json`, the pnpm and npm
  lockfiles, and the pnpm `minimumReleaseAgeExclude` entries.
- Python: the same packages in `pyproject.toml` and `uv.lock`, in their PEP 440
  spelling (`0.26.0rc1`).
- Go: `github.com/iii-hq/iii/sdk/packages/go/iii` in `go.mod` and `go.sum`.
- Engine: the release CI installs (`III_RELEASE_TAG`), and the iii archive and
  its sha256 in `hermes/Dockerfile`.

It writes nothing until crates.io, npm, PyPI, the Go proxy and the GitHub
release all serve that version. `--dry-run` prints the edits and the re-lock
commands.

The last mile of an iii release, in order:

1. iii publishes the release. `Create Tag` in `iii-hq/iii` pushes
   `iii/v<version>`, and its release workflow publishes the SDK packages, the Go
   module tag and the engine archives. A release candidate from an unmerged
   branch uses `prerelease: rc` with `version_override: 0.26.0-rc.1`.
2. Run the script with that version on the workers branch:

   ```bash
   scripts/pin-iii-sdk.sh 0.26.0-rc.1 --dry-run
   scripts/pin-iii-sdk.sh 0.26.0-rc.1
   ```

3. Review `git diff`, commit and push the branch. CI builds and tests every
   worker on the published SDKs and engine.
4. Merge the pull request into `main` once CI passes. Release Control builds
   commits on `main`: it reads the descriptor index that
   [`deploy-descriptor-index.yml`](.github/workflows/deploy-descriptor-index.yml)
   compiles on each push to `main`.
5. Publish the worker releases through Release Control.

The stable release takes the same steps with `0.26.0`. Once the workers built
on it are published:

```bash
scripts/pin-iii-sdk.sh kit                            # deepwork kit ranges
scripts/pin-iii-sdk.sh template export <templates>    # synced template files into a checkout of iii-hq/templates
# commit and push that checkout of iii-hq/templates
scripts/pin-iii-sdk.sh template record <commit>       # that templates commit, in template/upstream/sync.json
```

`kit` sets each worker range in `kits/deepwork/iii.kit.yaml` to the first
release of that worker whose `Cargo.toml` pins the SDK version this repository
pins. `template record` writes the commit only when it carries every synced file
byte for byte. Commit `kits/deepwork/iii.kit.yaml` and
`template/upstream/sync.json` on a branch, push it and merge it into `main`.

## Build

Rust workers:

```bash
cd <worker>
cargo build --release
```

Node/Python workers follow the standard `npm install` / `pip install -e .`
flow — see each module's README for specifics. `harness` is a Rust worker
like the others; its `build.rs` runs `pnpm install && pnpm build` in
`harness/ui/` when the injected console UI bundle is missing or stale
(`SKIP_UI_BUILD=1` reuses the existing `ui/dist/`).

## Harness local development

See [`harness/DEVELOPMENT.md`](harness/DEVELOPMENT.md) to start the iii engine
and the local Harness stack with `worker-compose.yaml`.

## Binary releases

Rust workers ship as standalone binaries. Release Control is the only
supported interface for starting, retrying, reconciling, or canceling a
deployment. GitHub Actions only executes its authenticated steps.
See [`docs/sops/release.md`](docs/sops/release.md) for the sequence and recovery
rules.

Default targets per build (workers with platform restrictions declare an
explicit subset in `.deploy/workers.yaml`; for example, `ide` excludes Windows
and `sandbox-code-runner` excludes Intel macOS):

```text
aarch64-apple-darwin
x86_64-apple-darwin
x86_64-pc-windows-msvc
aarch64-pc-windows-msvc
x86_64-unknown-linux-gnu
x86_64-unknown-linux-musl
aarch64-unknown-linux-gnu
armv7-unknown-linux-gnueabihf
```

Intel macOS builds run natively on GitHub's `macos-15-intel` runner; Apple
Silicon builds keep the dedicated `workers-release-macos-arm-5core` pool.
Changes to this matrix take effect in newly built and published worker versions;
existing Registry versions and immutable release assets are not retrofitted.

## Registry

Workers are discovered through the workers registry API at
`https://api.workers.iii.dev`. Each release publishes a manifest entry
declaring the worker kind (`binary` / container image), supported targets,
download URLs, and immutable package metadata.
`iii call compose::add worker=<name>` queries this API to locate the right
asset for the host.

## Add a new worker

Start with [`docs/sops/new-worker.md`](docs/sops/new-worker.md) — the
cross-cutting checklist (naming, required files, CI gates, release wiring).
For the inside of a Rust `artifact.kind: rust-binary` worker, continue with
[`docs/sops/binary-worker.md`](docs/sops/binary-worker.md). Each worker ships
a consumer `README.md` per the [`worker-readme.md`](worker-readme.md)
contract (install via `iii call compose::add worker=<name>`, quickstart,
configuration).
[`docs/README.md`](docs/README.md) indexes all shared docs.

## CI

Pull requests run per-worker lint + tests for the changed worker(s).
[`.github/workflows/ci.yml`](.github/workflows/ci.yml) discovers changes from
the private [`.deploy/workers.yaml`](.deploy/workers.yaml) build catalog,
then routes:

- Rust → `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --all-features`
- Node → `biome ci` against [`biome.json`](biome.json) and `npm test`
- Python → `ruff check` + `ruff format --check` against [`ruff.toml`](ruff.toml) and `pytest`

The `terminology` job runs [`scripts/check-terminology.sh`](scripts/check-terminology.sh)
over the whole repo: it fails on the retired observer wording ("arm a wake",
"re-arm", `expects_wake`, ...); say observe / observer / observing / notify.
Justified exceptions go in
[`scripts/terminology-allowlist.txt`](scripts/terminology-allowlist.txt).

The `file-size` job runs [`.github/scripts/file_size.py`](.github/scripts/file_size.py)
on what a pull request changes and warns when a source file goes over 500
lines, or is over it already and grows. Test files and inline `#[cfg(test)]`
blocks don't count. On a branch, after committing:
`python3 .github/scripts/file_size.py --base "$(git merge-base origin/main HEAD)"`.
A file that is better left whole goes in
[`file_size_exceptions.txt`](.github/scripts/file_size_exceptions.txt) with the reason.

The `pr-checks` job additionally enforces, per changed worker: `README.md`
present, the private build entry and public `iii.worker.yaml` valid,
`tests/` non-empty, and the package version not behind the PR base. It also
requires non-empty public discovery tags on workers whose interface capture is
enabled — see the
[Registry metadata step](docs/sops/new-worker.md#registry-metadata).

Full reference (discovery buckets, interface boot smoke, e2e workflows):
[`docs/architecture/testing-and-ci.md`](docs/architecture/testing-and-ci.md).

## CD

Release Control is the only supported release interface. For each source SHA,
[`deploy-descriptor-index.yml`](.github/workflows/deploy-descriptor-index.yml)
uses the repository-owned compiler to join `.deploy/workers.yaml`, the public
manifest, and the package manifest exactly once.

This repository only builds. [`build.yml`](.github/workflows/build.yml) takes
one worker and one exact source SHA, validates the selected descriptor, builds
one independent job per build unit through
[`_deploy-build.yml`](.github/workflows/_deploy-build.yml), captures the
registered interface, and uploads only immutable, content-addressed bytes:

- release assets under the shared `build-<source_sha>` prerelease, uploaded
  once and never overwritten (an existing asset with different bytes fails the
  job);
- an OCI index tagged `build-<source_sha>` when the descriptor declares an
  image;
- an attested `build-manifest` artifact naming every asset by URL and SHA-256,
  the image digest, the descriptor and the captured interface.

Release Control reads that manifest and publishes the Registry version, moves
the `@next` or `@latest` channel by compare-and-swap, creates the versioned
GitHub release and tags the image. No workflow here knows a version, a channel
or a Release Control endpoint.

Step-by-step (variants, troubleshooting, rollback):
[`docs/sops/release.md`](docs/sops/release.md).

## License

Apache 2.0 — see [`LICENSE`](LICENSE).
