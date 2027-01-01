# provider-openai-codex

OpenAI **Codex (ChatGPT subscription)** provider worker behind
[llm-router](https://github.com/iii-hq/workers/tree/main/llm-router). It lets the stack generate against a ChatGPT/Codex
subscription (billed to the plan, "Sign in with ChatGPT") instead of a
pay-per-token API key, by speaking OpenAI's **Responses API** at the Codex
backend.

Implements the provider protocol from `tech-specs/2026-06-agentic/llm-router.md`:
`provider::openai-codex::stream` (Responses SSE → `AssistantMessageEvent` frames
into a router-owned channel), `provider::openai-codex::refresh_models`
(fetches and reconciles the authenticated Codex model catalog), and
`provider::openai-codex::count_tokens` (local prompt token estimation with
the tiktoken tokenizers behind `router::count_tokens`, over the Responses
items the stream sends, with each image costed from its dimensions and each
replayed reasoning item at one token per 16 encrypted bytes, a measured
overcount of what the backend bills; never runs the model,
costs nothing, and needs no network).

> ⚠️ **Terms-of-service caveat — local/personal dev only.** This drives a
> personal ChatGPT subscription through the undocumented
> `https://chatgpt.com/backend-api/codex` backend with a Codex-client
> `originator` header. That is plausibly against OpenAI's terms and may risk
> account action; the backend is unversioned and can change without notice. Use
> it for local, personal development. For team/CI/production, use official
> API-key billing (`provider-openai`). You assume the risk.

## Credentials

Open this provider's configuration form in the console and select **Sign in
with ChatGPT**. Open the verification link, enter the displayed code, and
approve the login. The provider finishes the login in the background, saves the
session, and refreshes the model catalog. No Codex CLI is required, including
when the provider runs on a remote machine.

Device login must be enabled in your ChatGPT security settings or workspace
permissions. Codes expire after 15 minutes. Cancel or start a new attempt if
needed; reopening the form resumes an attempt while the worker is running.
Restarting the worker cancels pending attempts, but retains completed logins.

The form shows session status independently from the saved model catalog. Use
**Refresh models** to retry catalog discovery, **Switch account** to replace
the active account after a successful login, or **Log out** to sign out this
provider. Logging out does not sign out the Codex CLI or revoke other clients.
The provider will not silently reconnect using a local or external credential.

One account is shared by this provider's consumers in each engine namespace.
Run one provider instance per namespace. Its complete session is encrypted in
the [`secrets`](../secrets/README.md) vault as
`secret://PROVIDER_OPENAI_CODEX_SESSION`, readable only by this provider.
Preserve the secrets data directory and its master key across stack restarts.
The provider's separate router registration token continues to use `state`.

Existing managed logins migrate automatically from the private
`provider-openai-codex-auth` state scope. The provider confirms that it can read
the encrypted session before clearing the old session to `null` and flushing
the state adapter. Interrupted migrations resume on the next access. If the
legacy session changes before cleanup, migration copies the current session
and retries. Logout and expiry are preserved; a completed vault migration is
never overwritten by an old state session. Once complete, session access no
longer consults that state scope. Update the `secrets` and `state` workers with
the provider, and stop the old provider instance before starting the new one.
Cleanup removes active session data; existing backups and snapshots follow
their own retention policy.

Managed credentials renew automatically within 60 seconds of expiry. Refresh
requests are serialized and token rotations are persisted atomically. A
revoked session requires another login; temporary storage/network errors do
not erase it or switch accounts. The provider never returns tokens to the UI
or writes them into router configuration.

Before the first managed login or explicit disconnect, existing installations
can still use `auth::get_token` from an external credential vault, then a
read-only `${CODEX_HOME:-$HOME/.codex}/auth.json` fallback. The vault remains
responsible for its own refresh. The provider never imports or writes the CLI
file, and never refreshes the CLI's tokens: it has the CLI do that
([Accounts](#accounts)). The file fallback needs host access
and does not support an OS keyring-only login. Once Codex rejects a vault or CLI
token, requests fail with `auth_expired` and `auth::status` reports `expired`
until that token is replaced. Signing in with ChatGPT in the provider form works
in every case. `codex login` rewrites only the CLI file, so it helps only when
the vault holds no Codex credential; replace a rejected vault credential in the
vault.

### Authentication functions

All IDs below begin with `provider::openai-codex::`. These are operator APIs;
the harness, event bindings, and guarded dispatchers deny agent calls to them
and to the provider's private state accessors. These checks rely on the existing
trusted-engine boundary: they do not isolate credentials from arbitrary code
with a direct engine connection or host filesystem access.

| Function | Input | Result |
| --- | --- | --- |
| `login::start` | `{}` | `login_id`, `verification_uri`, `user_code`, `expires_at` (Unix seconds), `interval` (seconds) |
| `login::poll` | `{login_id}` | `status`: `pending`, `ok`, `expired`, `canceled`, or `error`; sanitized error when present |
| `login::cancel` | `{login_id}` | `{ok: true}`; idempotent, keeps the active account |
| `auth::status` | `{}` | `status`: `signed_out`, `authenticated`, or `expired`; `source`, `account_id`, `email`, `plan`, pending `login`, all of the provider's own sign-in |
| `auth::logout` | `{}` | `{ok: true}` after disconnect is persisted |
| `auth::token` | `{rejected_token?}` | `{access_token}` (null when signed out), or `provider/account_changed` when `rejected_token` was another person's. Only `judge-openai` in this namespace may call it, others get `provider/forbidden`; never returns the refresh or id token |

Unknown or pre-restart login IDs return `canceled`. Storage failures return an
error instead of a success acknowledgment. Apart from `auth::token`, tokens stay
entirely in the backend.

API-key credentials are rejected — they belong on `provider-openai` under
provider id `openai`.

## Accounts

This worker is the owner of the `codex` accounts of its computer:
`provider::openai-codex::accounts::*` answers `harness::accounts::*`
([`crates/harness-accounts`](../crates/harness-accounts/README.md) has the
messages). Clients call the harness worker, never this prefix; agents are
denied both.

- **An account is a `CODEX_HOME`.** The built-in one, `default`, is the Codex
  CLI's own (`${CODEX_HOME:-$HOME/.codex}`). Added ones are folders in
  `<data>/iii/codex-accounts/<id>` (`III_CODEX_ACCOUNTS_DIR` moves them), with
  `accounts.json` beside them. The default account is a pointer: no file moves,
  and a `codex` typed in a shell keeps its own folder.
- **Signing in** runs `codex login --device-auth` in the account's folder and
  passes on its page and its code, so the CLI writes its own `auth.json`. It
  needs the Codex CLI on this computer: `CODEX_BIN`, the `PATH`, or the folders
  its installers use. A cancelled sign-in leaves an earlier one as it was. The
  provider's own sign-in above needs no CLI, and is only this provider's.
- **Usage** is what Codex recorded in the account's `sessions/` at its last
  turn, and `as_of_ms` says when that was; this worker looks every 30 s. Only
  what the person of now did counts: sessions begun since they signed in. An
  account only the API path uses records none.
- **Removing** an account with its files is refused while a turn of this
  provider or a process with its `CODEX_HOME` runs.
- **An API key** in an account's `auth.json` does for a terminal, and no chat
  runs on it: the row says `needs_sign_in`.

**`default` is one person**, in its row, in a turn that names it or names no
account, in the model catalog, in `image::generate` and in `auth::token`. Two
people may be signed in there, one to the Codex CLI and one to this provider
([Credentials](#credentials)); it is the one who signed in through iii last:

- While nobody signed in on `default` through the accounts, it is as described
  above: the provider's own session, then the vault, then the CLI's
  `auth.json`.
- Whoever signs in on it through the accounts signs in to the CLI, and is that
  person from then on; whoever signs in to the provider later, in the console,
  takes it back. `default.signed-in.json`, beside `accounts.json`, has when. If
  the disk doesn't take it, this worker knows it and writes it as soon as it
  can, but not over a later one; one that ends before that forgets who signed in
  last. The workers of every engine here write these notes under `notes.lock`.
- Where that person has signed out, it is the other one. Signing out of the
  provider is the exception, as ever: while it is the provider's person,
  nobody is signed in then.
- What can't be read is an error, never the other person.

So the CLI may be signed in as somebody else than `default`: a `codex` typed in
a terminal, and what else runs the CLI, run as the CLI's person, whatever the
row says. To have one person everywhere, sign in on `default` through the
accounts. `auth::status` and the provider's form speak of the provider's own
session only, and so does the account the console shows beside a Codex model:
while the default account is somebody else, chats run as them.

A turn runs on the account in its `provider_options.account` (an id; `global`
or none is the default account) and stays on it. It never goes on with another
account, nor as another person: when OpenAI refuses the token and somebody else
is signed in there by now, be it of the same workspace, the call isn't sent
again. That goes for images, the model catalog and what `judge-openai` sends,
too.

While the list of accounts can't be read, a turn that names none runs on the
account the list last said is the default one. A worker that never read it
doesn't know who that is, and doesn't guess: the turn, the model catalog,
`image::generate` and `auth::token` fail with `accounts_unavailable`, to be tried
again. So does a turn that names an added account: nobody can tell whether it
was removed.

This worker never writes an `auth.json`. When the token in one is in its last
day, ran out or was refused by OpenAI, it has the CLI renew it (`codex
app-server`, `account/read`): at most once an hour for an account, and never
while a Codex runs on it. OpenAI takes a refresh token once, so that Codex isn't
ended halfway: after its answer, or 2 minutes, its input is closed, on which it
finishes and leaves; only one that is still there 30 s later is killed. A turn
waits 20 s for it and is then told to try again, and so are a sign-in and a
removal of the account. A worker that is told to stop closes that input at once
and waits 18 s for it, as it has 30 s itself, then leaves it to finish: the next
one waits for it as for any Codex on the account. Nor does it start one then.
When renewing doesn't help, a turn fails with `auth_expired` until the account
is signed in again.

An account a turn or a Codex runs on isn't removed. A process is on the folder
its environment names; a Codex whose environment can't be read may be on any, so
while one runs no account is removed and no token renewed. macOS shows no
environment of its own programs: a shell opened on an account isn't seen there,
the Codex it starts is.

### An account's folder, for the other workers

`provider::openai-codex::accounts::home {account?}` (internal; denied to
agents, never called by the apps) answers
`{account, builtin, codex_home?}`: the folder Codex runs in on `account` (an
id; none or `global` is the default account). acp-client starts a Chat
conversation's `codex-acp` with it, and tmux a window's `codex`
(`env CODEX_HOME=<folder> codex`). `codex_home` is absent for the built-in
account while nothing points `CODEX_HOME` elsewhere: Codex's own folder. A
relative `CODEX_HOME` is taken from this worker's folder: the folder is
always whole.
`unknown_account`, `accounts_unavailable` and `failed` (an added account whose
folder is gone) say why there is none; a caller never runs a chosen account
on another folder instead.

An added account starts without the person's settings. The first time its
folder is asked for, it gets links to what the built-in folder has of
`config.toml`, `AGENTS.md`, `AGENTS.override.md`, `prompts/`, `skills/` and
`rules/`: its MCP servers, instructions and prompts are the person's. Only
once (`.iii-links.json` in its folder says so, and goes with it: an account
added again under the same id gets them again), and never over a file
the account has of its own, so what is removed there stays removed. Never
`auth.json`, `sessions/`, the history, logs or state: those are each
account's. Codex rewrites `config.toml` by renaming a new file over the one
the link points at (measured, 0.159 and 0.172): the link stays, and a change
made in either folder is the person's in both. `config.toml` isn't linked
while it keeps sign-ins in the keyring (`cli_auth_credentials_store`), and the
link is taken back once it does: that store is the same for every folder.
Removing an account with its files removes the links, never what they point
at.

Known limit: a Codex that starts on an account in the moment the account is
removed (acp-client or tmux asked for its folder just before) makes the
folder again, without a sign-in; it is nobody's account, and stays until it
is removed by hand.

## Behavior

- **Registration:** self-declares via `router::provider::register` with backoff,
  and re-declares on every `router::on-ready` event (it observes that function
  at boot). It advertises dynamic model
  listing and `credential_env_var: None`; identity binds via the
  `registration_token` persisted in state (scope `provider-openai-codex`).
- **Models:** fetches the account-scoped Codex catalog from authenticated
  `GET /backend-api/codex/models?client_version=…` at startup, on explicit
  refresh, after successful sign-in, after router readiness, and every three minutes, as the Codex app does. The
  router's own rounds (`models_refresh_s`) get what was read last. The backend
  was observed (2026-12-11) to list and serve a model only to clients at or
  above that model's minimum version, so a model missing here usually means
  the pinned Codex CLI version (`CODEX_COMPAT_VERSION`) needs raising. Picker-visible
  results become **namespaced** router ids (`codex/<upstream-id>`). Each
  successful non-empty response replaces the complete provider slice, adding
  new models and removing retired ones. Failed or empty refreshes preserve the
  router's persisted last-known-good slice. Namespacing prevents
  `AmbiguousModel` collisions with `provider-openai`.
  Context limits follow the catalog's `max_context_window`, using
  `context_window` only when it is absent. In the [upstream Codex contract](https://github.com/openai/codex/blob/rust-v0.159.0/codex-rs/protocol/src/openai_models.rs#L452-L455)
  `context_window` is the CLI's default working window (272K) and
  `max_context_window` the ceiling for configuration overrides (872K). The
  backend itself accepts input up to ~922K on current models, so the ceiling
  is the larger limit that is still safe to advertise.
- **Request:** Responses API — `input` items, `stream: true`, `store: false`,
  `include: ["reasoning.encrypted_content"]`, optional `tools` and
  `reasoning: { effort }`. Each assistant message item
  carries a `phase`, derived from the stored reply: `commentary` when the reply
  has a function call. Without a call, the last text is `final_answer` and any
  earlier text is a separate `commentary` item. Each reasoning item is kept in
  its thinking block's signature (with the server item id, which is stored but
  not sent) and replayed, without an id and only for the same model:
  reasoning that opens a reply goes first, ahead of that reply's text; later
  reasoning goes right before the reply's next function call. Reasoning with
  nothing emitted after it, or followed only by text after the reply's first
  text, is dropped.
  Tool result images go inside `function_call_output.output` as
  `input_text` + `input_image` parts. Headers: `Authorization: Bearer`,
  `chatgpt-account-id`, Codex compatibility `version`,
  `openai-beta: responses=experimental`,
  `originator: codex_cli_rs`.
- **Cache routing:** the `session-id` / `thread-id` / `x-client-request-id`
  headers always carry a UUID derived from the router's `session_id`. The body
  `prompt_cache_key` is resolved separately: a caller's
  `provider_options.openai-codex.prompt_cache_key` override, else a UUID
  derived from the router's `cache_intent.surface_digest` (the frozen
  agent-profile prefix), else the same session-derived UUID.

  The subscription backend caches per session, not per content: a second turn
  in the same session reads the prefix from cache (`cached_tokens` ~17.9k on an
  18k-token prefix), but an independent session on a byte-identical prefix
  reads 0 and the backend records `cache_write_tokens: 0` for it. The cache
  entry is keyed to the session-affinity headers, which are per-session by
  design, so a shared body `prompt_cache_key` does not move routing to a shared
  shard, and cross-session reuse is not achievable here without reusing session
  identity across independent agents. The backend also rejects
  `prompt_cache_breakpoint` on every model (`gpt-6-astra` included:
  `prompt_cache_breakpoint is not supported on this model`), so the explicit
  breakpoint that `provider-openai` uses on GPT-5.6+ does not apply. Read
  `usage.cache_read` for the real signal; the shared body key stays in case the
  backend's routing changes.
- **SSE:** `response.output_text.delta` → text, `response.reasoning_*` →
  thinking (one thinking block per reasoning item, signed when its
  `output_item.done` carries `encrypted_content`),
  `response.function_call_arguments.delta` → tool calls,
  `response.completed` → usage + terminal. Unknown event types are ignored
  (forward-compat).
- **Liveness / errors:** `ping` at least every 30s of silence; 401/403 →
  `auth_expired`, 429 → `rate_limited`, `context_length_exceeded` →
  `context_overflow`, 5xx/network → `transient`, other 4xx → `permanent`. A
  429 whose error `type` is `usage_limit_reached` (the plan's allowance is used
  up) also carries `error_details {usage_limit, window?, resets_at_ms?}`, so
  the router doesn't retry it, and its message says when the limit resets if
  the backend gave a time. A
  spend limit (`code: spend_limit_reached`) or depleted workspace credits
  (`x-codex-rate-limit-reached-type`) come with the same type and are
  `permanent` without them: waiting does not help there. The
  provider attempts one managed-token refresh and retry on HTTP 401 before
  streaming starts; it never replays content already delivered. The router
  owns other retry policy.

## Speeds

The Codex `/models` catalog lists each model's `service_tiers`. They are the
model's speeds in the router catalog, with the catalog's own descriptions:
`priority` as `fast`, any other (`ultrafast`) by its own name.
`provider_options.openai-codex.speed` picks one, and the request carries its
tier: `"fast"` sends `service_tier: "priority"`, as the Codex CLI's Fast does.
A speed the model does not have is not sent, and the reply says so. A 400/403
about the tier is retried once at standard; a 429 is not (the plan's limits are
shared).

## Image generation

`provider::openai-codex::image::generate` and
`provider::openai-codex::image::read` are the **agent-callable** functions of
this worker (images have no router front door). The Codex backend has no
`/images/generations` endpoint, so the picture is made the way the Codex CLI
makes it: a Responses call on a Codex chat model (`host_model`, default
`gpt-5.5`; `codex/…` router ids accepted) carries the hosted
`image_generation` tool pinned to the requested image model, `tool_choice`
forces that tool, and the streamed `image_generation_call` item's `result`
is the image. Billing follows the ChatGPT plan.

`generate` writes the picture, at full resolution, to
`data/provider-openai-codex/images/<stem>-<unix_ms>-<8 hex>.<ext>` (relative
to the Compose project directory, `III_COMPOSE_DIR`) and returns that path
with **no image bytes** — base64 in a function result only inflates the
conversation context.

```jsonc
// request
{ "model": "gpt-image-2.5-flare",         // or gpt-image-2.5-sunburst (anything else is rejected)
  "prompt": "a lighthouse at dusk, oil painting",
  "size": "1024x1536",                     // 1024x1024 | 1536x1024 | 1024x1536 | auto
  "quality": "medium",                     // low | medium | high | auto
  "output_format": "png",                  // png (default) | jpeg | webp
  "background": "auto",                    // transparent | opaque | auto
  "file_name": "lighthouse",               // optional stem for the saved file
  "host_model": "gpt-5.5" }                // optional Codex chat model hosting the tool call

// response — the same envelope as browser::screenshot, minus the picture
{ "content": [
    { "type": "text", "text": "Image generated by gpt-image-2.5-flare via Codex (1024x1536, 1612044 bytes, image/png) saved to /…/data/provider-openai-codex/images/lighthouse-1790171000000-8c21be07.png; view with provider::openai-codex::image::read { path }" } ],
  "details": { "model", "host_model", "path", "mime", "bytes", "size", "quality", "width", "height", "inline": "none", "revised_prompt?", "usage?" } }
```

**Preview in the chat.** The injected console UI (`ui/src/image-renderer.tsx`)
renders the card for a `generate` call by fetching a downscaled JPEG from
this worker through `image::read`, and shows it beside the copyable path,
dimensions, size and models — the bytes travel worker → console, never
through the model.

**Looking at the picture from an agent.** `image::read { path, variant? }`
takes the `details.path` a generate call returned (or the bare file name)
and returns viewable content blocks: `variant: "preview"` (default; JPEG
≤512px / ~80 KB, fits the harness's 256 KiB result cap) or `variant:
"full"`. Anything outside `data/provider-openai-codex/images/` is refused,
symlinks included. `generate` also accepts `inline: "preview" | "full"` to
embed the picture in its own result. If the host model answers in prose
instead of calling the tool (a plan without image generation, a refused
prompt), the error carries its text so the reason is visible.

## Running

Standard worker CLI: `--url` (engine WebSocket, default `ws://127.0.0.1:49134`,
or `III_URL`), `--manifest` (print the registry manifest and exit), `--config`
(accepted but ignored — this worker has no file-based config).

```bash
cargo run -- --url ws://127.0.0.1:49134
```

## Tests

```bash
cargo test    # OAuth/session modules, HTTP/SSE stubs, schema goldens
pnpm --dir ui test
pnpm --dir ui build
```

Regenerate the wire-schema goldens with `UPDATE_GOLDENS=1 cargo test`.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `not configured: sign in with ChatGPT …` | no active session | select **Sign in with ChatGPT** in the provider form |
| `device_login_disabled` | device-code sign-in is disabled | enable it in ChatGPT security settings or ask your workspace administrator |
| `storage_unavailable` | state worker is down or lacks private namespace support | start/update the state worker and retry; credentials are not replaced by a fallback |
| `auth_expired` | token was revoked, or Codex rejected or expired the vault/CLI fallback | sign in again in the provider form; for a CLI fallback with no vault credential, `codex login` also works |
| `requires a ChatGPT OAuth login … API keys belong on provider-openai` | credential is an API key | this provider is OAuth-only; use `provider-openai` for keys |
| `keyring_unreadable` | the Codex CLI keeps the account's sign-in in the keyring, where this worker can't read it | set `cli_auth_credentials_store = "file"` in Codex's `config.toml`, then sign in again |
| `missing ChatGPT account id` | token lacks the account claim | sign in again with a ChatGPT account |
| backend `Unsupported parameter` / shape errors | Codex backend contract drifted | update this worker's request/SSE mapping against the current backend |
| model refresh fails or returns no visible models | auth/network/backend catalog problem | the last known catalog is retained; fix the underlying error and call `provider::openai-codex::refresh_models` |
| model routes ambiguously | a `codex/*` id collided with another provider | keep codex ids namespaced; or pin `provider: "openai-codex"` |

The OAuth adapter follows the upstream [Codex device login](https://github.com/openai/codex/blob/rust-v0.153.4/codex-rs/login/src/device_code_auth.rs)
and token refresh protocol.
See [OpenAI authentication guidance](https://learn.chatgpt.com/docs/auth) for
account/workspace setup.
