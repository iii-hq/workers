# provider-antigravity (POC)

An llm-router provider, `antigravity`, that answers chat turns by driving the
Antigravity CLI (`agy`) over the
[Agent Client Protocol](https://agentclientprotocol.com) (`agy acp`), reusing
agy's own sign-in. Its models show up in the console's model picker like any
API-key provider. (This worker was formerly `provider-acp`.)

This is the client side of ACP: iii drives agy. The `acp` worker is the server
side: an editor drives iii.

## Setup

Do these on the machine where the worker runs (the host, not the computer you
open the ADE from).

1. **Install the Antigravity CLI** (macOS and Linux):

   ```sh
   curl -fsSL https://antigravity.google/cli/install.sh | bash
   agy --version
   ```

   The installer puts agy in `~/.local/bin/agy`, where the worker finds it.
   `agy install` sets up `PATH` and the shell afterwards. Installed elsewhere:
   set the agy path in **Settings > Antigravity**, or `AGY_BIN`.
   [Install docs](https://antigravity.google/docs/getting-started?tab=cli).
2. **Sign in** with your Google account, in a terminal (from a client too, once
   the harness lists [agy's account](#account)):

   ```sh
   agy login
   ```

   Over SSH (no browser on that machine), it prints a URL: open it in your own
   browser, sign in, and paste the code it gives you back into the terminal.
   The credentials go to the OS keyring, or to a file where there is none. To
   sign out, run `agy logout`. Both need agy 1.5.28 or later: run `agy update`
   first on an older one.
   [Sign-in docs](https://antigravity.google/docs/install?tab=cli).

   Instead of an account:
   - **Gemini API key**: set `"modelProvider": "gemini"` in
     `~/.gemini/antigravity-cli/settings.json` and export `GEMINI_API_KEY` in
     the worker's environment, then restart the worker. The key alone does
     nothing.
   - **Application Default Credentials**:
     `gcloud auth application-default login --project <PROJECT>`, then
     `AGY_ADC_AUTH=true` for the worker (optionally
     `GOOGLE_CLOUD_QUOTA_PROJECT`, `GOOGLE_CLOUD_LOCATION`).
3. **Add the worker** to the stack (see [Run](#run)).

The ADE guides the same steps: **Settings > Antigravity** and **Manage models >
Antigravity (CLI) > Configure** show a checklist (installed, signed in, models
available) for the worker's host, with the commands to copy and a **Check
again** button.

## How it works

- **Catalog.** `agy models` lists one id per model and effort
  (`gemini-4-neon-high`). The provider folds them into one model per family,
  as agy's own switcher does, and publishes them as `antigravity/<family>` with
  `reasoning_efforts`. The console's effort picker then works:
  - the turn's `thinking_level` selects the agy id `<family>-<effort>`, sent
    with `session/set_model`;
  - no level, or a level the family lacks, falls back to `high`.

  `antigravity/default` keeps agy's own configured model. Exact agy ids
  (`antigravity/gemini-4-neon-low`) still work. A turn that finds no catalog
  for the current binary lists the models first; if that listing fails, a
  family id fails the turn with the listing error.
- **Turns.** Each router call starts `agy acp` in a fresh, empty temp directory
  and runs one ACP session:
  1. `initialize`;
  2. `session/new`, with the system prompt in
     `_meta.antigravity.systemPrompt.append`;
  3. `session/set_model`;
  4. one `session/prompt` carrying the conversation, flattened into one user
     message. A line of the caller's text that could pass for a role, call,
     result, image or file marker gets a `\` ahead of it; other lines stay as
     written. Names and ids inside a marker lose their line breaks.

  `agent_message_chunk` updates stream as router text, `agent_thought_chunk`
  updates as thinking, and the prompt's `usage` becomes the turn's usage.
- **Function calling is native.** The caller's functions are declared as tools
  of a stub MCP server named `iii`, so the model calls them with real
  structured arguments. agy launches the stub as this same binary,
  `provider-antigravity mcp-stub <tools.json>`, with the tool list written to
  the turn's workspace. Bus ids are encoded as `engine__workers__list`; ids
  that encode alike get `_2`, `_3`.
  The stub never runs anything.
  - A `.agents/hooks.json` `PreToolUse` hook in the workspace denies every tool
    call before it runs.
  - Each blocked call to an `iii` tool becomes a router `function_call`, with
    agy's `toolSummary` stripped unless the function declares it.
  - 300 ms after the last call of a batch, the client sends `session/cancel`,
    so the model never spends a step reacting to the block.

  The turn then ends with `stop_reason: function_call`. The caller (the
  harness, with its policy, approvals, transcript and traces) runs the calls and
  sends the results in the next turn's history.
- **agy's own tools stay blocked.** The hook blocks them too. Any
  `session/request_permission` is refused, as a second layer. Attempts show up
  as `warnings` on the message.
- **Environment.** agy gets an allowlisted environment (see [Run](#run)), so no
  `III_*` variables reach it.
- **Errors.**

  | Failure | Router `error_kind` |
  |---|---|
  | Quota reached (usage limit) | `rate_limited` with `error_details.usage_limit`, not retried by the router |
  | 429 or rate limit | `rate_limited` |
  | Auth failure | `auth_expired` |
  | agy dies before answering | `transient`, retried by the router |
  | Any other error agy answers with | `permanent` |

  The text is written for the chat user. A missing agy says the Antigravity CLI
  is not installed on `<host>`, with the install command and the agy path
  setting. An auth failure says it is not signed in on `<host>`, with
  `<agy path> login` (`<agy path> update && <agy path> login` for an agy older
  than 1.5.28). agy's own message follows as the detail.

  agy's quota texts ("Individual quota reached", "You have exhausted your
  quota on this model.", "Usage limit reached", "Quota exhausted"), and a
  `stopReason` that names the quota, are the account's usage limit, even when
  the text also carries a 429: one `error` frame of kind `rate_limited` with
  `error_details {usage_limit: true, window?, resets_at_ms?}`, which the router
  does not retry. The window and reset come from the last quota reading (see
  [Quota](#quota)): the spent bucket of the turn's model group. Without one,
  there is no window or reset. The text reads `Antigravity usage limit reached
  (<group>). Resets at <RFC 3339 time>.`, then agy's own message. The failure
  also starts a quota reading.

  `stopReason: max_tokens` ends the turn with `stop_reason: length`.
- **Abort.** The router's `abort` (keyed by `resolution_key`), a closed
  channel (seen at the next frame or keep-alive ping, at most 25s) or a worker
  shutdown kills agy's process group: SIGTERM first, then SIGKILL after 3s.
- **Images.** Each image block, including those inside function results, stays
  as an `[image N]` marker in the flattened text. The image itself goes after
  the conversation as an ACP image block, behind a matching `[image N]` text
  block. The catalog sets `supports_vision` on every model except agy's
  text-only `gpt-oss`, which drops images without an error.
- **Context windows.** These are the sizes agy reports in ACP `usage_update`:
  1,048,576 tokens for Gemini, 1,000,000 for Claude and 131,072 for `gpt-oss`.
  `agy models` does not list them, so the worker sets them by family name, and
  an unknown family gets the smallest. `input_limit` subtracts the 64k output
  budget and 20k for agy's own system prompt and tool schemas, which measured
  10.7k to 19k tokens on a one-word prompt.
- **Unsupported request fields.** `response_format` is not passed to agy.
- **Cost.** Every router call is a fresh agy process and session given the full
  flattened history. Each round trip of a tool loop therefore pays agy's
  start-up (about 2s for `session/new`) before the model runs.

## Quota

ACP has no quota method, so the worker runs `agy usage --json` (read-only,
about 3 s, needs the network). It reports agy's limits per model group,
"Gemini Models" and "Claude and GPT models" (bucket ids `gemini-*` and
`3p-*`). Each group has a five-hour and a weekly window, with the fraction left
and the reset time (none while the window is idle).

- **How it runs.** Like `agy models`: the allowlisted environment, its own
  process group, killed after 15 s or on shutdown.
- **When.** The worker keeps one reading and reads in the background, one read
  at a time. `status` starts a read when there is none or it is over 5 minutes
  old. **Check again** and a turn that hit the quota start one when the last is
  over a minute old or failed.
- **Which group a turn spends.** The Gemini group when the model id starts with
  `gemini`, or is `default` (agy's default is a Gemini model). Otherwise the
  Claude and GPT group.

## Account

The worker holds the account family `antigravity`: the functions
`provider::antigravity::accounts::*`, internal and denied to agents, built with
[`crates/harness-accounts`](../crates/harness-accounts). They are for the
harness worker, which lists the family under `harness::accounts::*` with its
next version; until then clients can't reach it. agy has one sign-in per user of
the computer, so there is one account, `default`: it can't be added, renamed or
made the default, and removing it signs agy out.

| Need | agy command (checked with 1.6.1) |
|---|---|
| Sign in | `agy login --no-browser`, in a hidden terminal |
| Who is signed in | `agy login --status` |
| Sign out | `agy logout` |
| Usage | `agy usage --json`: the [quota](#quota) reading, at most every 5 minutes, or once a minute on a refresh |

- **Signing in** is `paste_code`: agy prints a page of Google's, the person
  signs in there in their own browser and pastes back the code it shows, or
  that page's whole address. agy waits 5 minutes for it, and ends on a code
  Google refuses: both need a new link. What can't be a code never reaches it.
- **Plans.** agy then asks for the account's plan. A single one is chosen for
  the person. With several, or a question the worker doesn't know, the sign-in
  fails and says to run `agy login` in a terminal. agy saves nothing before the
  plan is chosen: whoever was signed in still is.
- **Where the sign-in is.** Linux: the keyring (Secret Service). Where there
  is none, or it is locked or doesn't answer (a server, a container), agy uses
  `~/.gemini/antigravity-cli/antigravity-oauth-token-unified` by itself. macOS:
  the Keychain. The worker never reads either. When agy couldn't open the
  keyring, or Google couldn't be reached, the account keeps what was last
  known: it isn't told as signed out.
- **Who is signed in** is asked whenever the last answer is over 5 seconds old
  (0.2 to 0.5 s each), so a sign-in made in a terminal shows. The quota goes
  with its account: one read while somebody else signed in, or before anyone was
  found, is dropped. After a sign-in or a sign-out here the models are listed
  again.
- **Signing out** counts only once `agy login --status` says so.
- **Another sign-in mode.** With a Gemini API key the account is `ready`, with
  no usage, and agy refuses to sign out.
- **agy older than 1.5.28** has no `agy login`: signing in says to run
  `agy update`, and turns work as before.

## Run

Requires an installed, signed-in `agy` ([Setup](#setup)) on the same machine.
Without agy the worker still starts and registers its functions; turns then
fail with the install instructions, and the setup screen shows step 1 as not
done.

```sh
cargo run --release -- --url ws://127.0.0.1:49134
```

`iii.worker.yaml` gives a supervisor the same thing: `cargo build --release`,
then `./target/release/provider-antigravity`. Stop it with SIGINT or SIGTERM:
it aborts the turns in flight, waits up to 5s for them to report, and exits
within 8s.

## Build

```sh
cargo build --release
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
```

The release binary is the whole artifact: the worker, the MCP stub
(`mcp-stub` subcommand) and the ADE screen (`assets/`, embedded at build time).
Published builds cover macOS and Linux only, where agy runs.

`--url` sets the engine URL. Without it: `III_URL`, then `III_ENGINE_URL`,
then `ws://127.0.0.1:49134`.

| Env var | Purpose |
|---|---|
| `AGY_BIN` | agy binary, used when the saved `agy_bin` setting is empty. Default: `~/.local/bin/agy`, then `agy` on `PATH` |
| `III_CONFIG_NAME` | id of the configuration entry. Compose sets it (`<namespace>-provider-antigravity`); default `provider-antigravity` |
| `III_URL` | engine URL when `--url` is not given. Compose sets it |
| `III_ENGINE_URL` | engine URL when neither `--url` nor `III_URL` is given |
| `RUST_LOG` | log filter. Default `info` |

agy runs with only these variables from the worker's environment:

| Passed to agy | Why |
|---|---|
| `HOME`, `PATH`, `USER`, `LOGNAME`, `SHELL`, `TERM`, `TMPDIR`, `LANG`, `LC_ALL`, `LC_CTYPE`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_RUNTIME_DIR` | Home, locale, temp |
| `DBUS_SESSION_BUS_ADDRESS` | The keyring on Linux (Secret Service over D-Bus), where agy keeps its sign-in |
| `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL` | Gemini API key sign-in |
| `AGY_ADC_AUTH`, `GOOGLE_CLOUD_PROJECT`, `GOOGLE_CLOUD_LOCATION`, `GOOGLE_CLOUD_QUOTA_PROJECT`, `GOOGLE_APPLICATION_CREDENTIALS` | Application Default Credentials sign-in |
| `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY` (and in lower case) | The way out, behind a proxy. A password in its address reaches agy too |
| `SSL_CERT_FILE`, `SSL_CERT_DIR`, `NODE_EXTRA_CA_CERTS`, `CURL_CA_BUNDLE`, `REQUESTS_CA_BUNDLE` | The certificates to trust, where that proxy opens TLS |

The worker must run on the host (`path://` in compose, no `base_image`) so it
can reach `agy` and its sign-in (the keyring and `~/.gemini`).

## Configuration

The worker creates a configuration entry named **Antigravity**, with
`metadata.ui_form: provider-antigravity`, through `configuration::ensure` (a
stored value is kept). It holds one setting:

| Key | Default | Purpose |
|---|---|---|
| `agy_bin` | `""` | Absolute path of the agy binary. Empty: `AGY_BIN`, then `~/.local/bin/agy`, then `agy` on `PATH`. A non-empty value wins over `AGY_BIN`. |

A save applies with no restart. The worker observes `configuration::on-updated`
for its entry, re-reads the value, and re-lists the models with the new binary.
The binary is resolved on every turn and listing. If the configuration worker
does not answer at start, the worker runs on `AGY_BIN` and the defaults and
retries in the background (1 s, doubling to 30 s) until it answers, then applies
the saved value with no restart.

The worker injects one ADE stylesheet and one script through
`iii-console-ui` (`provider-antigravity::ui-content` behind the
`ade::ui::asset` observers). Both are hand-written files in `assets/`,
embedded in the binary, so there is no frontend build. The script registers
two forms, both led by the same setup checklist for the worker's host:

1. **Install the Antigravity CLI**: done when agy runs (path, where it came
   from, version). Otherwise the install command, with a Copy button.
2. **Sign in**: done when agy has proved it is signed in. Otherwise
   `<agy path> login` (after `<agy path> update` when agy is older than
   1.5.28), the SSH flow, and the API key and ADC alternatives. Waits for
   step 1.
3. **Models available**: done when the models are listed and registered with
   llm-router. Otherwise the listing error or the last turn error.

Below the checklist, once agy is installed, signed in and its quota read, a
**Quota** section shows each model group's 5-hour and weekly limit: the share
left as a bar, the reset time and when it was read, or why the read failed.

- **Settings > Antigravity**: the checklist, then the optional `agy_bin` field
  (Advanced) and the model list. The ADE owns the draft, validation and Save.
- **Manage models > Antigravity (CLI) > Configure**: the same checklist, read-only,
  with a link to the Settings entry. It replaces the router's generic API
  endpoint form.

This screen never runs a command or signs in for you: it shows the commands to
run in a terminal on the worker's host, then **Check again** re-lists the
models. Copy needs a secure origin; over plain http the command stays
selectable.

Two bus functions back the screen:

| Function | Returns |
|---|---|
| `provider::antigravity::status` | `host` (the worker's hostname), the binary (path, source, `agy --version`, error), `signed_in`, sign-in hints, model count, listing error, registration, last turn error, the sign-in command, and `quota`. It runs `agy --version`, starts a background `agy usage` when the quota reading is missing or stale, and never returns a token or key value. `signed_in` comes from the current binary's last model listing or a newer turn's auth failure: `null` when unknown. |
| `provider::antigravity::refresh_models` | `{count}`, after re-listing the models and re-registering with llm-router. A failed listing keeps the previous models and shows in `status`. It also starts a quota reading. Denied to agents. |

`status.quota` is the current binary's last [quota](#quota) reading, `null`
until there is one: `{read_at_ms, bin, groups: [{name, buckets: [{id, window:
"five_hour" | "week", remaining_fraction, resets_at_ms}]}], error}`.
`resets_at_ms` is `null` while the window is idle. A failed read has no groups
and agy's error (a signed-out agy says how to sign in). An answer without a
five-hour or weekly limit is a failed read.

The sign-in hints in `status.credentials` follow the Antigravity docs. They only
describe how agy may be signed in; `signed_in` is the truth.

| Hint | True when |
|---|---|
| `token_file` | `antigravity-oauth-token` or `antigravity-oauth-token-unified` exists in `~/.gemini/antigravity-cli` (never read) |
| `api_key` | `settings.json` there has `"modelProvider": "gemini"` (only that key is read) and `GEMINI_API_KEY` is set for the worker |
| `adc` | `AGY_ADC_AUTH=true` for the worker |

## Security

- The ADE on `0.0.0.0` has no auth: anyone who reaches it can open these
  screens and the rest of the console.
- The agy path setting is a code-execution route: whoever can save it picks
  the binary the worker runs on every turn and listing. Keep the ADE off
  untrusted networks.

## Code

- `src/main.rs`: the CLI, boot order and shutdown.
- `src/acp.rs`: the ACP transport (one turn against a fresh `agy acp`).
- `src/mcp_stub.rs`: the stub MCP server that declares the caller's functions.
- `src/antigravity.rs`: agy specifics (binary, environment, models, efforts,
  errors, quota, probe, session cleanup).
- `src/prompt.rs`: the conversation flattened into one ACP prompt, and the
  host instructions.
- `src/frames.rs`: router stream frames.
- `src/provider.rs`: llm-router plumbing, `status`, `refresh_models` and the
  quota reading.
- `src/accounts.rs`: agy's account, its sign-in and its usage.
- `src/configuration.rs`, `src/ui.rs`, `assets/`: the setting and the ADE
  screens.
- `tests/fixtures/`: `fake-agy.mjs`, `fake-agy-signed-out.mjs` and
  `fake-agy-account.mjs` (its sign-in), test doubles of agy, `agy-usage.json`,
  a real `agy usage --json` answer (agy 1.5.22), and `render-page.mjs`, which
  renders the served page for `tests/ui.rs` (the scripts need Node).
