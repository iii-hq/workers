# provider-claude-code

Claude **Pro/Max subscription** provider worker behind
[llm-router](https://github.com/iii-hq/workers/tree/main/llm-router). It lets the
stack generate against a personal Claude Code subscription (billed to the plan)
instead of a pay-per-token API key, by reusing the OAuth credentials the Claude
Code CLI already stores locally and speaking Anthropic's **Messages API** with a
Bearer token. It is the Claude analog of
[`provider-openai-codex`](../provider-openai-codex/).

Implements the provider protocol from `tech-specs/2026-06-agentic/llm-router.md`:
`provider::claude-code::stream` (Messages SSE → `AssistantMessageEvent` frames
into a router-owned channel), `provider::claude-code::refresh_models` (fetches
and reconciles the model catalog, with a curated fallback), and
`provider::claude-code::count_tokens` (exact prompt token counts behind
`router::count_tokens`). For **API-key**
billing (teams/CI/production), use [`provider-anthropic`](../provider-anthropic/)
instead — that provider speaks the same API with `ANTHROPIC_API_KEY`.

The same worker is also a **Chat harness**, `claude-code`: a Chat
conversation can run in the interactive Claude Code CLI itself, in Claude
Code's own background sessions (`claude --bg`), instead of iii's agent loop.
See [The Chat harness](#the-chat-harness-claude-code). On a computer without
the CLI, the worker can [install it](#installing-claude-code).

> ⚠️ **Terms-of-service caveat — local/personal dev only.** This drives a
> personal Claude Pro/Max subscription outside the official Claude Code CLI: it
> sends the Claude Code identity system prompt and the
> `anthropic-beta: oauth-2025-04-20` header so `api.anthropic.com` accepts the
> subscription OAuth token. That is plausibly against Anthropic's terms and may
> risk account action. Use it for local, personal development. For
> team/CI/production, use official API-key billing (`provider-anthropic`). You
> assume the risk.

## Credentials

This worker is a **dumb token consumer** — login and refresh live out-of-band.
Every call gets its token through one account source (`src/accounts.rs`), which
decides between two paths:

### Accounts held by the tmux worker

When the [`tmux`](../tmux/) worker registers `tmux::accounts::credential`, it
holds the Claude Code accounts, and every token comes from it:

- **Which account:** a stream uses `provider_options.account`, the concrete
  account id the harness froze on the turn. Without it (an older harness, a
  direct `router::chat`), and for model discovery and token counting, which
  have no turn, the provider uses the **global account**: it reads the id from
  `tmux::accounts::list`'s `global` field (kept 30 s, and named again after a
  401 or an `unknown_account`) and asks for that id, so the token cache never
  serves the previous account after a switch. A `global` of `null` (no
  account signed in as the global one) is `auth_expired`. tmux's answer must
  name the account asked for when it names one; a token for another account
  is never used.
- **A pinned account never falls back:** a stream with
  `provider_options.account` runs on that account's token or not at all.
  Without the tmux worker, or while it cannot be told whether tmux holds the
  accounts, it fails as `transient` instead of running on the `~/.claude`
  token, which is another account (and its quota).
- **Detection:** "tmux manages the accounts" means
  `engine::functions::list {prefix: "tmux::accounts::", include_internal: true}`
  lists `tmux::accounts::credential`. The answer is kept 30 s. A list call that
  fails is not absence: it is tried three times (250 ms, then 500 ms apart);
  then the last answer stands, and with none known the call fails as
  `transient` (it never takes the vault path, and the boot import below runs
  only on a confirmed absence). A `function_not_found` from tmux drops the
  answer so the next call looks again. The function is the signal rather than tmux's
  account registry (`claude.managed` in its usage): tmux serves and renews the
  global account's token even without a registry, so a vault copy of that
  token would drift from the one tmux renews.
- **No vault:** while tmux manages the accounts, the provider neither reads nor
  writes the `auth-credentials` vault, and the boot import below is skipped.
- **Cache:** each account's token is cached by id until 60 s before its
  `expires_at_ms`; one without an expiry is never cached, and an expired one is
  never sent. An answer that arrives after the account's token was dropped
  (a 401 elsewhere) is used once and not cached. tmux renews a token that
  expires within five minutes.
- **A 401:** the provider drops that account's token, asks tmux once more and,
  when it gets a different token, sends the request again once. A 401 that
  survives is `auth_expired` ("Claude Code rejected the sign-in of the account
  …"). When tmux gives no token on that second ask, its own refusal stands
  (below): `busy` stays `transient`, not a sign-in to redo. Streaming,
  discovery and token counting all do this.
- **tmux's refusals** become the turn's error frame: `not_signed_in` and
  `token_expired` → `auth_expired`, `busy` (a renewal under way) or tmux not
  answering → `transient` (the router retries), `unknown_account` →
  `permanent`. Discovery keeps the last slice on all of them, and fails with
  `auth_expired` when the global account must sign in again.

### Without the tmux worker

Today's path, unchanged, for every call on the global account (a stream
without `provider_options.account`, model discovery, token counting):

1. **Vault (intended authority):** the `auth-credentials`
   worker (`auth::get_token`), populated by an `oauth-claude-code` sign-in flow.
   A near-expiry token makes this provider call the vault-owned refresh
   (`oauth::claude-code::refresh`); it never calls the OAuth token endpoint
   itself. That worker/flow is out of scope here — this provider only
   *consumes* and *calls*. The credential record it expects is
   `{ type: "oauth", access_token, refresh_token?, expires_at?(seconds),
   provider_extra: { subscription_type?, scopes? }, refresh_fn:
   "oauth::claude-code::refresh" }`.
2. **Local dev fallback:** when no vault is running, the worker reads the
   `claude` CLI's own credential (read-only — the CLI owns its refresh,
   including rotating the refresh token): `${CLAUDE_CONFIG_DIR:-$HOME/.claude}/.credentials.json`
   and, on macOS, the "Claude Code-credentials" login Keychain item (via
   `security find-generic-password`), taking whichever expires later — the
   macOS CLI stops updating the file once it uses the Keychain. The
   `claudeAiOauth.expiresAt` is epoch **milliseconds**; it is stored as seconds
   in the vault shape. Requires host access to those stores, so it does not
   apply to sandboxed/microVM-managed workers. On boot the worker also does a
   one-time, read-only import of that credential into the vault when the vault
   is present but empty (never written back).

API-key credentials are rejected — they belong on `provider-anthropic` under
provider id `anthropic`.

## Behavior

- **Registration:** self-declares via `router::provider::register` with backoff,
  and re-declares on every `router::on-ready` event (it observes that function
  at boot). It advertises dynamic model
  listing and `credential_env_var: None` (OAuth-only); identity binds via the
  `registration_token` persisted in state (scope `provider-claude-code`).
- **Models:** attempts the authenticated `GET /v1/models` at startup, on
  explicit refresh, after router readiness, and every ~15 minutes. Picker-visible
  results become **namespaced** router ids (`claude-code/<upstream-id>`). If the
  models endpoint refuses the subscription OAuth token (403) — or returns
  nothing — a small **curated fallback slice** is reconciled instead of blanking
  the catalog, so streaming still works. A 401 (the token itself was rejected)
  or an expired token fails the refresh with `auth_expired`, so setup asks for
  a new sign-in instead of listing models a chat cannot use. Those failures and
  transient ones preserve the router's last-known-good slice. Namespacing prevents `AmbiguousModel`
  collisions with `provider-anthropic`.
- **Request:** Messages API — `messages`, `tools`, `max_tokens`, `stream: true`,
  optional adaptive `thinking` + `output_config.effort`, and automatic prompt
  caching. `system` is always an array whose **first block is the Claude Code
  identity line** (a wire-only artifact required by the subscription backend);
  an optional router-supplied harness prompt follows as a second block. Headers:
  `authorization: Bearer`, `anthropic-version: 2023-06-01`,
  `anthropic-beta: oauth-2025-04-20`.
- **Token counting:** `provider::claude-code::count_tokens` (behind
  `router::count_tokens`) posts the stream body (identity block, the
  `thinking` / `output_config.effort` mapped from an optional `thinking_level`,
  the trailing-assistant drop; no `max_tokens`, `stream` or cache markers) to
  the messages endpoint's
  `count_tokens` sibling (`/v1/messages/count_tokens`) with the same OAuth
  credential and headers as streaming, for an exact provider-metered count
  (`estimator: "provider"`). It never runs the model and costs nothing; a
  non-2xx answer is returned as an error so the router can fall back to an
  estimate.
- **SSE:** `content_block_delta` (`text_delta` → text, `thinking_delta` →
  thinking, `input_json_delta` → tool calls), `message_delta` → usage,
  `message_stop` → terminal. Unknown event types are ignored (forward-compat).
- **Liveness / errors:** `ping` at least every 30s of silence; 401/403 →
  `auth_expired`, 429 → `rate_limited`, context-overflow → `context_overflow`,
  5xx/network → `transient`, other 4xx → `permanent`. The router owns retry
  policy.
- **Usage limit:** a 429 whose `anthropic-ratelimit-unified-status` is
  `rejected` means the account's subscription limit is reached, not a busy
  moment (`limits::is_usage_limit`). Its error frame stays `rate_limited` and
  carries `error_details: {usage_limit: true, window?, resets_at_ms?}`: the
  window from `anthropic-ratelimit-unified-representative-claim` (`five_hour`
  → `five_hour`, `seven_day*` → `week`, anything else left out) and the reset
  from `anthropic-ratelimit-unified-reset` (else the window's own
  `-5h-reset` / `-7d-reset`), unix seconds turned into milliseconds. The
  router never retries it and hands the details to the caller. These are the
  headers the Claude Code CLI reads; Anthropic's public API docs do not list
  the `unified` family.

## Fast mode

`provider_options.claude-code.speed: "fast"` sends `speed: "fast"` on Opus
5.5, Fable 5.2 and Mythos 5.2, and on Opus 5 (research preview, with the
`fast-mode-2026-02-01` beta added to the OAuth one), which the catalog marks with a `speeds` tier
(no pricing: a Pro/Max plan bills fast mode as extra usage). An account
without it gets a 400 ("Fast mode is not enabled for your organization"); the
request then runs once more at standard speed with a warning, and the worker
log names the reason. A fast request Anthropic serves at standard
(`usage.speed: "standard"`) adds a warning. With
`RUST_LOG=provider_claude_code=debug`, every stream logs one
`claude-code stream timing` line (requested and served speed, time to first
output and to visible text, total time, output tokens, tokens/s), which is
the quickest way to compare Standard and Fast.

## Installing Claude Code

The Chat harness and the sign-in of an account need the Claude Code CLI on this
computer. `provider::claude-code::install` puts it there, with no terminal, no
Node.js and no `sudo`:

```bash
iii call provider::claude-code::install          # starts or joins the install, answers at once
iii call provider::claude-code::install::status  # where it is now, for one read
```

```json
{"state": "succeeded", "started_at_ms": null, "path": "/home/me/.local/bin/claude", "version": "2.1.358 (Claude Code)", "error": null, "log": []}
```

It runs Anthropic's own installer from `https://claude.ai/install.sh`, the same
as this in a terminal:

```bash
curl -fsSL https://claude.ai/install.sh | bash
```

That downloads the binary for this system, compares it with its checksum and
leaves it at `~/.local/bin/claude`; Claude Code then updates itself. It needs
Linux or macOS, `HOME` set for the engine, `bash`, and `curl` or `wget`. The
functions take no input: no caller chooses an address or a version.

To follow an install, observe `provider::claude-code::install::on-changed`
instead of reading the status in a loop. Only this worker calls it, with that
same status: when an install starts and when it ends (one that ends at once may
give only its end). A new observer is also sent the current status, `idle`
when no install ran since the worker started. Calls arrive in no sure order,
and a worker that stops calls nothing: read `install::status` once to confirm
an end, and once more when nothing arrives for a while.

- **Already there:** a `claude` on `PATH` or in the usual folders
  (`~/.local/bin`, Homebrew's, `/usr/local/bin`) is the answer, `succeeded` at
  once, and nothing is downloaded. Those are the places the tmux worker looks
  in to sign in, so a `claude` that is only at a `harness.claude` of your own
  does not count: the install puts one in `~/.local/bin` beside it. The harness
  itself runs only the one at `harness.claude` ([Configuration](#configuration)).
- **A worker that stops:** stopping the worker in the middle of an install
  stops the download and the installer with it. A worker that is killed
  outright (`SIGKILL`) leaves the installer running.
- **`state`:** `idle` (no install ran since the worker started; also a worker
  that restarted mid-install), `running` since `started_at_ms`, `succeeded` with
  the `path` and the `version`, or `failed` with one sentence in `error` and the
  installer's last lines in `log`. A run is stopped after 10 minutes. Calling
  `install` after a failure starts over, and installs again over a `claude`
  that does not start. The installer writes to `~/.local/bin` only: a `claude`
  that does not start and is found first, earlier on `PATH`, is not replaced,
  and the install fails again, naming that file, until you remove it.
- **Who calls them:** the ADE. Its setup starts the install when the person
  chooses Claude Code and this computer has no `claude`, and its Claude Code
  sign-in does when `tmux::accounts::login_start` answers `not_installed`.
  Agents call none of them: the harness refuses an agent's call to them whatever
  its policy allows, and `code-runner` refuses one from the code it runs.
  `iii-permissions.yaml` declares the same rule.

## The Chat harness (`claude-code`)

A conversation in the `claude-code` harness is one of Claude Code's own
background sessions (`claude --bg`): the real, interactive CLI, with its
tools, skills, slash commands and claude.ai connectors (such as Claude
Design), not the Agent SDK. It keeps running without a terminal, and the
person can open the same session at any time with `claude attach <id>`: what
they type there shows in the Chat, and what the Chat sends shows there. It
needs Claude Code installed and signed in on the same computer (Linux or
macOS) and the [`harness`](https://github.com/iii-hq/workers/tree/main/harness)
worker; no tmux, no Node.

```bash
# The harness is listed once the worker finds a Claude Code with background sessions.
iii call harness::harnesses::list
```

```json
{"harnesses": [{"id": "iii", …}, {"id": "claude-code", "name": "Claude Code", "worker": "provider-claude-code", "state": "ready", "mark": "claude-code", …}]}
```

`state` is `install` when the `claude` binary is missing or too old to have
background sessions; `detail` says which.

The name Claude Code gives its session is passed on (`harness::agent-named`).
The harness takes the first one, and only while nobody has named the
conversation.

```bash
# A conversation in a project folder.
iii call harness::send --json '{"harness":"claude-code","message":"What does this project do? Two lines.","options":{"metadata":{"fs_scope":{"root":"/home/me/projects/app"}}}}'

# The same session in a terminal.
iii call claude-code::sessions::list
```

```json
{"sessions": [{"session_id": "s_…", "cwd": "/home/me/projects/app", "background_id": "1a2b3c4d", "attach": "claude attach 1a2b3c4d", "running": true, "sub_agents": 0, "commands": 1, …}]}
```

`sub_agents` and `commands` count what runs in it now: its sub-agents, and
its background shells and monitors (what a move to another account stops).

The first time Claude Code opens in a folder it asks whether to trust it; the
Chat shows that question as a card, and the answer is kept for the folder, as
in the terminal.

On a yes, the worker opens `claude` there in a terminal of its own and answers
its question. It does so with `IS_DEMO=1`, so that Claude Code's first screens
(a theme, its security notes) do not stand in the way on a computer where nobody
has opened it yet; they still come the first time the person does. Claude Code
trusts the home folder for one session at a time, so a conversation cannot run
there: give it a folder of its own.

What the Chat gets:

- **Streaming.** A local proxy (127.0.0.1 only, with its own certificate
  authority in the harness's folder, trusted only by the `claude` processes the
  harness starts) reads the replies as Claude Code receives them; the
  transcript fills in anything it missed. Nothing is logged: no header, body or
  token. What a conversation's commands open through it to other hosts
  passes unread. When one side has finished, such a connection ends after a
  minute without a byte.
- **Cards.** AskUserQuestion becomes a question card, and a permission Claude
  Code would ask for in the terminal a permission card (below). A card can be
  answered on the card or by the next message; a message that names one of the
  options chooses it.
- **Sub-agents.** Each one is a read-only child conversation, `working` while
  the sub-agent writes (written again if something else changed it) and `done`
  when it ends; Claude Code then goes on by itself, as a turn of its own. A
  finished sub-agent the main agent sends a message to (SendMessage) runs
  again: its conversation reads `working` again and shows that message. A
  conversation moved to another account's folder takes its sub-agents along:
  they are read where Claude Code writes them from then on. A sub-agent that
  stops without finishing (its Claude Code process ended under it) reads
  `done` with the reason `stopped`: when Claude Code says so in the main
  transcript, when the worker starts Claude Code again for the conversation,
  or when the worker restarts and finds that conversation's Claude Code gone
  or started after the sub-agent last wrote.
- **Model and effort.** The models are this provider's (`claude-code/…`). A
  switch restarts the session as a copy that carries the whole conversation
  (Claude Code keeps the options a background session started with).
- **What is typed is the message.** Control characters never reach the
  terminal, and neither do the characters nobody sees that Claude Code takes
  out by itself, such as the marks around a phone number copied on a phone:
  it could wait for a second Enter then, and the turn never began. An emoji
  made of several and letters that join (Persian, Hindi) stay whole. The
  Enter always sends it as written: a message that ends in `\`, `:tada` or
  `@./src` gets a space after it, or Claude Code would go on to a new line or
  pick from a list, and a `/name` that is no command is answered as unknown,
  not run as the one most like it (`/ex` closed Claude Code). For a plugin's
  command that means its whole name, `/plugin:name`. A `!` runs in the shell
  only as the message's own first character, not once an unseen one before it
  is gone, and a `/` with no name after it is text, as is a `!` alone. A
  message that is only `exit`, `quit`, `:q` or `:wq` gets a full stop, so
  Claude Code answers it instead of closing. A `/name` with arguments is typed
  in two pastes, its name and its arguments: Claude Code takes one paste of four
  lines or more, or of more than some 800 characters, for text, a `/name` in it
  too, and the command would not run.
- **Messages while it works.** A message sent while Claude Code works goes
  into the running turn, as in Claude Code's terminal: it is typed into the
  session at once, Claude Code queues it and its model reads it at its next
  step, and the Chat shows it sent (`merged`), not queued
  (`claude-code::harness::steer`, chat-harnesses H24). The Chat transcript has
  it once, where it was sent. When Claude Code finishes before it takes it,
  it runs the message as its next prompt and the turn goes on until that one
  ends; after a Stop it runs it after the interruption, in a turn of its own.
  While a card waits for its answer, while Claude Code starts or shows a
  dialog, before the turn's own message has reached it and during a slash
  command, the message waits in the harness's queue for the turn to end
  instead (a card's answer then arrives as a turn of its own). A message
  that starts with `/` or `!` always runs as a turn of its own. Messages on
  their way are saved with the conversation, so a restart of the worker does
  not show them twice; one that cannot reach Claude Code any more (it started
  again, the worker stopped before typing it) is said in the Chat.
- **Letting go.** `claude-code::harness::release { session_id, moves? }`, for the
  harness, ends the conversation's background session between turns and forgets
  which one it was: the next turn starts a new one, with none of what was said.
  It answers `busy` with a `reason` (`turn`, `subagent`, `background`, `card`,
  `message`) and changes nothing while something still needs the session, or
  when Claude Code's daemon can't say; for `background`, `what` names the commands
  and monitors that run, where the worker knows them. From when it stops the
  session, nothing more is written into the chat. A terminal session the Chat
  only follows stays in the terminal. Nothing is deleted: the
  transcript stays, and so does a session with a worktree of its own, in the
  daemon's list. The account, the options and the sub-agents' conversations stay
  with the conversation; the new session works in the folder its first message
  names.
- **To another agent and back.** With `moves: true` the conversation goes to
  another agent (`harness::switch`): the rules allowed for this conversation, the
  model, the effort and the client's instructions go too. The answer has `asks`:
  true when Claude Code asked about more than the chat's permission mode says,
  false when not, absent when nobody can say (no approval gate, or it never ran).
  A conversation that comes here, or back, starts a new session in the folder the
  chat is in now, and gets the earlier part as below. The two capabilities for it
  are declared only to a harness that says the chat's mode in its turns
  (`follow_chat_mode` of `describe`). See [A conversation that was
  handed over](#a-conversation-that-was-handed-over) for what it asks.
- **A chat that left while the worker was away.** The person can hand a chat over
  although this worker is not running. So at its start, and each time it lost the
  engine, the worker asks session-manager who runs each of its chats, and writes
  nothing into one until that is said. It lets go of a chat that is another
  agent's, or that left and came back, as with `moves: true`, and stops its
  background session; when that fails three times, the chat says so, with the
  command that stops it. Its start waits 3 seconds for the answers: a chat nobody
  answered for is picked up later, and holds up no other. A turn says when the chat was last handed over
  (`handed_over_at`): what is here from before that is over, too.
- **What came before.** A Claude Code session that starts without a transcript
  in a chat with earlier messages gets them in front of its first message, from
  `harness::handoff::render`. A command (`/name`, `!` or `&`) goes alone, and the next one
  brings them. They stay owed until Claude Code goes on from the message, over a
  restart too: one stopped before that is taken out of the conversation with
  them, and the next one that starts a turn brings them again. If the harness
  can't render them within 10 seconds, the chat says so, the turn goes on, and
  the next message tries again. A harness that doesn't offer them, too old or
  just starting again, is asked again at the next message, without a word in the
  chat. It is typed as part of a message and stays text: no command in it runs,
  and an `@` gets a backslash. The turn's report says how they stand (`earlier`: `taken` or `owed`),
  and names the model.
- **The Enter of a message never chooses in a dialog.** The worker pastes a
  message, then presses Enter. When a dialog, such as a permission's, has the
  keys by then, because somebody at the terminal sent the text or cleared it,
  the Enter waits until the person answered the dialog. What they write in the
  prompt meanwhile is theirs to send. When they cleared the message for it, and
  it was no command, the Chat says that it did not reach Claude Code. A message
  that waits for a dialog before it is pasted is not typed behind what stands in
  the prompt once the dialog is gone: its turn fails and says why, and so does a
  later one's, or a retry's, while those words stand there. For one sent into a
  turn, the Chat says why. With no such message before it, one that waited only
  in the harness's queue is typed behind a draft of theirs.
- **Stop** presses Escape. A message stopped before Claude answered anything
  is put back in the prompt by Claude Code, and so is a `!` command that was not
  over. The Chat keeps it as sent, so the worker erases it there, and the next
  message goes alone; the turn ends as it does. It goes only when it is all that
  stands in the prompt: with the person's words beside it, or once they moved the
  cursor in it, it stays, and the next message is typed behind it, as behind any
  draft of theirs, unless a message waited for a dialog, as above. A long one is
  there as `[Pasted text #2 +5 lines]`, and is told from a paste of theirs by its
  number. An Escape pressed in the terminal leaves the message for whoever
  pressed it, until the Chat sends another; one taller than the prompt, which
  shows only its end, stays then too. A message typed in the terminal is never
  erased.
- **Slash commands** Claude Code runs from a prompt work from the Chat; a command
  that only opens a screen (such as `/status`) comes back as that screen's text,
  unless somebody at the terminal sent it or cleared it before the worker's Enter
  and wrote on.
- **A message that starts with `!`** runs in the shell, with no question asked,
  and what it printed comes before Claude's reply, in a block of code. It comes
  once the command is over, errors with the rest, with colours left out. A very
  long output is what Claude Code keeps of it: its start and the path of the
  whole. The Chat doesn't show it as a tool call, because the person ran it, not
  Claude, and says nothing of whether the command worked, which Claude Code
  doesn't record. A command stopped before it was over shows no output, for the
  same reason. One run in the terminal's shell mode is named first
  (`Command in the terminal: !ls`).
- **Attachments** are saved where Claude Code reads them without asking (the
  session's scratchpad) and listed in the prompt. A stored one is fetched once a
  message, 8 MiB at a time, straight to the disk, and checked against
  session-manager's size and SHA-256. A picture that Claude Code doesn't open (a
  phone's HEIC, a TIFF) is saved as the one the app made of it, when the
  message has one, under its name with that one's extension. One that could not be saved is named in
  the prompt and in a notice in the Chat, with the reason when the disk is full.
  The files of a message are given up once session-manager is silent for a
  minute, and after 15 minutes in all (a file of 200 MiB at the slowest its
  pieces may come takes 12.5). A Stop ends the download too: the message does not
  go to Claude Code.
- **A file's name in the sentence.** Where the message's text has a file
  (`@attachment(id="…")`, which the apps show as its name), Claude Code reads the
  name, and the list below says which path each name is
  (`- report.pdf: /tmp/…/1798…-report.pdf`). A file from earlier in the
  conversation is fetched and listed too, and a picture that the message has in
  two blocks is listed once. A name that is more than letters, digits, `.`, `_`
  and `-` is in quotes, written as JSON writes it, with an escape for what Claude
  Code would act on (`<`, `` ` ``, `@`, `/`) or nobody would see. Two files with
  one name have their ids behind it. A token inside code, or of a file the
  conversation doesn't have, stays as written. A message without tokens has the
  list of paths alone. The description says so with
  `capabilities.attachment_mentions: true`.
- **Files in a message that Claude Code runs** (`!…`, `/name …`) are paths, never
  names, and there is no list: the shell would run its lines, and a command would
  take its words for arguments. A file the text mentions has its path in that
  place. The others come behind it: in a comment line after a `!`
  (`# /tmp/…/1798…-a.png (sent from the Chat: open with Read)`), and as the last
  arguments of a command (`/review src /tmp/…/1798…-a.png`), so `$ARGUMENTS` has
  them and `$1`, `$2` count each as one. Of a file that could not be saved, the
  message says only that one is missing, a token of it becomes
  `@attachment(id="not-delivered")`, and the notice in the Chat has the name.
- **Old copies of attachments** are removed when a message with attachments
  comes: those of more than 7 days, then the oldest past 1 GiB in all, never one
  of the last 24 hours. A copy goes only as it was saved, by the worker's own
  record: one that was changed stays, and so does what a tool wrote beside it.
  The record is the conversation's, so the copies in the scratchpad it had
  before it went on under another Claude session go too. A conversation whose
  turn runs, or that waits for the person, keeps all of its copies. Copies saved
  before there was a record, and those of a deleted conversation, are left; in
  `/tmp` they stay until the system clears it.
- **Restarts.** The harness keeps its conversations in its folder; background
  sessions keep running while the worker restarts, and an open card is picked
  up again.
- **Background shells and monitors** (chat-harnesses H26): what Claude Code
  leaves running (a Bash call with `run_in_background`, a command moved to
  the background with Ctrl+B, the Monitor tool) is listed, read and stopped
  from the Chat's background tray. See below.

A background session stops by itself after about an hour without use; the
next message starts it again on the same conversation. Deleting the
conversation in the Chat stops and removes its background session.

### A session that began in a terminal

The ADE's **Import conversations** continues a Claude Code session in the Chat
(**Continue in Claude Code**), through `claude-code::harness::adopt`
(internal). The conversation opens with the session's earlier messages, drawn
as the Chat draws its own: the replies, the calls with their results, and what
was typed in the terminal, with the time of each; its sub-agents open as child
conversations. What `/rewind` took back is left out, and so are pictures.

```json
{"session_id": "s_…", "agent_session_id": "<Claude Code's session id>", "cwd": "/home/me/projects/app", "history": true}
{"status": "adopted", "history": "loaded", "messages": 42, "commands": 118, "first_message": "Fix the login"}
{"status": "refused", "reason": "in_use", "message": "Another chat already continues this Claude Code session."}
```

The first message from the Chat starts Claude Code on that session with the
Chat's settings (its model, cards, streaming and permission mode, whatever mode
the terminal was in). From then on it is as a conversation that began in the
Chat. Where the session is until then decides how it goes on:

| the session is | until the first message | the first message |
| --- | --- | --- |
| closed | | resumes it, the same session |
| open in a terminal | what happens there shows in the Chat, with a turn for each prompt; Stop has to be pressed there | goes on in a copy, since two Claude Codes on one session lose messages; the terminal keeps the original, which the Chat no longer shows |
| sent to the background with `/bg`, before the import or after | as above | resumes it, the same conversation |

The Chat says so when it opens a session that a terminal has, and when it goes
on in a copy. While Claude Code is at work in a background session that the Chat
has not started yet, no message goes into it: it would run with that process's
permission mode and without the Chat's cards. One sent while the Chat follows a
turn there waits for the turn's end; any other fails and says to send it again
once the work is done. One session continues in one conversation: another import
of it is refused (`in_use`), also when the Chat began it. The other reasons are
`invalid_id`, `no_folder` (its folder is gone), `cannot_resume` (no messages of
it here) and `started` (the conversation ran already). When Claude Code cannot
say whether the session runs in the background, the import fails and asks to try
again. Deleting a conversation that sent nothing yet leaves the session as it
is.

The ADE also asks about a session without the import being opened: "Claude Code
is open in a terminal", with **Continue here** and **Not now**. The worker finds
them in Claude Code's own records (`~/.claude/sessions`), every two seconds
while an ADE is open, through three internal functions:

| function | |
| --- | --- |
| `claude-code::terminals::list` | the sessions to ask about, newest first: `{"ask": true, "sessions": [{"agent_session_id": "…", "title": "Fix the login", "cwd": "/home/me/projects/app", "started_at_ms": 1798740000000}]}` |
| `claude-code::terminals::set` | keeps what the person answered: `dismiss` (sessions not to ask about again) and `ask` (whether to ask at all); answers the list |
| `claude-code::terminals::on-changed` | the event: the list changed, read it again |

A session is on the list while its terminal is open, once something was said in
it, and when no conversation continues it. `claude -p`, the SDK and background
sessions never are. Each is asked about once: an answer is kept in
`sessions.json`, for every browser and across restarts, and so is a session that
a conversation took over, which its terminal may still have open.

### iii functions in a session

A session can call iii functions from its shell with the `iii` command line
tool. The worker gives it three things:

- **The engine address.** `III_URL` holds the address of the engine this
  worker is connected to, so `iii call` reaches that engine by default. When
  the worker's own engine URL has a user name, a password, a path, a query
  string or a fragment, sessions get no address and no note: their `iii` tool
  then uses an `III_URL` of your own if there is one (your shell profile,
  your Claude Code settings), else the project's compose file or the local
  default engine. The
  worker logs one warning at startup that does not show the URL. A secret in
  the host name cannot be recognised: set `iii_cli: false` there.
- **Which conversation it is.** `III_SESSION_ID` holds the iii session id of
  its conversation and `III_HARNESS_ID` its harness, `claude-code`, as
  [`acp-client`](../acp-client/) gives its agents. A function that asks for a
  conversation takes the first: `iii call harness::observe
  session_id=$III_SESSION_ID …`. A session that already ran when you updated
  the worker may have another conversation's; see below.
- **A short note**, added to the system prompt with `--append-system-prompt`:
  how to call and find iii functions, how to link another chat in a reply
  (`@session(id="…")`, which the console draws as its title), when to show
  screens on a canvas (the [`canvas`](../canvas/) worker), where its guide is
  and that every `canvas::` call gives the session id, what not to run, and to
  link each file a reply names by its absolute path, which the console opens
  on a click. It is sent only when `iii` is on the PATH the worker gives
  `claude`. Your own
  `--append-system-prompt` in `claude_args` keeps its text and the note
  follows it. With `--append-system-prompt-file` there, no note is sent.

- **What its client says of it.** The description declares
  `capabilities.instructions: true`: the system prompt a client sends with a
  conversation (`options.system_prompt`, a turn's `instructions`) follows the
  note, or stands alone where there is none. With
  `--append-system-prompt-file` in `claude_args` it is not declared.

Claude Code keeps the system prompt of a conversation's first request until it
compacts the conversation (2.1.358). One that started before the note existed
goes on without it, and other instructions for a conversation that runs reach
it only then, or in a new conversation.

The session's `III_URL` replaces one from your shell or your Claude Code
settings: the worker's settings file takes precedence over the user, project
and local ones. To reach another engine for one call, use
`iii call --engine <url>`. To start another project's own engine, run
`env -u III_URL iii compose --up`: with `III_URL` set, `iii compose --up`
joins the engine it names and starts none.

Set `iii_cli: false` in the `harness` block to turn the address and the note
off; the ids stay. The worker stops setting `III_URL` as soon as it restarts
with the key off. A conversation that already has the note keeps it until it is
compacted or you start a new one.

The ids belong to the conversation. They are the same after Claude Code stops
and starts again, after a change of model, which goes on in a copy with a new
Claude session id, and after a move to another account. Claude Code's own
sub-agents run in the same process and have the same ids; a conversation an iii
agent started with `harness::spawn` has its own. Each conversation starts on a
settings file of its own, because Claude Code's daemon hands its own
environment to every session, and that may be another conversation's shell. It
is `claude-settings/<session id>.json` in the worker's state folder, named by a
hash of the id when that is empty, over 100 characters, or has anything but
lowercase letters, digits, `_` and `-`. It is deleted with the conversation, or,
while Claude Code still lists a session of it (one in a git worktree of its own,
say), when the worker next starts after that session is gone.

A function may say in its metadata that a field of its payload is the caller's
own conversation (`"caller_session_field": "session_id"`, as `kanban`'s do, so
that a ticket knows who wrote it). At each start of Claude Code the worker reads
those from the engine and sets `III_CALL_DEFAULTS` in the conversation's settings
file, with its id: `iii call` (0.27 or later) then sends it by itself, unless the
call says another. Claude Code has nothing to do for it.

- Defaults you set yourself, in the `env` of the settings files Claude Code
  reads there (`--setting-sources` and `--restricted` in `claude_args` count),
  stay. Only the field that takes the caller's conversation is this one's,
  whatever a file says: a file can't know which conversation reads it.
- In a sub-agent's conversation, and in one with limits, the file has the
  conversation's id and none of your defaults. What allows a command there reads
  the command, and a default that comes from a file isn't in it.
- An engine that doesn't list its functions within a second starts Claude Code
  without the id, and a worker added later is covered from the next start on.
- The variable names a namespace and a function, not an engine: `iii call` sends
  the id to another engine too (`--engine`, `--address`, `--port`).
- What Claude Code leaves running in its shell, a server say, keeps the
  conversation's id for as long as it runs.
- Claude Code could write the field itself, so it proves nothing. Never for
  `harness::`, `session::` and `engine::` functions, whose `session_id` is
  whichever conversation the call is about, but for `harness::tell` and
  `harness::peers`, where it is the one that writes.

A conversation that already runs when you update the worker gets its ids the
next time Claude Code starts for it. Until then it has none, or, when Claude
Code's daemon was started from another conversation's shell, may have that
conversation's: a function called with them would act on the other one. Its note
doesn't mention them. One that works in a git worktree of its own gets its ids
with its next change of model, effort or account.

Unless permission questions are off, Claude Code asks before every command with
a variable in it, even one that a rule allows. So the note tells the session to
read the id once, with `printenv III_SESSION_ID`, and to write it out.

In the modes that ask you about commands (`manual` and `acceptEdits`), two calls
run without a card: a message to another conversation's agent
(`iii call harness::tell`) and the list of those it can write to
(`harness::peers`; with `all=true` that is the title, folder and id of the
conversations of every project). The harness decides who writes to whom and asks
you about a message itself where its rule says so, so Claude Code's question
would only come on top. The gate that sees every call allows them when the
command is that one call and nothing else: no second command, variable,
redirection or other option (`--engine` would send it to another computer), no
other conversation's id, and only in a session that started with this engine's
`III_URL`. Any other form is asked about. Your own `deny` and `ask` rules win over
it, and in a conversation with limits the harness judges, as for every call of
iii. `auto`, `dontAsk` and `plan` treat the two as any other command. A
conversation that already runs when you update the worker is asked as before
until Claude Code next starts for it.

This is not an access policy. A session has a shell on this computer, so it
can reach any engine this computer can connect to and call any function there.
The only limit is Claude Code's own permissions.

### Permission cards and rules

A `PermissionRequest` opens a `cc_p_` card whose request carries a
`permission` object (v2, permission-requests contract §1): its kind, a plain
line ("Run npm test in acme-web"), details (the command, the diff, the file's
first lines, the URL, the MCP arguments), risk marks (`runs_command`,
`outside_project`, `network`, `shared_change`, `others_content`,
`destructive`; high when any of the first set is there) and the choices:
Allow once, the Always choices Claude Code suggested, Deny. "This
conversation" echoes every suggestion with destination `session` (Claude
Code's own "don't ask again" applies them all), of the modes only "accept
edits" (never `plan` or `bypassPermissions`); with edits and more it reads
"Always allow this and all edits in this conversation". "This project"
echoes the `addRules` ones with `localSettings` (`.claude/settings.local.json`).
A card with a danger mark (code downloaded and run, words other people wrote)
or a shell command that deletes offers no Always choice: only Allow once and
Deny (`always: none`), whatever Claude Code suggests. Bash marks: `rm` however
it is written (also after the shell's `do`, `then`, `if`…), `find -delete`,
git's force push, hard reset and forced clean, and output sent over a file
(`>`, `>|`, `&>`, `2>`, also inside a quoted `$( )` or backticks; not `>>`,
`2>&1` or `/dev/…`) are `destructive`; curl,
wget, ssh, scp, rsync to a host, nc and git clone get `network`, and code
piped from the internet to a shell or an interpreter (through `env`, `sudo`
and the like too) gets `network` "Runs code downloaded from the internet.".
A Monitor that runs a command is asked about as `Bash` is ("Watch tail -f
deploy.log in acme-web"), with the same marks and the same Always choices; one
that opens a WebSocket is asked about by its address, with `network`. What
else the Monitor was given is in the details' `input`.
An MCP tool whose name starts with a read verb (`read_comment`,
`get_release`) does not count words such as comment or release as writes.
Every text the card shows from the tool's input or the terminal (and every
notice) has no control, bidi or other invisible character
(Default_Ignorable_Code_Point); inside or outside the project is
decided on resolved paths (a path that cannot be resolved is outside); the
whole object stays within 12 KiB. The generic question has the same labels,
so any app can answer; the object is also merged into the transcript card.
Words typed as the answer choose an option only when they are its label (any
case); other words deny, as the note. A deny goes back with the person's
note and `interrupt: false`; Stop while the card waits denies with an
interrupt.

The worker reports how the answer reached Claude Code with
`harness::ask::relay`: `applying`, then `applied`, or `failed` with the
`claude attach` command when it could answer neither through the hook nor in
the terminal (`claude-code::permissions::retry-relay` tries again, on that
same dialog only). The terminal answer goes only to the dialog that raised
the card (shown when the answer came), compared whole (an option row's
selection marker aside); with none seen then (as after a restart of the worker),
the relay says what the terminal shows, and a dialog still on the screen gets a
card of its own. The dialog of a command, a file or a fetch is known by what it shows, so
one of another call's (a sub-agent's) is never taken for the card's. A failed
relay that an earlier worker left is closed when the worker starts. When it is an
Always for the project, the worker writes the rule into
`.claude/settings.local.json` itself (the terminal's "Yes" allows once). A
dialog that closes with no outcome on the screen is `closed_in_terminal`; a
failed relay whose dialog went with a Stop is withdrawn `turn_stopped`. An
answer given in Claude Code's terminal instead withdraws the card
(`answered_in_terminal`). So does the call's result in the transcript: a call
Claude Code refused by itself (its safety check waits two minutes, also with
permissions skipped) is `hook_gone`. A dialog Claude Code waits on with no card gets one
after 3 s, also while other calls' cards wait, when it is surely about none of
them. A card that opens while another waits goes to that one's Chat turn. When it is a plain list of up to six options (the question about
resuming an old session, a project's MCP server, a permission with no hook), the card is a question
(`cc_q_term_`) with those options, and the worker chooses the person's in the
terminal. The turn that asked ends when the card opens, as for any card (the
apps send the answer as the next message); what it still had to type is saved
with the conversation and typed after the answer, across a restart of the
worker too. A message sent beside the card that names none of its options
waits behind it as well, and the card opens again below that message. Stop
drops the messages that wait, and the Chat says so. Any other dialog, or one whose option could not be chosen, gets a
`cc_term_` card ("Done", "Stop the turn"; Stop presses Escape only on that
same dialog, drawn whole). Both are withdrawn (`answered_in_terminal`) when
two looks in a row, a second apart, find the dialog closed or another in its
place. A dialog reads from its frame down (the blinking "● Calling …" above
it is no part of it), and a hint Claude Code draws in place of its footer
("ctrl+d again to cancel") closes nothing. Notices about a card carry
`data.question_id`.

Conversation rules live in Claude Code's session only, so the worker keeps a
ledger per conversation (`<state_dir>/rules/<sha256(session_id)>.json`, each rule with
the tool it was allowed for): after a restart, a resume or a copy, a request
from the same tool whose suggestions are exactly a ledger rule's entries is
allowed again at once, with no card ("Allow all edits": an edit by any edit
tool inside the folders it was approved in, even with no suggestions). `claude-code::permissions::list` answers the
conversation's rules in four groups (this conversation, this project's
`settings.local.json`, the team's `.claude/settings.json`, the global
`settings.json`); `::remove` edits `settings.local.json` atomically (through a
link to its target, synced; serde_json writes its keys sorted), or marks a
conversation rule `removing` (from the moment the remove is asked: it is
never armed again), undoes it with every allow (a mode once) and restarts the
session at its next idle point (never while Claude Code is busy: see
"Never while Claude Code is busy" below), keeping it until Claude Code is
known not to hold it. Claude Code 2.1.348 never restores a session rule on a
resume, but it does restore the mode the session last ran in: its daemon
saves a mode changed while it runs as `--permission-mode` among the flags
it resumes it with, and once the daemon forgot it, the transcript gives it
back. So after a removed rule that set a mode (accept edits), the next start
has the daemon forget the session (`claude rm`, as `bg::rm_safely` allows;
else a copy) and passes `--permission-mode` with the mode the remaining
rules give, as the rules screen shows it: another conversation rule's mode,
else the folder's or the account's `defaultMode` (`default` is passed as
`manual`), else `auto`. Nothing is added beside a `--permission-mode` in
`harness.claude_args`, a `bypassPermissions` default, or the skip flag
(Claude Code then runs in bypass, and the rules screen says so). Until then
the PreToolUse gate every tool call passes (`hook --gate`) answers
`permissionDecision: "ask"` for a call the removed rule would still allow
(for a removed "accept edits", every edit and every shell command: the mode
also approves common file commands; a removed `Bash` rule counts for a
Monitor's command too), so Claude Code asks again; any other
call gets an empty answer (about 1.5 ms with the release build). While the
worker does not answer within 3 s (a restart), or does not know the Claude
session, the gate asks the same from the removed rules the worker keeps
beside its socket (`hook.removing.json`); a remove fails until that file
holds the rule (a file the worker cannot read is left as it is), and
removing again retries it.

A folder Claude Code does not trust yet opens a trust card (v2: what the
folder sets up, a fresh clone, outside your projects). The MCP server names
it lists are clipped (64 characters each, about 600 in all, then "and N
more"), and they, the clone's remote and the folder's display name are
sanitized like any card text; "outside your projects" compares resolved
folders (`..` and symbolic links), a folder that cannot be resolved being
outside.

Background sessions start in Claude Code's auto mode, whose classifier does
not run on an API key: actions are refused there with no PermissionRequest.
Pick Manual in the chat, or set `claude_args: ["--permission-mode", "manual"]`
for every chat, to get cards; turn on Skip permission prompts (below) to be
asked nothing.

**The mode picked in the chat.** Where a person picked a permission mode in the
chat (approval-gate keeps it), the turn names it: Full is the skip flag (below),
and for Manual and Auto the turn says `skip_permissions { on: false, source:
"chat", mode }`, with which Claude Code starts with `--permission-mode default`
or `--permission-mode auto`.

- A stricter `defaultMode` in a settings file (the folder's
  `.claude/settings.local.json`, `.claude/settings.json`, then the account's)
  stays: Auto doesn't lift `default`, `plan`, `dontAsk` or `acceptEdits` there,
  and Manual doesn't lift `plan` or `dontAsk`. `--settings` in `claude_args`
  isn't read for this.
- A `--permission-mode` or the skip flag in `claude_args` wins, and nothing is
  added beside it. A sub-agent's conversation and one with limits (below) keep
  theirs, and so does one that came here from another agent, which goes by
  [a rule of its own](#a-conversation-that-was-handed-over).
- "Allow all edits" on a card still counts: Claude Code starts in the picked
  mode, not in the rule's, and the worker allows an edit inside the rule's
  folders with no card, as after any restart. Remove the rule to be asked again.
- Another pick restarts Claude Code once, at its next idle turn, as another skip
  setting does (below). **Until then the running Claude Code goes on in the
  mode it has, also when the new one is stricter**: a pick in the middle of a
  turn doesn't reach that turn, nor what is sent into it. Stop the turn to end
  it at once. A restart ends its background shells and monitors.
- The conversation remembers the mode its Claude Code started with
  (`launch.mode` in `sessions.json`). A turn that names none (nobody picked one,
  approval-gate didn't answer, an older harness) restarts nothing for it, and a
  start for another reason keeps it.
- When the harness can't tell the mode (`source: "unresolved"`) and there is none
  to keep, a Claude Code that has to start asks, with `--permission-mode default`.
  The next turn that can tell restarts it in the right one. One that runs already
  goes on as it is.

### Where it compacts by itself

Every turn says where Claude Code compacts the conversation by itself
(`auto_compact { tokens, default? }`, resolved by the harness from iii's
Auto-compact setting). It goes into the settings file the conversation has for
itself; nobody's own files change.

- A size chosen in iii, or the model's limit (`tokens: null`), is
  `CLAUDE_CODE_AUTO_COMPACT_WINDOW`, which goes before the person's settings. Under
  100,000 Claude Code takes 100,000. A changed one, or one taken back, restarts an
  idle Claude Code with the next message; a busy one keeps going, and takes it later.
  So does a session from before each conversation had its own settings file.
- `default: true` is 400,000 for the models with a 1M window, as `modelSettings`,
  and only when the person's settings (their own, or the folder's) name no size.
  Claude Code picks that itself since 2.1.334, but keeps 1M where it can't read
  its feature flags. It applies from the next start.

The Chat's meter shows that size. Claude Code compacts a little before it, to keep
room for the summary, and not at all where its auto-compact is switched off
(`autoCompactEnabled: false`). A turn without the key (an older harness) leaves it
to Claude Code.

### Skipping permission prompts

The Chat can run Claude Code with `--dangerously-skip-permissions`, as many
people run it in a terminal: it edits files, runs commands and uses tools
without asking (claude-code-skip-permissions). The harness worker resolves
the setting for each turn (the permission mode picked in the chat: Full skips,
Manual and Auto ask; where nobody picked one, the conversation's project when it
is set to Skip or Ask, else the global switch on the Claude Code screen) and
names it in the turn, `skip_permissions {on, source, mode?}`.

**The rule.** Every start the worker builds with flags takes the bypass
flag only from what is configured now (the turn's explicit Chat setting,
`on: true`, or `harness.claude_args`), never from an earlier start's record
or a transcript. A plain resume, where the daemon still holds the session
(`--bg --resume` with no flag), keeps the options the daemon saved, the
flag included, as in 0.9.1. Consent comes only from the Chat's setting: for
`on: true` the worker accepts Claude Code's Bypass Permissions warning
(below), never for `claude_args` alone nor for a turn without the key. A
turn without the key (an older harness, or a prompt typed in Claude Code's
terminal that runs again after a sign-in error) asks nothing: a start with
flags (another folder, model or effort, or a session its daemon no longer
lists or forgot) passes the bypass flag only when `claude_args` hold it,
and records what it started with, so the next turn that says `on: true`
restarts Claude Code once, at an idle moment.

- **The flag.** A conversation whose turn says `on: true` starts Claude Code
  with `--dangerously-skip-permissions` after `--settings <file>` and
  `harness.claude_args`. `claude_args` that hold the flag keep it whatever
  the turn says, and it is never there twice. An iii agent's sub-agent never
  gets it (below).
- **A running conversation switches at its next idle turn.** Claude Code
  takes the flag only when it starts, so the conversation remembers what its
  Claude Code started with (`launch.skip_permissions` in `sessions.json`). A
  turn that types into Claude Code and wants the other value restarts it
  while it is idle: the background session stops, its folder's daemon
  forgets it (`claude rm`), and the same conversation continues with the new
  flags under the same Claude session id (a daemon that still knew it would
  start a copy under another id). A turn that only follows what already
  runs (a card's answer, a prompt typed in the terminal) starts nothing.
  Once a daemon forgot the session (for such a restart, or a move to
  another account's folder), the conversation's record says so (its
  `launch.version` is 0, which every provider since the Chat harness reads
  as a start that no longer fits, a provider rolled back to included)
  until Claude Code starts again: when that start does
  not happen (a Stop, a restart on its sign-in that held), the next one
  passes every flag, even for a turn that asks what the old start
  recorded, since no daemon keeps those options any more (resumed with no
  flag, Claude Code would run without the worker's settings). So does a
  session its daemon no longer lists at all (the person ran `claude rm`,
  or the daemon lost it), as the launch's lookup reads it: the one
  `claude agents --json --all` that already says whether the session runs
  (no other call, no other wait). A row about it that lookup cannot read
  says nothing: a session whose start fits resumes with no flag, as in
  0.9.1, and a lookup that fails fails the turn, as in 0.9.1. A restart on its sign-in reads it too, from its
  one listing (with ended sessions, within its wait): a row there that
  may be the session's, of a running process, that cannot be read holds
  the restart, as before; an unreadable row of one that ended holds
  nothing. A row of another session (another id) never makes the listing
  unreadable.
- **Never while Claude Code is busy.** No restart (for this setting, an
  account move, a model or an effort) happens while Claude Code works on a
  turn (`claude agents` lists it `busy`), waits on the person (a permission,
  a dialog: `waiting`, or something in `waitingFor`), or while one of its
  sub-agents (Agent tool) still runs: the message goes to the
  running session as it is, the Chat shows once "Claude Code is still
  working in the background; the new settings apply when it finishes.", and
  the restart waits for a turn that finds it idle. A sub-agent counts while
  it shows life: one whose transcript was not written for 10 minutes no
  longer holds it (logged). A daemon that cannot be asked counts as busy
  (logged as a warning). A reply that ended with a question in its text
  does not hold it: Claude Code 2.1.348 marks that job `blocked`, idle and
  waiting on nothing, and the next message is the person's answer. Only a
  running row counts: an ended one keeps its job's last state with no pid.
  An interactive `claude` open in the same folder (listed with no `id`)
  changes nothing.
  Its background shells and monitors may run for ever, so they do not hold
  it (a sub-agent that runs beside them does: the job's
  `jobs/<id>/state.json` lists a `local_agent`), nor the restart that drops removed permission rules: they end with the
  restart (the worker logs it). A stop that fails leaves the session as it
  is too: no copy starts beside a session that may still run, the message
  goes to it, and a later idle turn restarts it.
- **`claude rm` never deletes a worktree.** `claude rm` also deletes the git
  worktree a session entered with Claude Code's EnterWorktree tool (Claude
  Code 2.1.348 records it in the session's job as `worktreePath`, and
  `claude stop` then says "run 'claude rm <id>' to remove the worktree and
  session") when that worktree holds no uncommitted or unpushed work; a
  worktree made by `claude --worktree` stays. So the worker forgets a
  session only once the daemon lists it ended (`claude agents --all`), in a
  row it can read that names the conversation's own folder, where it was
  last seen running too; with a job record (`<folder>/jobs/<id>/state.json`)
  it can read, that names that folder and no worktree; and with a
  transcript it can read to the end, whose `worktree-state` entries leave
  it in no worktree. Anything unknown (a session not listed, a row or a
  record without its folder, a record or a transcript missing or not
  readable, a line that is not UTF-8) leaves it as it is, logged as a
  warning: a restart then continues the conversation as a copy, under a new
  id, as for another model. The same holds for every `claude rm` the worker
  runs (a move to another account's folder, a deleted conversation, a
  session started but never named).
- **Claude Code's warning.** Claude Code 2.1.347 refuses `claude --bg
  --dangerously-skip-permissions` ("--bg with bypassPermissions requires
  accepting the disclaimer first. Run `claude --dangerously-skip-permissions`
  once interactively.") until its one-time "Bypass Permissions mode" warning
  was accepted in a terminal, which writes
  `"skipDangerousModePermissionPrompt": true` into the `settings.json` of
  Claude Code's folder. The key also counts in a project's
  `.claude/settings.local.json` (as does the older
  `bypassPermissionsModeAccepted: true` in `.claude.json`), but not in a
  `--settings` file (an interactive `claude` takes it there, `--bg` does not)
  nor in a project's shared `.claude/settings.json`. The person confirms in
  the Chat before the setting turns on, so before it starts Claude Code with
  the flag the worker sets that one key in the `settings.json` of the folder
  the conversation runs in (`~/.claude`, or its account's folder): a new key
  goes in as the object's first line, a key with another value gets `true`
  in its place, and every other byte stays as it was. A file where that
  cannot be done exactly (the key spelled with an escape, say) is left
  alone, and Claude Code then refuses the flag (below). The file is written
  through a link to its target: a `settings.json` that links into a
  dotfiles repository gets the key there, as when the person accepts the
  warning in a terminal. After that, `claude --dangerously-skip-permissions`
  no longer shows the warning for that folder. Should a session show it in
  its terminal anyway, the worker chooses "Yes, I accept" there, at most
  twice (a warning that stays fails the turn with
  `harness.skip_permissions_refused`); it never does for a flag that comes
  from `claude_args` alone.
- **Where it cannot.** As root Claude Code refuses the flag ("cannot be used
  with root/sudo privileges"), unless `IS_SANDBOX=1` (which the worker passes
  on to `claude`); with `permissions.disableBypassPermissionsMode: "disable"`
  in a settings file (managed, the folder's, or the conversation's folder's
  `.claude/settings.json` or `.claude/settings.local.json`: Claude Code
  2.1.348 reads a project's settings in that folder only, not in a parent or
  the repository's root) it ignores the flag and keeps asking. Either way the
  turn fails with `harness.skip_permissions_refused` and says why, before
  anything of the running session stops. When Claude Code refuses the flag
  as it starts (its warning not accepted, say), the session it ran before
  was stopped already: the turn fails with the same code, the conversation
  is left without a running Claude Code, and the next turn starts it again
  (without the flag once the setting is off). The message is reported
  undelivered, so a retry once the setting is off (or the project set to
  Ask) sends it. A remote managed policy that turns bypass off cannot be read
  here: Claude Code then keeps asking, with cards. A refusal of a flag that
  only `harness.claude_args` add is no `harness.skip_permissions_refused`: the
  start fails as before; for a warning never accepted it says to turn Skip
  permission prompts on (which accepts the warning for the person: the
  worker never does for `claude_args` alone) or to remove the flag from
  `claude_args`, never to run anything in a terminal.
- **The rules screen** (`claude-code::permissions::list`) reports
  `mode: "bypassPermissions"` for a conversation whose Claude Code started
  with the flag. For one started before the setting (nothing recorded), only
  what its transcript proves counts: the last mode it names (a prompt's
  `permissionMode`, or a `permission-mode` entry: the mode it runs in now)
  reads `bypassPermissions`. The worker reads that
  once, off the async runtime, before the session's next turn or rules
  screen, and saves it on the session (`launch.skip_seen`). Nothing proven,
  nothing claimed, and a turn that wants the setting on restarts such a
  session once, at an idle point.

What Claude Code still asks in bypass mode (a folder it does not trust yet, a
tool that asks every time) stays a card, as before.

### What its side chat may do

The side chat of a conversation is an iii session (chat-harnesses H34): Claude
Code never sees its calls. The harness puts each one to
`claude-code::permissions::check { session_id, tool, input, allow? }` first,
with `tool` one of `Bash`, `Read`, `Grep`, `Glob`, `Edit` and `WebFetch` and
`allow` the rules the person gave that side chat. A command comes as the words
that will run (`argv`), never as a line. The answer is `{ decision: allow | deny
| ask, reads, reason?, card?, rule?, leaves_out?, runs? }`. When there is a
`runs`, those words run in place of the command's own, or nothing does: they are
what was judged.

It reads the rules of the conversation, the folder (`.claude/settings.json`,
and `settings.local.json` at the root of the repository), the account's folder
and the organization's managed settings, and the mode: what the rules screen
shows or the mode of the transcript's last prompt, whichever is stricter. Then:

- a deny rule refuses, an ask rule asks, also for a command that another one runs
  (`env`, `xargs`, `sh -c`, `find -exec`);
- a deny rule on a file holds for every way to read or change it: a command that
  names it, has it in an option, goes through its folder, or asks git for it. A
  `Grep` over its folder gets it in `leaves_out`, and `grep -r`, `rg`, `diff -r`
  and git's comparisons get options that leave it out, in `runs`. When a program
  this does not know could reach one, it asks, also in `bypassPermissions`;
- a deny or ask rule on `Grep` or `Glob` holds for what searches files and what
  lists them. A command that does the same is then no read that needs no rule: a
  rule on `Bash`, the mode or the person decides;
- a command runs when a rule allows it, and what it runs, or when it only reads, in
  the conversation's folders. What only reads is a short list, with the options
  of each that are known (`src/cli/check/reads.rs`). What cannot be told from
  the words asks, and so do more than 500 words or 32 KB of them;
- a read runs nothing that a file names. Git runs without its hooks, `fsmonitor`,
  pager, external diff, `textconv`, signature programs and index refresh (the
  options are in `src/cli/check/git.rs`), `rg` without its configuration file.
  Git has no option against a `clean` or `process` filter, nor against what the
  settings of a repository inside this one say: `git status`, `diff`, `blame` and
  `ls-files` ask there. Git LFS's own filter is let run;
- a refusal knows a file by every name a Mac's disk has for it: in other letters
  (`cat .ENV`, `SECRETS/x`, an accent written either way) and through
  `/System/Volumes/Data`. By `/.vol`, `/.nofollow` or `/.resolve`, which do not
  say which file they open, it asks. It is so on every system; a rule that
  allows is for the very name;
- what goes through `/proc` asks, in every mode and whatever the rules allow, and
  so does what goes through `/dev`, but for `null`, `zero`, `full`, `random`,
  `urandom` and `shm`: a path in the arguments or in the words of a command, the
  folder it runs in, a link on the way, and a search of the whole of `/`.
  `/proc/self/cwd` and `/dev/fd` are others to the command than to the worker that
  judges it, and `/proc/<pid>` tells of another process. A refusal stays one;
- the folder of `core.hooksPath` is as protected as `.git`;
- an edit of a whole folder asks, or is refused when something in it may not be
  changed;
- `acceptEdits` and `auto` allow edits in the folders. `auto`'s classifier
  cannot be asked from outside: what it would judge asks;
- `plan` refuses edits, `dontAsk` refuses what would ask, and
  `bypassPermissions` runs all but deny rules, ask rules and the removal of a
  critical path;
- a write to a protected path (`.git`, `.claude`, shell start-up files), a tool
  with a `PreToolUse` or `PermissionRequest` hook, a settings file that cannot
  be read, and permission flags in `harness.claude_args` ask.

It is stricter than Claude Code where the two may differ: it asks once too
often rather than allow what the conversation could not do.

### A sub-agent's conversation

An iii agent can start a `claude-code` conversation as its sub-agent
(`harness::spawn` with `harness: "claude-code"`, chat-harnesses H32): its
turns come with `parent_session_id`, and the conversation stays delegated from
its first turn on (`delegated` in `sessions.json`). It never runs with more
permission than the person's own conversations:

- `--dangerously-skip-permissions`, `--allow-dangerously-skip-permissions`
  and a `bypassPermissions` mode, in `claude_args` or as the settings'
  `permissions.defaultMode` (the folder's `.claude/settings.local.json`,
  `.claude/settings.json`, then the account's), become
  `--permission-mode default`; any other mode stays. The Chat's Skip
  permission prompts never applies to it, whatever its turns say.
- Its settings file (`claude-settings/<session id>.json` in `state_dir`) is the
  one of any conversation plus `permissions.disableBypassPermissionsMode:
  "disable"`, and the rules screen never shows it in bypass. `--settings` and
  `--setting-sources` in `claude_args` are dropped for it.
- Its permission questions are the same Chat cards, answered by the person
  only: a turn for it is refused while a card waits (the agent's message
  would answer the card), and so is a delegated turn for a conversation the
  person already started, before anything of the conversation changes.
- What is typed into it is a message: a turn whose text starts with a
  character Claude Code reads as a command, behind one nobody sees or not (`!`
  runs a shell command with no permission question, `/` a command or skill,
  `&` a background task, `#` a memory entry before 2.0.70), or that holds a
  control character (the terminal reads it as a key), is refused, and a message that reaches the
  terminal anyway (a retry's) fails the turn instead of being typed. A
  person who needs one of those types it in the terminal.
- It starts only in the folder the harness checked: the harness passes it
  with its links resolved, and a folder that no longer resolves to itself (a
  link put on the way since) fails the start.

The description declares `capabilities.delegation: true` for this: the
harness starts a sub-agent only in a harness that declares it (and
`permissions`), so an older worker is never handed one.

### A conversation that was handed over

The harness marks each turn of a conversation that came here from another agent
with `follow_chat_mode: true`; it goes by the chat's permission mode in
approval-gate (Manual, Auto, Full) from its first such turn on (`follows` in
`sessions.json`; a turn it can't be kept for is not taken). There:

- Claude Code always runs in its mode `default` and can't go to bypass, whatever
  `claude_args`, a settings file or the Chat's Skip permission prompts ask for: on
  the first turn, after every restart, and for what is typed in the terminal. One
  that began before restarts at the next message that finds it idle, and gets no
  message until then.
- What it asks about is a card on Manual, on Auto, and when nobody can say the
  mode. On Full it runs with no card. The mode is read at each question, so a
  change counts at once, and restarts nothing.
- Still a card on Full: a plan, and everything in a project whose permission
  prompts are set to Ask. With the worker's hooks off, everything is.
- It omits the following flags from `claude_args`, including on Full. `--allowedTools`, `--add-dir`, `--agent`, `--agents` and `--plugin-dir`.
  So a plugin or an agent you name there is missing in such a chat. What only takes
  tools away, such as `--disallowedTools`, stays.

Claude Code's own settings go on counting there as everywhere, yours and the
project's: rules, agents and hooks. You can change the mode in the terminal.

### A conversation with limits

The person's client may say which iii functions an agent runs by itself in a
conversation and which it asks about (`options.functions` with `ask`,
chat-harnesses Part 9). The harness keeps those lists and marks each turn with
`limited: true`; the conversation stays limited from its first such turn on
(`limited` in `sessions.json`), and an older harness never sends it. There:

- Claude Code runs with `--permission-mode default`, whatever mode or skip
  flag `claude_args`, a settings file or the Chat's Skip permission prompts
  ask for, and with the settings of a sub-agent's conversation (above). A
  command or a file change your Claude Code rules don't allow is a card.
- Before a `Bash` or `Monitor` command runs, the PreToolUse gate asks
  `harness::limits::check`: a command that calls iii is allowed, asked about
  or refused as the lists say of the function it names; any other is left to
  Claude Code's rules. The gate's ask comes before an allow rule of yours,
  `--allowedTools` and the skip flag, and its allow does not lift a deny or ask
  rule (tried on 2.1.358).
- No answer from the harness in 2 s, or from the worker in 3 s: Claude Code
  asks about the command. So it does when the worker that answers has lost
  that the conversation is limited, or is a second one that never knew it. A
  tool call the gate can't read is refused. A gate that cannot even run
  refuses it too, since the worker writes `onFailure: "block"` on that hook
  for Claude Code 2.1.295 or later; an older one goes on by its own rules.
  `disableAllHooks` in your settings does not turn the gate off there; a
  managed policy that turns hooks off does.
- The card of a command that calls iii has no Claude Code "always": the gate
  would ask all the same. It has "Always allow this here", which the harness
  keeps for the conversation (`harness::limits::always`), where one of iii's
  own cards would.
- A conversation that ran before it had limits restarts for them, under the
  same Claude session id. While Claude Code is busy with what began before, the
  turn fails and says so: the message does not go to it. It fails too with the
  worker's hooks off, when `claude --version` doesn't say which version runs,
  and when Claude Code can't be told the engine's address (`harness.iii_cli:
  false`, or an address with credentials in it): its `iii` would follow a
  `worker-compose.yaml` of the folder.
- The harness says which messages a person wrote (`person`). Any other one, a
  notification's or another agent's, is typed as a message and nothing else:
  one that Claude Code would read as a command (`!ls`, `/login`) is refused
  with the reason, and one that comes while a card is open waits behind it,
  since typed it could answer it.

The description declares `capabilities.limits: true` while the hooks are on.
What this does not hold: what a script, a program with an iii SDK or an alias
calls, when your Claude Code rules allow the command, and what your MCP servers
do.

### Messages from other sessions

Claude Code sessions of the same computer can write to each other
(`SendMessage`). When the two have different permission modes, Claude Code
holds the message and asks in the receiver's terminal, "Held message from
another session". The worker asks in the Chat instead, on a `cc_msg_` card
whose request carries `held_message` (held-messages contract §1): who sent
it, the text, and Deliver, Always deliver in this conversation, Always deliver
in every conversation, Decline.

- **The sender** is the session whose `sessions/<pid>.json`, in any Claude
  Code folder the worker knows, names the process Claude Code verified, its
  socket and its start time. It gets its iii conversation's title and link
  when the daemon's own list (`daemon/roster.json`) names that process for
  the conversation (`replPid`): any process of the same user can write a
  session file, and `claude agents` repeats what it says. When the list names
  another live process, the sender is `where: unknown`. When it says neither
  (the list is not there or cannot be read, or the session was stopped and
  goes on in a terminal), the sender is a session of this computer, by the
  name Claude Code gives it and with no conversation. Any other sender is
  `where: unknown` too (its process ended, it is not of this computer, or two
  processes say they are the same session), and "in this conversation" is not
  offered for it.
- **The text** is whole (`complete`) when the dialog draws all of it, or when
  exactly one text the sender sent within 2 seconds of the hold has the
  dialog's characters, lines and start of each line. Else the card has the
  dialog's own lines.
- **Hidden characters** (zero-width, bidi controls, tags, control characters)
  are marked where they are, `⟦3 hidden characters⟧`, on the card and in the
  conversation, and counted in `hidden_chars`: Claude reads them and nobody
  sees them. An emoji's own joiners and selectors, the tags of the three flags
  that have them, and the joiners of the scripts that use them stay. When only
  the dialog's own lines are known, what it left out cannot be counted.
- **The answer** is given in the dialog, each key from a screen that shows
  that message whole, and is `applied` once the transcript says what became
  of it: `delivered`, `declined`, or `dropped` when Claude Code dropped a
  message the person let through (it repeats the one before it, or too many
  came at once). An answer that could not be given is `failed`, and Try again
  gives it (`claude-code::permissions::retry-relay`), never pressing Enter
  twice. How it went is kept until the harness has it, over a restart too:
  Try again then sends that, and presses nothing. It says "Always deliver"
  only where that stands, and "Deliver" of a message that was only delivered.
  A dialog answered in the
  terminal, or out of time (`expired`), withdraws the card.
- **Claude goes on** while the card waits, and so does its turn. A Stop
  meanwhile leaves the message: Escape would decline it. Claude is stopped at
  its next tool call instead, by the PreToolUse gate, or as soon as the message
  is answered. The Stop is for the turn of Claude Code's own that ran then,
  known by the `prompt_id` its hooks carry: the next prompt it reads, the
  delivered message included, is not stopped. It is owed until Escape is
  pressed, over a restart too; while the worker is down nothing refuses a call.
  A message the person sends waits until the card is answered, and the card
  opens again below it. It answers the card only when all it says is
  `Message: ` and a choice, as `Message: Decline`: a bare "Decline" is a
  message for Claude.
- **What Claude read** is in the conversation: one entry per message, held
  first or not, with `origin.peer_message` (who sent it, and `how`: `person`,
  `rule`, `setting` or `direct`), once across restarts. A sub-agent's report
  to the main agent is none. An entry the Chat did not take goes again, and
  those of later messages wait behind it: for as long as the Chat is out of
  reach, and for 100 rounds where it answers with an error.
- **What Claude sent** with `SendMessage` to another conversation here says to
  which: the call's result has `details.recipient` (`session_id`, and its title
  as `name`), by the checks a sender goes through. It is the session that has
  the socket the call names, or the only one of the same Claude Code folder
  that had the name by then, when it ran by then and Claude Code's answer says
  that the message went there. In every other case the result has no
  `recipient`: among them a sub-agent, a Claude Code that is no conversation
  here, two of one name (also when the call tells them apart, as
  `Release checklist [3c]`), a process that ended since, an answer read after a
  restart of the worker, and a look that took more than a second. It does not
  say that the message was read: the other session may hold it, and its person
  decline it.
- **"In this conversation"** is a rule of the conversation's ledger, of kind
  `peer_messages`: it delivers what a session found on this computer sends,
  with no card. `claude-code::permissions::remove` drops it at once.
- **"In every conversation"** is Claude Code's own setting,
  `crossSessionInbound: "accept"`, which `claude-code::inbox::get` and `::set`
  (internal) read and write in the user settings of every Claude Code folder
  the worker knows. When the accounts cannot be listed, or a file cannot be
  read, both fail. On is written in every file or in none; off takes out every
  `accept` it can, only those, and fails when a file may still have one, or
  when the worker cannot save that no earlier answer turns it on again.
  `always` is false and `value` is `accept` where some accept and some do not.
  No other byte of a file changes; a link is written at its target. Open
  sessions take the setting within about a second, and turning it on releases
  what they hold. It is left out of a card where a stricter setting (the
  project's, `--settings` in `harness.claude_args`) would override it, and
  `locked` where managed settings decide.
- **What is kept for later messages** (that rule, that setting) is written once
  for an answer. A restart or Try again only delivers the message: what the
  person took back since stays so.
- **The deadline.** Claude Code drops a held message nobody answers in 5
  minutes. The sessions the worker starts wait 24 hours: each start writes
  `CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS` in the conversation's settings file
  (the worker's own environment may set another value). Where the person's or
  the managed settings choose one, it is theirs: the same value for that
  variable in `env` (an empty one would win over it), and empty for
  `dialogExpiry` (`60s`, `5m`, `10m`, `never`). Claude Code reads neither from
  a project's settings. 0 or less waits for good. The card says when a message
  expires, except for the worker's 24 hours and what waits for good. A session
  that still starts on the settings file all shared before waits Claude Code's 5
  minutes. The same deadline is that of Claude Code's other dialogs of this
  kind, as the one that asks to go on with usage credits: it waits longer too.

A dialog that cannot be read whole gets the terminal card of any other
dialog.

### What only the terminal could answer

Nobody should have to open Claude Code's terminal. Each time it waits on the
person outside its hooks, the worker writes one record to
`terminal-needs.jsonl` in its folder (`harness.state_dir`; readable by its
owner only, the newest kept, up to 1 MiB): what Claude Code showed, its version, and
how it ended. `answer_in` says whether the Chat had the options (`chat`) or
the person needed the terminal (`terminal`); the second kind is also a `WARN`
line in the log. List those to see what is left to handle:

```sh
iii call claude-code::terminal::needs --json '{"answer_in":"terminal"}'
```

### Background shells and monitors

The harness declares `capabilities.background` and registers, internal,
`claude-code::background::list`, `::read`, `::stop` and `::on-changed`, with
acp-client 0.1.9's wire (the Chat's background tray reads either). Claude
Code starts and owns the processes; the worker follows them from the
conversation's transcript, which it already mirrors, and from the `.output`
file Claude Code writes for each task on this host
(`<TMPDIR or /tmp>/claude-<uid>/<folder>/<Claude session>/tasks/<id>.output`):

- **Items.** A Bash result whose `toolUseResult` names a `backgroundTaskId`
  and `backgroundOutputPath` is a shell (`run_in_background`, or a command
  moved to the background, `backgroundedByUser`); a Monitor result
  (`{taskId, timeoutMs, persistent}`) is a monitor. Command and description
  come from the call, `tool_call_id` is its id (the Chat's `function_call`),
  `deadline_ms` a monitor's `timeoutMs`. A sub-agent's calls count too: the
  item belongs to the conversation, with the sub-agent's session as
  `transcript_session_id` and `subagent_session_id`.
- **The end.** Whichever comes first: Claude Code's `<task-notification>`
  with a `<status>` (`completed` or `failed`: `exited`, with the summary's
  exit code, else the file's), a TaskStop result (`stopped`, by `agent`), or
  the file's ending after a blank line (`[exited with code N]`; `[killed]`:
  `stopped`, by `timeout` near a monitor's deadline). `lost`: a shell whose
  file nobody writes any more, or which is gone, with no ending; a monitor
  past its deadline, or whose process is gone, with no ending.
- **Output.** The file is read every 0.5 s, 256 KiB at a time, off the
  async runtime: a shell's bytes (`read` serves them, the last 256 KiB kept
  for when the file is gone), a monitor's lines as events (the last 500, a
  `[stderr] ` line with `stderr: true`). A monitor whose file is not found
  in 2 s takes its events from the notifications (`<event>`). Only a regular
  file named `<id>.output` in a `tasks` folder is opened, never through a
  link, and never a FIFO.
- **Stop.** `stop` signals the task's own process group: `SIGTERM`, then,
  3 s later and only if the same group is still there, `SIGKILL`. A shell's
  group is the one whose leader holds that `.output` open for writing; a
  monitor's is the session leader running Claude Code's `eval '<command>'`
  with the conversation's `CLAUDE_CODE_SESSION_ID`, not writing a task's
  `.output` (two such, no stop). It
  never signals the worker's own group, nor anything else. The answer comes
  at once, `{id, state: "stopping", via: "signal"}` (`pending` while one is
  on its way); the item reads `stopped`, by `user`, once the group is gone,
  or `running` again with `stop_error` when nothing could be found or
  stopped. Claude Code then hands its model the task's notification,
  which reads as a failure ("failed with exit code 144"), and, if idle,
  runs a short turn about it, as it does for any task that ends. The
  worker's UserPromptSubmit hook, which Claude Code runs for that
  notification too (idle or between two steps of a turn), adds a note for
  the model (`additionalContext`, never shown): the person stopped that
  task from the Chat, it did not fail, and it is not to be started again
  unless the person asks. The Chat's line for that turn reads
  `Background command "<description>" was stopped from the Chat.` No
  `claude` command stops one task (Claude Code's own stop is a key in its
  task dialog), and a message asking the model to call TaskStop would cost
  a model step and wait for the turn.
- **Notices.** `on-changed` (observable, only this worker calls it) carries
  the item, `session_id` (the conversation), `change` (`added`, `output`,
  `events`, `state`) and `now_ms`, and a monitor's new events; output and
  events at most 4 times a second per item. `rev` goes up on every change
  and never back, a restart included.
- **Restarts.** Items are saved with their conversation in `sessions.json`
  (what runs, then the 50 newest ended): a restarted worker follows them on
  from their files, reads a monitor's events again with the same `seq`s, and
  reads in the part of the transcript it skips what started or ended
  meanwhile; it then sends a `state` notice for each item that changed.

### Accounts

With the tmux worker holding the Claude Code accounts, a `claude-code`
conversation runs on the account the Chat chose for it, as iii's own turns
do: the conversation's account, else its project's pinned account, else the
global one. The harness worker resolves it for each turn and names it in the
turn (`account {id, source}`), and Claude Code runs signed in as that
account:

- **Another account than the global one** runs in that account's folder,
  the one tmux keeps its sign-in in (`tmux::accounts::list`'s `dir`):
  every `claude` the harness runs for the conversation gets
  `CLAUDE_CONFIG_DIR=<dir>`. Its transcript, `/status`, `/usage`, the
  claude.ai connectors (Claude Design among them) and every request Claude
  Code makes are that account's.
- **The global account**, a pin to the account that is global now, or no
  account at all runs in `~/.claude` (or `harness.config_dir`), as Claude
  Code does in a terminal, and follows the global account when it moves.

The folder is decided again at each turn that types into Claude Code. When
it changed (another account picked, the project's pin changed, or a switch
of the global account moved the sign-ins), the background session, if idle,
ends and the same conversation goes on in the new folder: its transcript is
copied there unless the account shares its conversations with `~/.claude`,
and the Claude session id stays the same. Nothing either folder had is lost:
a copy there that holds the whole conversation and more (it went on there)
is the one it goes on from, and one that went another way is kept beside it
as `<id>.jsonl.diverged-<time>`. A step that fails (the old session still
running, a copy that cannot be written) fails the turn and leaves the
conversation where it was, to move at the next one.

Claude Code is never stopped while it is at work in the session: an answer
under way, sub-agents that run, or a question or a permission waiting on the
person (harness-hub D392). Neither a move nor another model or effort
restarts it then. The message goes to the running session as it is, and the
restart waits for a turn that finds it idle. Background commands and
monitors alone never hold it: they end with the restart, and its notice
names them. Claude Code 2.1.353 lists a session with only those left as
`busy`; the worker reads the status its process records in
`<folder>/sessions/<pid>.json` (`shell`) to tell the two apart, and a record
that is missing, cannot be read or names another session counts as at work.
A `shell` session is at work while its job (`<folder>/jobs/<id>/state.json`)
lists a sub-agent (`local_agent` in `inFlight.kinds`), and also when that
file is missing, cannot be read or lists no `inFlight.kinds`: only a job that
says no sub-agent runs lets it move.

A move that waits says so once in the Chat, naming the account it runs on,
the one it goes to, and what holds it: "Still on Work: it moves to Personal
when 1 sub-agent finishes." (or "when you answer what Claude Code asks",
"when its answer ends"). Another choice while it waits says it again; a
choice back to the account it runs on says "Stays on Work." and nothing
restarts. Done, the move says "Now on Personal." and what ended with it:
"Ended with the move: 1 background command (Wait for the review)." Claude
Code tells the model itself, as it resumes, which commands did not finish.

The conversation's metadata names the account its Claude Code runs on
(`account_in_use`, harness-hub D390): an account id, or `global` for
`~/.claude`. The worker writes it with `session::patch-meta` (`touch:
false`, so the Chat's list keeps its order) each time Claude Code starts,
moves or starts again, and when it sees Claude Code running for a
conversation that has none yet (one from before this field, at the worker's
start or the next turn). A write that fails (an older session-manager
without `session::patch-meta`, one that is away) is tried again, later and
later, up to every 10 minutes, and kept in the worker's state across
restarts. Nothing is written for a sub-agent, nor for a conversation that
runs in a `harness.config_dir` of its own whose folder no account owns.
tmux that cannot name a folder's account keeps the last value written, and
is asked again a few times while Claude Code stays in that folder. A lookup
that ends after a later start of Claude Code, or a move, writes nothing: the
later one's account stays.

"Switch now" (harness-hub D393, `claude-code::accounts::switch-now`, which
the harness calls; internal, denied to agents) moves a conversation at once.
It checks the target account first, again once an earlier "Switch now"
of the conversation is done, and again right before it stops anything
(after a launch under way): tmux lists it (`unknown_target`), it is
signed in (`not_signed_in`), and no switch of the global account or sign-in
of it is under way (`busy`, retry). Right before the stop, Claude Code's
daemon must answer and say whether it runs the session (else `failed`,
retry, nothing stopped). The account chosen is written to the worker's
state before anything stops (a write that fails stops nothing: `failed`,
retry). Then it stops, in order, the answer
under way (as the person's Stop does), the sub-agents (with Claude Code's
own stop of background agents, ctrl+x ctrl+k twice: stopped only with
Claude Code, they start again by themselves at the resume), and Claude Code
with its background commands; it starts Claude Code on the account, idle,
and answers `{state: moved | unchanged, account, stopped: {answer,
sub_agents, commands}}`; `moved` only when Claude Code runs on the account
then, and `unchanged` only when it runs there already (stopped there, it
starts there, idle), or when this worker never ran the conversation: then
nothing starts, and its first message starts Claude Code on the account, so
`unchanged` alone does not say Claude Code runs there. Two at once make one move. A sub-agent that does not
say it stopped (within a few seconds of the keys, or a terminal that does
not open) stops nothing more: Claude Code is not stopped, the conversation
stays on its account (`failed`, retry), and the answer says what stopped. A
message to the conversation that comes during the stop starts Claude Code
itself: `moved` once it runs on the account, else `busy` (retry). A start that keeps Claude Code where it
was (still at work there: its stop did not take) answers `busy` (retry)
and says the move waits for it. A stop that fails leaves the conversation
on its account (`failed`, retry), and says what it stopped before. A start
that fails answers `failed`: the conversation is on the account, Claude
Code stopped, and the next message (or "Switch now" again) starts it there;
one that fails because the account was signed out meanwhile answers
`not_signed_in`, and the conversation stays on the account it ran on (its
next message moves it back there first). A worker that restarts between the
stop and the start finishes the start when it starts, and again after a
restart during that start. While a switch runs, only what its stop causes opens no Chat
turn: the end of the sub-agents and commands it stops (also when Claude
Code tells it after the switch, for up to 30 s), and Claude Code's output
once the stop typed into it (Escape, its stop of sub-agents). Anything else
that has Claude Code go on by itself (a command that ends by itself, a
question, output when the stop typed nothing) is kept, every reason, and
opens one Chat turn once the switch is done.
`claude-code::accounts::stop-holders {account, conversations}` (D394, for
`set_default {now}`) stops only what holds a switch of the global account
(their answer and sub-agents) in the conversations named (the ones the
person was shown) that run on that account's folder, one conversation at a
time after any "Switch now" of it; their Claude Code goes on and moves with
its next message. It answers only what said it stopped (a sub-agent still
running holds the switch still), and the later end of their background
commands, which go on, opens its Chat turn as usual.

A conversation idle on an account's folder whose sign-in moved to
`~/.claude` (the account became the global one) gets "Not logged in" from
Claude Code when a background command ends and Claude Code goes on by
itself, with no end of the turn after it. The worker ends that turn at once and has it run again in
`~/.claude` (harness-hub D396): the Chat shows no error, Claude Code there
is typed `continue` (the command's task notification alone does not start
it again), a notice says it was asked to continue what it was doing, and
nothing runs twice (the refused request never left). A restart for another
setting or a sign-in names the background commands that ended with it. The notes Claude Code writes as it resumes a session
whose commands or sub-agents its last process left ("… before the previous
session ended", after the task's quoted description) open no turn. A turn
that gets "Not logged in" again after it ran again ends then.

Claude Code keeps one background service per folder, so a conversation on
an account opens in a terminal with that folder too
(`claude-code::sessions::list` gives the command):

```bash
env CLAUDE_CONFIG_DIR=~/.local/share/iii/claude-accounts/work claude attach 1a2b3c4d
```

An account's folder keeps its own answers to the folder-trust question: a
project folder trusted in `~/.claude` asks again (as a card) the first time
a conversation on another account opens there.

The stream proxy stays as a safety net: a pinned conversation's requests to
the Messages API still carry the token tmux serves for its account (the same
account when the folder holds it), which keeps them on that account in the
moments the folder does not (a switch of the global account during a turn,
a turn that follows a prompt typed in the terminal, a `harness.config_dir` of
its own); never another account's token. An account tmux does not know, or
one signed out, fails the turn before Claude Code starts.

tmux (0.4.0 and later) does not switch the global account to an account
while one of its conversations works on that account's folder: the switch
waits for it. One that is idle stays there, and moves to `~/.claude` at its
next message.

No conversation asks for `/login`. When a turn ends on one of Claude Code's
sign-in errors ("Not logged in", "Invalid API key", a revoked OAuth token,
any `authentication_failed`, a 401 "Invalid bearer token", "Please run
/login"), or Claude Code did not even start on one (`claude --bg` answered
"Not logged in · Please run /login"), and the turn was not stopped, the
worker asks `tmux::accounts::list` anew (never a cached token, for at most
3 seconds) where the conversation's account keeps its sign-in now: a pinned
account's folder, or `~/.claude` when it is the global one; the global
account's `~/.claude` for a conversation that follows it. Signed in there,
Claude Code restarts there (moved first, as any move, when that is another
folder) and the same turn runs again, as `harness::retry` runs one, behind
one notice in the Chat, written once Claude Code restarted and naming the
account it restarted on. This covers a sign-in that moved with a switch of
the global account and a token swapped under a running Claude Code. For a
conversation that follows the global account, the restart asks tmux again
which account is global and that it is signed in (once more when tmux does
not answer in time; a conversation with no account at all follows the
global one), so a switch while the turn waited restarts it on the new
global account (or, signed out, fails the turn saying so) and never names
the old one; for a pinned one, it asks tmux again for that account's
folder and sign-in. A conversation that runs
in a `harness.config_dir` of its own (not `~/.claude`) is not restarted on
`~/.claude`'s sign-in, which it does not read, nor in its own folder
(a pinned account that became global meanwhile runs there, and so does
one whose folder `harness.config_dir` names, by its path or as the same
folder on disk): the turn
fails, before anything stops, saying which
folder's sign-in was refused, and to point `harness.config_dir` at a
signed-in Claude Code folder or remove it so conversations follow Claude
Code accounts in the iii app or the ADE.
Nothing is ever typed into the Claude Code that refused the sign-in: the
worker waits up to 10 seconds for its daemon to list the session idle (each
`claude agents` bounded by what is left of them), as Claude Code 2.1.348
lists one that refused its sign-in, its prompt under its error line ("Once
fixed, resend your message"), once its terminal shows its prompt with no
choice of the person's (a permission dialog, or any other dialog, holds it
even listed idle, and so does one whose footer a hint such as "ctrl+d
again to cancel" took, its options numbered or not (the account question's
"❯ Go Back" is no prompt: only a prompt whose box closes under it, right
under it or under more lines of a draft (several lines, or one a narrow
pane wraps) when the box's frame is right over it, Claude Code's mode and
status lines below, is; a trade-off: a draft whose `❯` is on a numbered
line with another numbered line in the box, such as "❯ 1. Fix the login
page" over "2. Run the tests", holds the restart as a dialog framed the
same way does, since the two cannot be told apart, and holding is the
safe side), or Claude Code at work (work that began after the listing):
its running spinner over the prompt's box, its glyph at the line's
start, or indented with one of its own glyphs (never "*") and its clock
or "esc to interrupt" right after the "…" (a code block's "* item…" or
"* step… (5s)" in a reply is no spinner), tips under it
("✶ Lollygagging…", "✻ Harmonizing… (16m 46s · ↓ 110.0k tokens)"; a
finished turn's "✻ Sautéed for 0s" is none), or "esc to interrupt" in
the footer under the box, which a narrow pane may cut (a line of the
transcript, or a draft, that quotes those words is neither); a terminal
that shows nothing yet, or
cannot be read, is looked at again; its sub-agents are counted again
after the terminal is read: those Claude Code reported started, not one it
is still setting up, and that wrote to their transcript within the last
10 minutes);
one gone (no terminal client, no session
listed) starts again at once. One listed waiting restarts all the same when its terminal shows it
waits only on its sign-in (a dialog titled with its "Select login method"
choice, the question about the account a session belongs to, or its
prompt under its sign-in error line), as long as its daemon still
lists it so when the restart is decided, under the launch's lock. One that
waits on a permission prompt (its row says `"permission prompt"`, or its
terminal shows one), or on any other choice of the person's, is at work. The
launch looks again while those 10 seconds last (each listing, and the
check that the session still runs, bounded by what is left of them), so a
Claude Code still ending the refused turn as it looks is not taken for one
at work; a session the daemon does not list is not taken for an idle one,
and nothing read after the 10 seconds restarts anything.
One still at work at the end (a running sub-agent, a turn of its own, back
at work after its dialog, a permission prompt) is never cut: the turn
fails, retryable, saying so
("…could not restart on the account's sign-in yet: retry this conversation
once it finishes."); one its daemon did not answer about in time (with
nothing seen at work before), or did not list, fails saying that ("…Claude Code's background service did not
say in time what this conversation's session is doing (it did not answer,
or did not list the session)…: retry this conversation."), and one that
could not be stopped says so (`claude stop` given only what is left of
the 10 seconds, not its 30 seconds under the launch's lock: given up then,
the session may still stop, or not; and its daemon asked whether it ended
only within what is left of them, not for minutes); one listed idle whose
terminal never showed
in time what it does (nothing drawn, or no client attached) says that
("…its terminal did not show in time what this conversation's session is
doing…: retry this conversation."). A Stop meanwhile, even one that comes
just before the restart, while tmux is asked (for the account, or for its
folder at the start of any turn, the one after a trust card included,
whether tmux answers or not), while the launch waits for another of the
conversation's, while Claude Code's daemon is asked (by the restart:
whether the session is idle yet, whether it runs, what it does, whether
it ended; by any launch: whether the session runs) or its terminal is
read, while Claude Code stops (for the restart, or for any turn's:
another model, another folder) or while the restart moves the
conversation to its account's folder, ends the turn cancelled at once
(not after the Stop's 8-second grace; each of those steps still runs to
its end, and one that fails after the Stop does not fail the turn) and
starts nothing. The session is left as those steps left it: running when
the Stop came before Claude Code was stopped, or when its `claude stop`
failed; stopped once that stop went through, and the next turn starts
Claude Code again as any. A Stop after the daemon forgot the stopped
session (`claude rm`, to change its permission flags) leaves no Claude Code
running and no daemon keeping its old options: the next message starts it
with every flag (`launch.version` 0, above); nothing waits on the old
options after a Stop. The turn is checked again before anything of
the session changes, right before the conversation moves (last, after
tmux said where the account's sign-in is) and right before Claude Code
starts. Where a pinned account runs is asked of tmux only then, under
the launch's lock and within the 10 seconds, never with tmux's ordinary
15-second question before it; a daemon's answer read after the 10
seconds, while the restart waits for Claude Code to be idle, decides
nothing (the last one in time stands). A
restart with no session to stop that gets to Claude Code's start only
after the 10 seconds (another launch of the conversation, or tmux, held
it) starts nothing ("…it could not start again within the wait that
follows the error…: retry this conversation."), and so does one whose
launch gets to the restart only after them (tmux not asked then) or
whose question to tmux about the account gets no answer within them
(tmux not asked once more after them). A restart that moves the
conversation to its account's folder (a pinned account no longer the
global one: from `~/.claude` to its own folder; a conversation that
follows the global account: into `~/.claude`) first has the old folder's
daemon say that the session ended, within what is left of the 10
seconds (no answer, or still listed, and it holds, nothing moved); a Stop
or a limit that comes once it moved leaves it in that folder, its
account's, where its next turn runs. A pinned account that is the global
one restarts in `~/.claude`, the conversation moved there from the
account's own folder when it ran there (making an account the global one
takes its sign-in out of that folder); one that is not restarts in its
own folder, moved there from `~/.claude` when it ran there. Its sign-in
must stay where the turn's end found it: found elsewhere by the launch
(the account made global since, or another account made global), the
turn fails before anything changes, the conversation left where it ran
("…while Claude Code was restarting on it the account became the global
one or stopped being it, so Claude Code did not restart on it: retry
this conversation."; the next message finds the account where it is
then). tmux is asked again right before the conversation moves (after
the old folder's daemon said the session ended) and right before the
start, for either folder, within what is left of the 10 seconds and only
within them (no answer by then, or one after them, and it holds as
late): the sign-in elsewhere by then holds it the same way, the
conversation left where it ran when the change came before the move.
Those answers are what holds: a switch tmux makes during the move leaves
the conversation copied into the folder it moved to (a move copies, it
never deletes), and its next turn moves it to where its account's
sign-in is then; one after the last answer, before Claude Code reads the
folder's sign-in, is not seen, as at the start of any turn (the stream
proxy still decides each Messages API request's sign-in by the
conversation's account). A new message
meanwhile ends it failed ("…a new message came before this turn ran again:
the new message runs instead.") and runs; a message sent into the turn
meanwhile waits in the harness's queue. A usage limit or an account
failure the proxy saw while tmux was asked, at the turn's end or at the
restart, ends the turn on it instead, and nothing restarts. An account
with no folder fails only the turn that asked for it, never one that
replaced it meanwhile, and the account question Claude Code asks after a
turn's message, or while a launch waits for the turn's prompt, is settled
for that turn only: once another replaced it (before its folder is
asked, or while it is), nothing is recorded, typed or stopped for it. A launch is its turn's, with that
turn's model, effort and permission mode (the turn's own, or the one that
answered a trust card): a turn replaced before its launch began, or while
the folder was trusted, starts nothing with its settings; nor does a
trust card answered on the card (no turn runs then) once a message's turn
runs, nor one whose answer comes while a turn with a message of its own
runs: that turn starts Claude Code with its own. An agent's sub-agent's
trust card, answered on the card while the turn that asked runs on,
starts Claude Code for that turn.
The worker's words for a turn that does not run again (it held, or its
account has no sign-in, found at the turn's end or at the restart) stay
as written, with their reason and what to do, whatever the account's
name quotes: an account named "Invalid API Key Lab" does not make them a
sign-in error to be worded again.
Once per turn: a second sign-in error, or an account with no sign-in there,
fails the turn (`llm.generation_failed`, retryable) saying where to sign
the account in: "The Claude Code account Work is signed out. Sign it in
from Claude Code accounts in the iii app or the ADE, then retry this
conversation." (the global account's words say it is the global one, "The
global Claude Code account (default) is signed out…", an account named
"Claude Code" going by its id; with tmux not answering, or not running on
the engine, that the accounts couldn't be checked and why). A pinned
account tmux no longer lists fails as any account that is gone does
(`harness.unknown_account`, not retryable as it is): "There is no Claude
Code account "…". Choose another account, then try again." Claude Code's
own words never reach the Chat, the harness or an agent: not the turn's
report or row, and, where they appear in Claude Code's own phrasing (a
"/login" suggestion, "Not logged in ·", "Invalid API key ·", "OAuth token
revoked ·"), not a notice, a command's output, a wake or any text of an
`Agent` sub-agent's failed result. An `Agent` sub-agent's result keeps
every line but Claude Code's own sign-in error lines: one of its errors
opens the line, or follows a label that ends in ": " ("Not logged in ·",
"Invalid API key ·", "OAuth token revoked ·", "Login expired ·", "Please
run /login · API Error: 401 …", "Failed to authenticate. API Error: 401
…", a 401 "API Error" about the sign-in, "Agent terminated early … error
type authentication_failed"). In a failed one (`is_error`, as Claude Code
2.1.348 ends a foreground sub-agent whose sign-in failed: "Agent
terminated early due to an API error: Failed to authenticate. API Error:
401 …") each such line says its sign-in was refused, and what it did
before stays; otherwise each such line is left out with a line that says
so and claims nothing failed. A run of such lines says it once, and every
line keeps its ending. A
line that only mentions "/login" (a page, a route, "Step 2 · Please run
/login first") stays. Other text that names a sign-in ("gh: not logged in (HTTP
500)" from a background task) stays as it is. An iii agent's sub-agent
gets the same; the agent retries it, once its account is signed in, with a
`harness::spawn` into the same `session_id`.

When an account reaches its usage limit (a 429 the subscription backend
rejected), the turn fails with `llm.usage_limit` and the account, and the
Chat shows its limit card: continue in another account (the conversation
moves to that account's folder), or try again once the limit resets
(`harness::retry`, which tells Claude Code to continue). The account named
is the one the request went out as: a pinned account the proxy signed it
for, else the one the folder Claude Code runs in holds as tmux lists it
when the turn ends (the global account for `~/.claude`, else the account
whose folder it is), which after a switch may not be the turn's yet. When
that cannot be told, the failure names no account; so does a limit in a
`harness.config_dir` of its own, which may hold any sign-in. Claude Code
lists a session that shows its limit as an `idle`, `blocked` job waiting on
nothing, which is not busy, so the next turn on another account moves it to
that account's folder.

## Configuration

The provider takes its settings from llm-router (above). `config.yaml` holds
only the harness's `harness` block; every key is optional:

```yaml
harness:
  enabled: true            # false: the worker is the provider alone
  claude: ~/.local/bin/claude
  claude_args: []          # e.g. ["--permission-mode", "manual"] (background sessions start in auto); a --dangerously-skip-permissions here applies whatever the Chat's setting says
  config_dir: ~/.claude    # Claude Code's folder for the global account; when set, also passed as CLAUDE_CONFIG_DIR
  state_dir: ~/.local/state/provider-claude-code  # one running worker per folder: a worker on a second engine needs its own state_dir and proxy_port
  stream: true             # false: the transcript only, no proxy (a conversation pinned to another account fails)
  proxy_port: 47392
  compact: true            # false: the harness refuses the Chat's /compact (/claude-compact still works)
  iii_cli: true            # false: sessions get no III_URL and no note on calling iii functions (iii functions, above)
  permissions:
    others_content_patterns: [comment, message, mail, inbox, chat, issue, ticket, thread, channel, review]
                           # MCP tool name parts that read other people's words (others_content)
```

`compact` (on by default) declares `capabilities.compact`: harness 1.18.0 and
later pass the Chat's `/compact` on to a harness declaring it (chat-harnesses
H21) as the turn's message, and the worker types it in Claude Code as a turn
of its own, with what to keep after the command. `compact: false` takes the
capability away, and the harness then refuses `/compact` with
`unsupported_by_harness`. `/claude-compact` reaches Claude Code's `/compact`
either way.

The harness leaves the person's Claude Code settings untouched: each
background session starts with `--settings <state_dir>/claude-settings/<session id>.json`,
which Claude Code merges with them, carrying the hooks for the cards and for
a background task the person stopped (UserPromptSubmit, 10 s, never held
through a restart), the proxy's environment, `III_URL` and the conversation's
ids. On Windows the worker is the provider alone.

## Running

Standard worker CLI: `--url` (engine WebSocket, default `ws://127.0.0.1:49134`,
or `III_URL`), `--manifest` (print the registry manifest and exit), `--config`
(the `harness` block above; other keys are warned about and ignored).
`provider-claude-code hook --socket <path> [--gate]` is the hook command the
harness's Claude Code sessions run; it is not for people.

```bash
# ensure `claude` has signed in (dev): ~/.claude/.credentials.json or, on macOS, the Keychain
cargo run -- --url ws://127.0.0.1:49134
```

The prompt-cache anchors can be disabled with `PROVIDER_CLAUDE_CODE_CACHE=0`.
When the router forwards `system_sections`, the identity block is followed by
one text block per section and the marker lands on the block flagged
`cache_boundary` (the frozen agent-profile prefix) instead of the last block,
whatever its size (Anthropic applies its per-model token minimum over the
whole prefix and silently skips a short one), so the per-session tail no
longer invalidates the shared entry. That boundary
block and the tools marker use the 1-hour cache (`ttl: "1h"`); the messages
anchor stays at 5 minutes unless `PROVIDER_CLAUDE_CODE_CACHE_MESSAGES_TTL=1h`
asks for one hour there too (only on top of the 1-hour prefix), for agents that
sleep between turns, such as an orchestrator waiting on its children: one that
wakes after more than five minutes otherwise writes its whole conversation
again. `PROVIDER_CLAUDE_CODE_CACHE_TTL=5m` restores the 5-minute cache
everywhere.

## Tests

```bash
cargo test    # unit modules, model-discovery/upstream TCP stubs, schema goldens
```

Regenerate the wire-schema goldens with `UPDATE_GOLDENS=1 cargo test`.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `not configured: sign a Claude Code account in …` | no tmux worker holding the accounts, no vault credential and no local Claude Code credential (`~/.claude/.credentials.json`, or the Keychain on macOS) | run the tmux worker and sign an account in from Claude Code accounts in the iii app or the ADE, or run the `oauth-claude-code` sign-in |
| local fallback is used on each request | `auth-credentials` vault not running | start the vault for shared/refreshing credentials, or keep relying on the local `claude` credential fallback |
| `requires a Claude Pro/Max OAuth login … API keys belong on provider-anthropic` | credential is an API key | this provider is OAuth-only; use `provider-anthropic` for keys |
| `Your Claude Code sign-in has expired …` | the sign-in read without the tmux worker (the vault, or `~/.claude`) expired and no refresh worker is registered | sign the account in again from Claude Code accounts in the iii app or the ADE (they need the tmux worker on this engine), or register the `oauth-claude-code` refresh flow |
| `The Claude Code account "…" is not signed in …` / `… has expired and could not be renewed …` | the tmux worker holds the accounts and that one has no usable sign-in | sign in to that account again from Claude Code accounts in the iii app or the ADE |
| `The Claude Code account "…" is busy renewing its sign-in …` | tmux was renewing that account's token | nothing: the router retries; send again if it gave up |
| `This Claude Code account has reached its usage limit.` | the account's five-hour or weekly subscription limit (`error_details.usage_limit`) | wait for `resets_at_ms`, or switch the turn to another account |
| `The Claude Code accounts could not be read (the tmux worker that holds the account "…" is not running) …` | a turn pinned to an account, with the tmux worker stopped (or its function list unreadable) | start the tmux worker; the router retries meanwhile |
| the vault is never consulted | the tmux worker registers `tmux::accounts::credential`, so it holds the accounts | expected while the tmux worker runs; without it the provider is back on the vault / `~/.claude` path within 30 s |
| `Claude Code rejected the current sign-in …` | Anthropic answered 401 on the sign-in read without the tmux worker: the token was revoked, replaced, or is corrupted | sign the account in again from Claude Code accounts in the iii app or the ADE (they need the tmux worker on this engine) |
| `Anthropic refused this request for the current Claude Code sign-in …` | Anthropic answered 403: the token is valid but not allowed this request | signing in again does not help; check the reason in parentheses, such as the plan's access to the model |
| catalog shows only the curated fallback models | `GET /v1/models` refused the OAuth bearer (403), or returned nothing | expected — streaming still works, and the live list returns once the endpoint accepts the token |
| upstream 401 despite a valid token | the request no longer resembles Claude Code | keep the identity system block first and the `anthropic-beta: oauth-2025-04-20` header; a future backend change may require a `user-agent` compat header |
| model routes ambiguously | a `claude-code/*` id collided with another provider | keep ids namespaced; or pin `provider: "claude-code"` |
| the `claude-code` harness is `install` | no `claude` at `harness.claude`, or one without background sessions | [install](#installing-claude-code) or update Claude Code, or set `harness.claude` |
| a `claude-code` turn fails with `Claude Code refuses --dangerously-skip-permissions when it runs as root …` (`harness.skip_permissions_refused`) | Skip permission prompts is on for the conversation, and the worker runs as root | turn it off, set the project's permission prompts to Ask, or pick Manual or Auto in the chat; in a container, run the worker with `IS_SANDBOX=1` |
| a `claude-code` turn fails with `Claude Code's settings turn bypass mode off (… sets permissions.disableBypassPermissionsMode) …` | a settings file Claude Code reads there turns bypass mode off: it would ignore the flag | remove that setting, set the project's permission prompts to Ask, or pick Manual or Auto in the chat |
| a `claude-code` turn fails with `Claude Code refused --dangerously-skip-permissions, which harness.claude_args add: …` | `harness.claude_args` hold the flag, and Claude Code's Bypass Permissions warning was never accepted in that folder (or it runs as root) | turn Skip permission prompts on for the project or on the Claude Code screen (the worker then accepts the warning), or remove the flag from `claude_args` |
| a `claude-code` turn fails with `Claude Code kept showing its Bypass Permissions warning …` | the warning came back after "Yes, I accept" was chosen twice in the session's terminal | send the message again, or turn Skip permission prompts off |
| the worker logs `the background session is left in the daemon's list: claude rm could delete what it holds`, and a restart continues the conversation under a new id | the session entered a git worktree of its own (EnterWorktree), ran in another folder, or something about it could not be read (the daemon's listing, its job record, its transcript): `claude rm` could delete that worktree, so the worker leaves the stopped session listed | nothing to do; to clear the list, check the worktree its job names (`<folder>/jobs/<id>/state.json`, `worktreePath`), then run `env CLAUDE_CONFIG_DIR=<folder> claude agents --all` and `env CLAUDE_CONFIG_DIR=<folder> claude rm <id>` by hand (`<folder>`: `~/.claude` or the account's folder named in the log); `claude rm` also deletes that worktree when it is clean |
| the Chat says "Claude Code is still working in the background; the new settings apply when it finishes." | a setting changed (permission mode, skip permission prompts, account, model, effort) while Claude Code works, waits on a question or a dialog, or runs a sub-agent: the restart waits | answer what it waits on (in the Chat, or in its terminal with `claude attach <id>`); the next message after it is idle restarts it. A sub-agent quiet for 10 minutes stops holding it |
| a `claude-code` conversation fails with `The folder was not trusted.` | the folder-trust card was refused or dismissed | send again and choose **Trust** on the card |
| a `claude-code` turn fails with `Claude Code still does not trust the folder, so it did not get the message. …` | the card was answered with a yes, and Claude Code did not record it: the reason quotes what it said and, when its question never came, what its terminal showed (the worker's log has it too). In the home folder it never does | open `claude` in that folder once, in a terminal, and answer it (for an account with a folder of its own, with the `CLAUDE_CONFIG_DIR` the reason names), then try again; for the home folder, choose another folder |
| a `claude-code` turn fails with `The Claude Code account for this turn could not be decided.` | the harness asked tmux (or the projects) twice for the turn's account, with no answer | start the tmux worker, then try again |
| a conversation pinned to an account fails with `The Claude Code account "…" is not signed in …` (or `The sign-in of the Claude Code account "…" has expired …`) | tmux has no sign-in for that account (when the turn started, or when Claude Code sent a request) | sign in to the account again from Claude Code accounts in the iii app or the ADE, then try again |
| a conversation pinned to an account fails with `There is no Claude Code account "…". Choose another account …` (`harness.unknown_account`) | tmux no longer lists the account (it was removed) | choose an account that exists for the conversation or its project, then try again; there is nothing to sign in |
| a turn fails with `The Claude Code account … is signed out …` or `Claude Code refused the sign-in of the Claude Code account … again …` | Claude Code refused its sign-in, and the account has none where it runs (or refused it again after a restart on it) | sign the account in from Claude Code accounts in the iii app or the ADE, then retry the conversation |
| a turn fails with `Claude Code refused the sign-in in …, the folder the worker's harness.config_dir names …` | `harness.config_dir` names a folder of its own, where the conversations on the global account run; its sign-in is not one of tmux's accounts, and Claude Code refused it | point `harness.config_dir` at a signed-in Claude Code folder, or remove it so conversations follow Claude Code accounts in the iii app or the ADE, then retry |
| a conversation pinned to an account fails with `The stream proxy that signs requests for the Claude Code account "…" is …` | the stream proxy is off (`harness.stream: false`) or could not start (its port taken, say; the log says `stream proxy off`): without it nothing would keep the account's requests on it while its folder does not hold it | turn the stream back on, or free `harness.proxy_port`, then restart the worker |
| Claude Code asks about every call, in every conversation, even with Skip permission prompts on, for the reason `The rule (the gate's file could not be read) …` | the worker cannot read its permission rules, most often because it has no open files left (`os error 24` in its log) | on Linux, `prlimit --pid <pid> --nofile=65536:` ends it at once with nothing restarted, where the hard limit allows that; restarting the worker does too. `ls /proc/<pid>/fd \| wc -l` counts its open files |
| a file `<id>.jsonl.diverged-<time>` beside a conversation in a Claude Code account's folder | the conversation moved there while that folder had a copy of it that went another way (a `claude --resume` there, or an older worker); the Chat's copy took its place | nothing to do; it holds the other copy whole, to read or delete |
| a conversation that changed account fails with `… could not be moved out of …` | Claude Code still ran its background session in the old folder after it was stopped, or could not list it | try again; the conversation stays where it was until it moves |
| `claude attach <id>` says there is no such session | the conversation runs in a Claude Code account's folder, whose background service is its own | use the command `claude-code::sessions::list` gives (`env CLAUDE_CONFIG_DIR=… claude attach <id>`) |
| which account a request went out as | — | `RUST_LOG=provider_claude_code::cli::accounts=debug` logs `the Messages API answered` with the conversation, its account and the `organization` that answered (never a token). A transcript's `session-owner` entries name the organization the conversation was started on: Claude Code keeps them when the conversation moves to another account's folder |
