# mcp-client

Connects to the MCP servers you configure, over Streamable HTTP or as local stdio processes, and registers each server's tools, resources and prompts as iii functions named `mcp::<server>::<tool>`. The worker signs in to a server with an API key, client credentials or a browser sign-in. The MCP client page in the console adds, imports, tests and fixes servers, and decides what agents may call without asking. A credential is never written into the configuration: it is always a `secret://` or `env://` reference, read through the secrets worker.

## Install

```bash
iii call compose::add worker=mcp-client
```

It needs the `configuration` and `secrets` workers. Keep the Compose service named `mcp-client`: that is the name secrets are shared with, so under any other name every `secret://` read is refused.

## Quickstart

Linear with an API key.

```bash
# 1. With LINEAR_API_KEY=<your key> in the project's .env, store it for this worker.
iii call secrets::import --json '{"name": "LINEAR_API_KEY", "source": "dotenv", "consumers": ["mcp-client"]}' \
  manager_token="$(cat ~/.config/iii/secrets/manager.token)"
```

```json
{"name": "LINEAR_API_KEY", "ref": "secret://LINEAR_API_KEY", "consumers": ["mcp-client"], …}
```

```bash
# 2. Add the server.
iii call configuration::set --json '{"id": "default-mcp-client", "value": {"mcpServers": {"linear": {
  "type": "http", "url": "https://mcp.linear.app/mcp",
  "auth": {"type": "bearer", "token": "secret://LINEAR_API_KEY"}}}}}'
```

```json
{"new_value": {"mcpServers": {"linear": {…}}}, "old_value": {"mcpServers": {}}}
```

Under Compose the configuration id is `<namespace>-mcp-client`, the name Compose puts in `III_CONFIG_NAME` (`default-mcp-client` in the default namespace); `iii call configuration::list` shows it.

```bash
# 3. Approve it: until then nothing connects and the key is not read.
iii call mcp-client::servers::approve --json '{"server": "linear"}'
```

```json
{"approved": true}
```

```bash
# 4. Call a tool.
iii call mcp::linear::get_user --json '{"query": "me"}'
```

```json
{"content": [{"type": "text", "text": "{\"id\": \"…\", \"name\": \"…\", …}"}]}
```

`mcp-client::servers::list` shows each server's `state`, `stage` and `error`.

With an API key Linear offers no `whoami` tool: `get_user` with `"me"` reads the key's own user.

## Configuration

The worker reads one configuration entry: the name in `III_CONFIG_NAME` (under Compose `<namespace>-mcp-client`, e.g. `default-mcp-client`), or `mcp-client` when the worker runs alone. Its value is the map other MCP clients use:

```json
{"mcpServers": {"<name>": {"type": "http", "url": "https://…", "headers": {}, "auth": {}}}}
```

A server name matches `^[a-z0-9][a-z0-9-]{0,23}$`. Each entry is checked on its own: a bad entry stops only that server. The fields this release reads:

| Field | Meaning |
|---|---|
| `type` | `http`; `streamable-http` is read as `http`. Optional when `url` is set. `sse` and `ws` are a config error. |
| `url` | The endpoint: `https`, or `http` on a loopback host. No user or password in it, and no query parameter whose name looks like a secret. When the URL itself carries a key, make the whole URL a reference. |
| `headers` | Header name to value, a literal or a reference. The value of a header whose name looks like a credential (`Authorization`, `Cookie`, or a name with a part such as `KEY`, `TOKEN`, `SECRET`, `PASSWORD` or `AUTH`) must be a reference. `Host`, `Content-Length`, `Content-Type`, `Accept`, `Last-Event-ID` and `Mcp-*` are refused, and `Authorization` cannot be set together with `auth`. |
| `auth` | `bearer`, `client_credentials` or `oauth`: see Authentication below. Without `auth` the worker sends no credential, and asks for a sign-in if the server wants one. |
| `disabled` | `true` keeps the entry but connects nothing and registers nothing. |

An entry with `command` instead of `url` runs a local process: see stdio servers below.

Beside `mcpServers` the value may hold `answer_first`, the functions that see a server's form before a person does: see [Functions that are asked first](#functions-that-are-asked-first).

**References.** `secret://NAME` reads the vault; `env://NAME` reads the secrets worker's env store (the project's `.env`, or the secrets worker's own environment). `NAME` matches `^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`. A reference is the whole value, never part of a longer string: `"Bearer secret://X"` is a literal, and a literal is refused where a credential belongs. The secret must be shared with `mcp-client` (`"consumers": ["mcp-client"]`).

`${VAR}` is rejected anywhere in an entry: write `env://VAR` instead. Unknown fields are ignored, and `mcp-client::config::validate` reports each one as a warning, so an entry copied from another client still loads. `headersHelper` is never run.

**States.** Each server reports a `state`, the `stage` it is at or stopped at (`config`, `approval`, `secret`, `connect`, `authorize`, `tools`), and an `error` with a `code` and a `message`.

| State | Meaning | Left when |
|---|---|---|
| `disabled` | `disabled: true` | the entry changes |
| `config_error` | The entry is invalid, or a reference cannot be read | the entry or the secret changes |
| `unapproved` | The entry is not the one an operator approved | `mcp-client::servers::approve`, or the entry changes |
| `connecting` | Connect, handshake or tool listing in progress | by itself |
| `ready` | Tools listed and registered | |
| `unavailable` | Network failure, failed handshake, or the session ended | by itself: retried with backoff |
| `auth_failed` | The server rejected the credential | the secret or the entry changes, or `mcp-client::servers::reconnect` |
| `needs_login` | The server asks for a sign-in, or its stored session ended or was signed out | a sign-in finishes, or the entry changes |

A server that leaves `ready` keeps its functions registered. Until it is back, a call answers `` `<server>` MCP unavailable (`<state>`) `` with how long it has been so.

**Protocol version.** An http server is asked with `server/discover` whether it speaks MCP 2026-07-28, and is spoken to in it when it does. Any other server gets the `initialize` it always got. So does one that has not answered within 3 s: once it took the `initialize` it is not asked again until Reconnect or a change of its entry, and if it refused it, the next try waits longer for its answer. One that answered `server/discover` before and now reports an internal error counts as down and is tried again, until Reconnect, a sign-in or a changed secret starts afresh. A stdio server always gets the `initialize`.

**Fixed limits**, none configurable: 120 s per call, after which the outcome is unknown; 120 KiB per result's `content`, longer text is cut and ends with a hint to narrow the query (a tool with a view or an `outputSchema` may add `structuredContent` and `_meta`, see [Views and typed results](#views-and-typed-results)); reconnect backoff from 1 s, doubling to 60 s.

## Selecting a console account

Each row of `mcp-client::servers::list` has a `manual` flag. For a manual
HTTP entry, `login::start`, `login::sign-out` and `servers::reconnect`
also accept `{manual_server, manual_fingerprint}` instead of `{server}`.
Use the name and fingerprint from that row. The worker checks the current
configuration, ownership, approval and enabled state before acting.
Do not include `server` or retry without the fingerprint on an older worker.
A server that requested OAuth can sign in without changing its configuration.

## Managed OAuth accounts

To let another worker add an account without replacing the console's
`mcpServers` map, set `III_MCP_CLIENT_MANAGERS` on mcp-client and restart.
For example, this permits the worker named `accounts` to manage entries
such as `books-personal` at one fixed service.

```json
{"accounts":{"books-":"https://books.example.com/mcp"}}
```

Use distinct, non-overlapping prefixes ending in a hyphen. The suffix must
begin with a lower-case letter or digit and the complete name must fit in
24 characters. Use HTTPS without user information, query or fragment.
Loopback HTTP on 127.0.0.1 is available for local testing. The default
permits no managers. Enable this only on an engine where registered worker
names are trusted. The engine must identify the direct calling worker.
Observer activations cannot manage accounts.

The URL form uses discovery for scope selection. To limit a service to
specific scopes, use a template in place of the URL.

```json
{"accounts":{"books-":{"url":"https://books.example.com/mcp","auth":{"scopes":["books:read"]}}}}
```

Use a nonempty list of distinct OAuth scope tokens. Include `offline_access`
only when intended. To require a client metadata document, also set
`auth.client_metadata_url` to its HTTPS URL. An issuer without document
support cannot use this template. Registration and sign-in use the named
scopes in order. A token that reports additional scopes is refused, including
on refresh. An omitted scope follows the OAuth rule that the requested
scopes were granted.

1. Validate the entry with `mcp-client::config::validate`. For a URL the
   entry is `{"type":"http","url":"https://books.example.com/mcp","auth":{"type":"oauth"}}`
   with the configured URL. For a template, include its exact options in
   `auth`. Keep the fingerprint for this name.
2. Call `mcp-client::managed::put` with `{server, entry, fingerprint}`. It
   returns `{server, fingerprint, created}`. Repeating the same request
   returns `created: false`. It never approves a new account. Check that the
   deployment's agent policy covers the new tools before approving.
3. The same worker calls `mcp-client::servers::approve` with both `server`
   and `fingerprint`, then `mcp-client::login::start` with `{server}`.
   Use the HTTP callback. Pasting the callback into `login::complete`
   is supported only for manual accounts.
4. Join `mcp-client::managed::list` (`{}`) to `mcp-client::servers::list` by
   name. The first returns only the calling worker's entries as
   `{servers: [{server, fingerprint, conflict, stale}], templates: [{prefix, entry}]}`.
   Each template contains the complete entry to validate. A console entry of the
   same name blocks both entries. Resolve the collision in the console
   before continuing. Manual settings are never adopted or edited.
5. Call `mcp-client::managed::remove` with `{server, fingerprint}`. It
   signs out and forgets approval before removing the record. A failed
   write can leave the account signed out. Retry with the same fingerprint.
   An unused name returns `{removed: false}`. A name
   occupied by a manual account always returns `MANUAL_CONFLICT`.

Changing a template suspends affected accounts. They remain listed as
`stale`. To reconnect at the same URL with explicit scopes, repeat the
steps above. Replacing the entry clears its old sign-in and approval.
To change the URL or return to discovery, remove the old entry by its
saved fingerprint first. A failed replacement may require a new sign-in.

The three managed operations return `{error: {code}}` on refusal.
`MANUAL_CONFLICT` indicates a console entry, `NOT_OWNER` a missing grant,
`FINGERPRINT_MISMATCH` a different entry, `INVALID_ENTRY` an unsupported
shape or name and `UNAVAILABLE` an unreadable or concurrently changed
store. Never fall back to replacing the console configuration.

The worker stores its versioned registry in `MCP_CLIENT_MANAGED` using
the vault's compare-and-set. Managed sessions use a separate
`MCP_CLIENT__<SERVER>_OAUTH` slot (two underscores before the server)
and a separate approval key. Sign-out clears the stored credentials and
retains the empty record. A build without this feature ignores the registry.
Remove accounts before retiring a manager. Otherwise its records remain
dormant. The console can use those names with separate credentials. To clear
the old records, restore the original manager and prefix first.

### Read a tool on one sign-in

Set `III_MCP_CLIENT_BINDING_READERS` to a JSON array of trusted broker
worker names. It defaults to `[]`. Every listed broker can read bindings
and invoke marked tools across **all** managed entries. A manager can read
bindings for its own entries. Being a manager alone grants no invoke access.

The broker enforces the person's grant, account scope and reviewed list of
tools. A server's read-only annotation is only a hint. Keep the underlying
`mcp::<server>::*` functions and these internal calls inaccessible to agents.
The existing direct tools do not consult this broker.

1. At grant time, call `mcp-client::managed::binding` with `{server}`.
   Keep `{server, fingerprint, signed_in, generation, identity}`. Grant only
   when signed in with a generation. A generation is 32 lowercase hexadecimal
   characters attached to the stored session. It survives token refresh
   and restart. A new sign-in always needs a fresh grant, even for the same
   person. Identity is null. An older managed session gets a new generation
   on restore. Grant access separately.
2. The broker calls `mcp-client::managed::invoke` with
   `{server, tool, arguments, expect: {fingerprint, generation, identity: null}}`.
   Take the server and expectations from the grant. Only a currently listed
   model-visible tool marked `readOnlyHint: true` can run. View metadata stays
   out of the result. The worker
   compares the exact session at dispatch, calls that peer once and returns
   `{result}`. No retry on another connection. A slow tool does not hold the account registry lock.
3. A refusal is `{error: {code}}`. Stop on `BINDING_MISMATCH` (sign-in or
   entry changed), `TOOL_REFUSED` (tool unavailable, unmarked or reported
   an error), `NOT_OWNER`, `INVALID_ENTRY` or `UNAVAILABLE`. Recheck the
   original grant before retrying.

## Authentication

An http entry authenticates in one of four ways.

**No `auth`.** Requests carry no credential. If the server answers with an OAuth sign-in challenge, as Linear does, the server goes to `needs_login` and its row on the MCP client page shows Needs sign-in.

```json
{"linear-auto": {"type": "http", "url": "https://mcp.linear.app/mcp"}}
```

**`bearer`, and secret headers.** The token is sent as `Authorization: Bearer <token>`, and a header can carry any other credential. Both are references, never literals. A changed secret reconnects the server.

```json
{"linear": {"type": "http", "url": "https://mcp.linear.app/mcp",
  "auth": {"type": "bearer", "token": "secret://LINEAR_API_KEY"}}}
```

```json
{"search": {"type": "http", "url": "https://mcp.example.com/mcp",
  "headers": {"X-API-Key": "secret://SEARCH_X_API_KEY", "X-Workspace": "acme"}}}
```

**`client_credentials`.** The worker posts `client_id`, `client_secret` and `scope` to `token_url` (https) and sends the token it gets back. `client_secret` is a reference. `scope` is one string, sent as written: Linear wants commas. When the server rejects the token, the worker gets a new one and retries once. A refused token request leaves the server `auth_failed` with the provider's reason.

```json
{"linear-app": {"type": "http", "url": "https://mcp.linear.app/mcp",
  "auth": {"type": "client_credentials", "token_url": "https://api.linear.app/oauth/token",
    "client_id": "abc123", "client_secret": "secret://LINEAR_CLIENT_SECRET", "scope": "read,write"}}}
```

**`oauth`.** Interactive sign-in. Every field is optional: `scopes` (an array; by default, what the server asks for), `client_id` and `client_secret` (a reference) for a client you registered with the provider, and `client_metadata_url` (https) for a Client ID Metadata Document. `authorize_params` adds parameters to the authorize request, from a short list only: `access_type` (`offline`) and `prompt` (`consent`, `select_account`, space-separated). Google's authorization server issues a refresh token only for `access_type=offline` (it does not list `offline_access`, which mcp-client requests by itself where a server lists it), and again on a later sign-in only with `prompt=consent`; without them a Google sign-in ends when its access token does, after about an hour. Any other name or value is refused when the entry is checked.

```json
{"compute-work": {"type": "http", "url": "https://compute.googleapis.com/mcp",
  "headers": {"x-goog-user-project": "my-project"},
  "auth": {"type": "oauth", "client_id": "123.apps.googleusercontent.com",
    "client_secret": "secret://GOOGLE_MCP_CLIENT_SECRET", "scopes": ["https://www.googleapis.com/auth/compute"],
    "authorize_params": {"access_type": "offline", "prompt": "consent"}}}}
```

```json
{"linear-me": {"type": "http", "url": "https://mcp.linear.app/mcp",
  "auth": {"type": "oauth", "scopes": ["read", "write"]}}}
```

**Signing in.** Start the sign-in on the MCP client page, or call `mcp-client::login::start` and open its `authorize_url` in a browser:

```bash
iii call mcp-client::login::start --json '{"server": "linear-me"}'
```

The sign-in waits 10 minutes; `mcp-client::login::cancel` drops it. After you sign in, the browser comes back to the callback route on the http worker, which shows the result and what to do next (connected, authorization received but connection not confirmed, access denied, or could not complete), and the server turns `ready`.

**The redirect URI to register** with a provider that needs a fixed one is `http://127.0.0.1:<http worker port>/mcp-client/oauth/callback` (or the public URL's, below), port 3111 unless the [http worker](https://github.com/iii-hq/workers/blob/main/http/README.md) is configured otherwise. `mcp-client::servers::list` returns the exact value as `callback_url`.

**When people sign in from other machines,** set `III_MCP_CLIENT_PUBLIC_URL` in the worker's environment to the origin their browsers reach the http worker at, such as `https://engine.example.com` (https, or http on a loopback host; an origin only, with no path, query, fragment, user or password). The redirect URI becomes `<that origin>/mcp-client/oauth/callback`, the browser comes straight back to the engine, and nothing is pasted. A client the worker registers for an https callback is registered as a `web` client. A value that is not such an origin stops the worker at start; an empty one counts as unset.

OAuth only takes an https redirect, or plain http on loopback, and the http worker serves plain HTTP: the origin is a TLS-terminating proxy in front of it, such as `tailscale serve` or Caddy. The provider never calls that address, only the person's browser does, so it may be one only your own network reaches: **a VPN or private network that reaches the http worker is the intended setup, not exposing port 3111 to the internet**; the [http worker](https://github.com/iii-hq/workers/blob/main/http/README.md#restricted-webhook-listener) warns against putting its main listener behind a public proxy or tunnel. If browsers must come back over a public address, set `III_MCP_CLIENT_PUBLIC_CALLBACK=on` as well, and put the proxy in front of the http worker's restricted listener (`webhook_listener`, port 3112 by default) instead: the worker opts its callback route in there (`public_webhook`), so that listener serves `GET /mcp-client/oauth/callback` and nothing else of this worker's. The switch is ignored, with a warning, while `III_MCP_CLIENT_PUBLIC_URL` is not set, since no sign-in would come back through it; with `webhook_listener` off it has nothing to open.

A server that signs in with a `client_id` you registered, or a `client_metadata_url` document, needs the new address added to that registration or document; dynamic registration picks it up by itself.

**When the browser is on another machine** and no public URL is set, it cannot reach that address. Sign in anyway, then paste the whole address the browser ended on into the MCP client page, or call:

```bash
iii call mcp-client::login::complete --json '{"callback_url": "<the address the browser ended on>"}'
```

The same path works when the http worker is not installed. The worker then logs one warning 30 s after it starts, and the route comes up if the http worker starts later.

**Client credentials warnings.**

- Keep the `scope` string identical everywhere.
- Never use one Linear OAuth application for both `client_credentials` and browser sign-in: a client credentials request replaces that application's authorization-code installation.

**What is stored, and where.**

- A signed-in session is one vault secret per server, `MCP_CLIENT_<SERVER>_OAUTH` (the server name upper-cased, `-` as `_`), readable only by `mcp-client`. It holds an id of the sign-in, `generation`, that a token refresh keeps and a new sign-in replaces: a connection made with one sign-in never uses the tokens of another. A `client_credentials` token is never stored: it stays in the worker's memory.
- Sign out (`mcp-client::login::sign-out`) clears the stored session. It does not revoke it at the provider.
- Removing a server clears its session; disabling it does not.
- Without `client_id` or `client_metadata_url`, each sign-in registers a new client with the provider.

**The callback route is reachable from the network** when the http worker binds `0.0.0.0`, its default. That grants nothing: a request does something only with the `state` of a sign-in this worker started less than 10 minutes ago, and the code it carries is useless without a verifier that never leaves this worker's memory. A wrong or missing `state` consumes nothing. Every request gets one of four fixed pages, none of which repeats anything from the request or is cached; a wrong, missing, expired or reused `state` gets the same generic one. The route answers within 20 s of the request unless the provider's token endpoint is slower; a connection still starting then is reported as not confirmed. The redirect URI names `127.0.0.1`, or the public URL when `III_MCP_CLIENT_PUBLIC_URL` is set. With `III_MCP_CLIENT_PUBLIC_CALLBACK=on` the same route is also on the restricted listener, the only route of this worker there.

## stdio servers

An entry with `command`, and optionally `args`, `env` and `cwd`, starts a local MCP server and talks to it over its stdin and stdout.

- The command runs directly, never through a shell. It is looked up on the child's `PATH`: the worker's, or the entry's own `env.PATH` when it sets one. A command with a slash is used as a path. An `npx` server needs Node where the worker runs.
- The confirm before a stdio entry runs shows the whole start: its directory, its environment as written, and the command line, quoted as a shell would need it.
- The child's environment is cleared. It holds only `HOME`, `LOGNAME`, `PATH`, `SHELL`, `TERM`, `USER`, `LANG`, `LC_ALL` and `TMPDIR` from the worker (on Windows `APPDATA`, `HOMEDRIVE`, `HOMEPATH`, `LOCALAPPDATA`, `PATH`, `PROCESSOR_ARCHITECTURE`, `SYSTEMDRIVE`, `SYSTEMROOT`, `TEMP`, `USERNAME` and `USERPROFILE`), plus the entry's `env`, whose values may be references.
- An `args` item that is a reference is resolved into the command line, where anyone who can list the host's processes can read it. Pass a secret through `env` instead.
- A failed start (the process cannot be spawned, exits, or fails its handshake or first listing before 60 s of `ready`) is retried after 1 s, doubling to 60 s. After five failed starts in ten minutes the next try waits five minutes; as those failures age past ten minutes the 60 s wait comes back. 60 s of `ready` or `mcp-client::servers::reconnect` resets both.
- The last 500 stderr lines, each cut at 4 KiB, are kept with the entry's secrets replaced by `[redacted]`. `mcp-client::process::logs` returns them, and `mcp-client::servers::list` shows the process under `process`: its pid, its last exit, the failed starts counted against the budget and the time of the next start.
- `III_MCP_CLIENT_STDIO=off` in the worker's environment rejects every stdio entry as `config_error`.
- The children are not killed when the worker itself is SIGKILLed. A server that exits when its stdin closes goes with it; any other keeps running until it is stopped by hand.

## Views and typed results

The worker announces the [MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview) extension (`io.modelcontextprotocol/ui`), so a server offers its tools' views.

- A tool's `_meta.ui` becomes the function's metadata `ui`, as the server wrote it (`resourceUri`, a `ui://` address, and `visibility`); the older flat `ui/resourceUri` is read too. A tool with a view also gets `ui_read`, naming the function that hands the view out.
- A server with a view gets `mcp::<server>::ui::read` (metadata `internal: true`): given a `ui://` address, it answers `{uri, mimeType, text, _meta}` with the view's whole HTML, up to 5 MiB, and refuses anything that is not `text/html;profile=mcp-app`. It is for whatever shows views to people, an MCP door or a page; agents read resources with `resources::read`.
- A tool with a view, or with an `outputSchema`, keeps its result's `structuredContent` beside `content` (unless it already became the text, when `content` was empty); a tool with `_meta.ui` (a view, or a tool its views call) also keeps the result's `_meta`. Each only when it fits in 120 KiB and the whole result stays within what the harness hands an agent (256 KiB, counting `content` twice); otherwise it is left out and `content` alone goes on. Other tools' results are as before. The model reads `content` only: a result whose `content` would be empty beside kept data gets the text block an empty result has always rendered as, so `structuredContent` and `_meta` reach a view without reaching the model.
- A tool with an `outputSchema` has it as the `structuredContent` of its `response_format`, its `$defs` or `definitions` moved to the root; a schema that refers to its own root (`#`, `#/properties/...`) keeps the plain `{content}` format, since those references would point at the response once nested.

- A tool the server marks for its views only (`visibility` without `model`) is registered `internal: true`, so agents' tool lists leave it out, as MCP Apps hosts keep it from the model; whatever shows the views still finds it.

The worker does not show views itself.

## Calls that wait for a person

A server may want a person to approve or complete a tool call before it runs, as Google's Workspace servers do for sending mail, sharing and trashing. In MCP 2026-07-28 it then answers the call with a form (`input_required`), and the client repeats the call with the person's answer.

- A server that speaks MCP 2026-07-28 (see [Configuration](#configuration)) is told that the worker shows forms. No other server is.
- A call that needs a form returns an error at once: `waiting_for_person: nothing was done yet`. The form waits on the MCP client page. The worker never answers it by itself, and an agent cannot; a function you name in `answer_first` can (see below).
- `mcp-client::forms::list` returns the open forms. `mcp-client::forms::answer` takes `{id, action, content}`: `accept` with the values as `content.<part>.<field>`, checked against the form, or `decline` or `cancel` without them.

```bash
iii call mcp-client::forms::answer --json '{"id": "<id>", "action": "accept", "content": {"approval_choice": {"approval_choice": "ALLOW_ONCE"}}}'
```

```json
{"outcome": "done", "message": null, "result": {"content": [{"type": "text", "text": "…"}]}}
```

- An answer goes out with the call's own arguments, only as the account that was asked, and never to a server that is connected without forms by then: it would take the answer, a refusal too, for the bare call. The server reads it once at most: it is sent again only after a 401, with the credential renewed, as any call is.
- `outcome` is `done`, `failed`, `asked_again` (the server wants one more form, five at most for one call), `not_sent` (the answer did nothing; `message` says why and whether the form stays open) or `unknown`: the answer went out and no usable reply came within 120 s, or the server answered 429. Check before calling the tool again; the worker does not.
- A form is dropped when the entry changes, is removed or loses its approval, when a value behind one of its references changes, when someone signs out, and when a new sign-in succeeds, whoever signs in. A sign-in that is started, cancelled or refused drops nothing, and neither does a reconnect. When the vault does not say whether it stored a new session, the server connects again and goes by what the vault holds.
- The same call made again while its form is open (same tool, same arguments) is not sent to the server and opens no second form: it answers `waiting_for_person` too, or `waiting_for_outcome` while an answer is on its way.
- When the call came from a chat, the chat is told that the form was answered and how the call ended, or that it expired or was dropped, in this worker's own words. While no harness is there to take that message, the worker tries again for about twelve minutes, from memory. The result itself goes to whoever answered and is not kept: the page shows it until it is closed or reloaded.
- The worker's log keeps each answer: a line with the outcome `sending` before it goes out, and one with what came of it. Both have the form's id, the server, the tool, the stored sign-in's id where there is one, the action, and `by`, the connection the answer came through as the engine names it. No person is named: the MCP client page is `browser:` and a random id. `sending` without a second line means that the worker died and the outcome is unknown; a second line alone, that nothing was sent. Nothing of the arguments, the form or the values is in them. They are at level `info`, so `RUST_LOG=warn` leaves them out.
- Forms are kept in the worker's memory only, 20 per server at most, for seven days by the clock. A restart loses them, and the call has to be made again.
- The forms of a managed account are listed for, and answered by, the worker that manages it alone. The MCP client page does not show them.
- `mcp-client::on-forms-changed` is raised when a form opens and when it is answered, expires or is dropped, with its id, server and tool and nothing it says.
- Text, choices, several choices, numbers, whole numbers and yes/no fields are supported. A request to open a web page, a field of another kind and a server that only asks for the call to be repeated later are refused with the reason. A default the server suggests is not shown. A choice the server describes in a way this client cannot read, such as values that are not text or options without titles, is shown as a plain field. The server still checks the answer.
- `mcp-client::managed::invoke` never waits for a person: it answers `TOOL_REFUSED`.

### Functions that are asked first

`answer_first` in this worker's configuration entry names functions that get a server's form before a person is asked. Each may decline it, answer it or leave it to the person. Without the list, or with an empty one, every form waits for a person.

```json
{"mcpServers": {…}, "answer_first": [
  {"function_id": "policy::outgoing-mail", "servers": ["google-mail"], "tools": ["send_message"], "may_answer": true, "timeout_ms": 2000}
]}
```

**None of it counts until a person approved the list**, as with a server's entry: whoever may write the configuration must not name the function that says yes in your place. Read the list with its fingerprint, then approve exactly that one:

```bash
iii call mcp-client::answer-first::get
iii call mcp-client::answer-first::approve --json '{"fingerprint": "<fingerprint>"}'
```

A changed list has to be approved again, and one that was taken out loses its approval. Until then every form waits for a person, and the worker's log says so. The approval stands with those of the servers in the vault secret `MCP_CLIENT_APPROVALS`.

| Field | Meaning |
|---|---|
| `function_id` | The function to call, in this worker's namespace. Not an `mcp::*` or `mcp-client::*` function. |
| `servers` | Only the forms of these servers; `*` stands for any text. Without it, those of every server in `mcpServers`. |
| `tools` | Only the forms of these tools, by the name the server gives them; `*` stands for any text. Without it, those of every tool. |
| `may_answer` | `true` lets the function accept a form. It needs `servers` and `tools` with exact names (no `*`), so the list you approve says which actions may run without you, and a tool the server adds later isn't one of them. By default it can only decline, and an `accept` leaves the form to the person. |
| `timeout_ms` | How long it has, 5000 by default and 30000 at most. |

All functions that match are called at the same time with `{server, tool, parts}`, where `parts` has the texts and fields as `mcp-client::forms::list` shows them. The call's arguments are not in it. The answer is `{action, content, reason}`:

- `decline` ends the call: the server is told, and the caller gets the function's id and its `reason`, cut at 500 characters.
- `ask` leaves the form to the person. So does no answer, an error, a late answer and one that cannot be read.
- `accept` takes the values as `content.<part>.<field>`, as `mcp-client::forms::answer` does, and they are checked the same way. Values that do not fit leave the form to the person.
- Of several answers a `decline` counts first, then an `ask`, then an `accept`. Two that accept with different values leave the form to the person.
- A form that seems to be about a sign-in or a secret is never accepted by a function, only declined. This goes by words such as "password", "token" or "sign in" in its texts and field names, so it can miss one.

When a function answers, no form opens, `mcp-client::on-forms-changed` is not raised, and the tool call returns what the server says to it, like any other call. A further form of the same call goes to the functions first too, also when a person answered the one before. If the server is not connected any more, an `accept` leaves the form to the person. If it turns the answer away unread, the call fails and nothing was done. The log has the same two lines as for a person's answer, with `function` and its id in place of `by`; a form that never opened has an id there that is listed nowhere.

A list with a mistake in it, such as an unknown field, is not used at all: the worker logs an error and every form waits for a person. Every other change takes effect once it is approved and reconnects nothing; a function taken off the list is asked no more at once. The forms of managed accounts are never sent to these functions.

Name only functions of workers you run yourself: a function with `may_answer` answers in your place.

## Resources and prompts

- A server that advertises `resources` gets `mcp::<server>::resources::list` and `mcp::<server>::resources::read`, and `mcp::<server>::resources::templates` when it lists a resource template.
- A server that advertises `prompts` gets one `mcp::<server>::prompts::<prompt>` per prompt. Every argument is a string; a number or a boolean is sent as its text.
- `list` and `templates` return one server page per call. To get the next page, pass the `next_cursor` of the last one as `cursor`.
- Results are capped at 120 KiB. A read is cut. A page drops its descriptions first, then its last items, and says `truncated: true`. A prompt drops its later messages and says how many.
- A prompt whose name cannot be a function id is skipped and shown with the reason under `skipped` in `mcp-client::servers::list` and on the MCP client page.
- Subscriptions, argument completion and template expansion are not supported. To read from a template, fill in its variables yourself and read the uri.
- A failed prompt or template listing keeps the functions of that kind as they were, shows the error under `list_errors` and leaves the server `ready`.
- Resource bodies and prompt messages are untrusted text from the server, like tool results.

## The page

The worker adds an MCP client page to the console (served through the [ade worker](https://github.com/iii-hq/workers/blob/main/ade/README.md)). It edits the same configuration entry as the CLI and saves through the same validate, confirm and approve steps.

The page has three columns, and their heads spell the function id: `mcp::` over the servers, `linear::` over the selected server, `list_issues` over the selected function. The path an operator clicks is the id an agent calls.

| Column | Shows | Answers |
|---|---|---|
| 1, `mcp::` | Every configured server with a state dot, one line of state (`mcp.linear.app · API key`, `stdio · pid 48213`, "Needs sign-in"), and its tool count or the one action that fixes it | Which servers work, and what to do about each one that does not |
| 2, `<server>::` | The pinned rows Forms (while a call waits for a person), Connection, Process (stdio only) and Agent access, then the groups Tools, Resources and Prompts with a search field and a count. A tool that writes carries a "Writes" or "Destructive" chip. | What the server offers, under which ids, and what agents may call on it without asking |
| 3, `<function>` | The selected function's description, its inputs and a Test tab, or the selected pinned row's view | What a function does, and what it returns for real inputs |

**Test** calls the real `mcp::*` function. Run tool sends the form's payload; a tool that writes asks first, with the payload shown, and the note under the button says whether the server marked the tool or its name was guessed. The result shows its time, size and blocks, with the raw reply behind a disclosure. Under it, a CLI line with the same payload (`iii call mcp::linear::list_issues limit=5`) copies to the clipboard. `resources::read` replaces the form with a uri field and a picker over `resources::list`; a template puts its text into the field with the first `{variable}` selected for you to fill in. A prompt shows its arguments as a form, and Get prompt shows the messages with their roles. Mod+Enter runs all three.

**When a call waits for a person**, the server's row in column 1 carries Answer with the number of its forms, and the status bar counts all that can still be answered. The form's own choices are its buttons when it asks one thing; otherwise its fields are filled in and sent. None is chosen in advance, and Decline is always there. What the call returned then shows in place of the form. The server's own words are shown as plain text.

**When a server is broken**, its row in column 1 carries the one next step: Sign in, Update key, Share, Fix, Retry, Restart, Review or Turn on. Pressing it selects the server and its Connection view in column 3, where the stage track (Config, Approval, Secret, Connect, Authorize, Tools) shows how far the connection got. Column 2 says what is wrong in a panel above Connection, with the worker's own error text. A ready server whose approval-gate rules let an agent run one of its writes without asking carries Review access instead, which opens its Agent access view. A stdio server's Process view shows the command line, the restarts against the budget, the last exit and the redacted stderr tail.

## Import

Import, in the page header, reads a config pasted or opened from another MCP client. Parsing runs in the page and executes nothing. The source is found by the shape of the text:

| Root shape | Source |
|---|---|
| `mcpServers` object | Claude Code, Claude Desktop, Cursor, Windsurf, Gemini CLI, VS Code portable |
| `servers` (plus `inputs`) | VS Code editor format |
| `context_servers` | Zed |
| `mcpServers` array of entries with `name` | ACP |
| `remotes` / `packages` | MCP registry `server.json`: remotes only |
| One entry with `command` or `url` | a single server; asks for a name |
| A bare name-to-entry map | accepted |
| Text starting with `[mcp_servers.` | Codex TOML, which is not parsed: "Paste JSON, or add the server by hand" |

References are rewritten into the two forms this worker reads, because the configuration worker would expand `${VAR}` into plain text:

| Pasted form | Becomes |
|---|---|
| `${VAR}`, `${env:VAR}`, Gemini `$VAR` and `%VAR%` (env block), a Codex env-var-name field, as the whole value | `env://VAR` |
| `${VAR:-default}` as the whole value | `env://VAR`; the preview says the default was dropped |
| `Authorization: Bearer ${VAR}` (any reference form) | `auth: {type: bearer, token: env://VAR}`; the header is removed |
| `Authorization: Bearer <literal>` | the literal goes to the vault; `auth: {type: bearer, token: secret://<SERVER>_TOKEN}` |
| Any other literal that looks like a secret | the literal goes to the vault; the field holds `secret://<SERVER>_<FIELD>` |
| A reference inside a longer string (`https://x/${TENANT}/mcp`, `--dir=${HOME}/data`) | an input labelled with the field, holding the pasted text to edit into the final value; while it is empty the row shows "Fill in <field>" |
| `${input:id}` (VS Code) | an input in the preview, labelled from `inputs[]`; masked and stored in the vault when `password: true` |
| `${workspaceFolder}`, `${userHome}`, `${CLAUDE_PROJECT_DIR}` and similar | an input labelled with the field, for the path; while it is empty the row shows "Fill in <field>" |

- A literal secret goes to the vault under `<SERVER>_<FIELD>` (upper-cased, `-` as `_`, editable in the preview), shared with `mcp-client`, and the entry holds its `secret://` reference. A name that already holds a secret another worker reads stops that row; one that only mcp-client reads is replaced, and the preview says so. It is never saved as text: if storing it fails, that server is not imported. The preview shows it only masked, as `•••••••• · 21 characters`. Secrets are found by field name and by shape. A credential in a shape the importer does not know, such as `--header=Authorization: Bearer …` or `-e NAME=value`, stays as pasted: read the preview before importing.
- `headersHelper`, `http_headers_helper`, command-type VS Code inputs and `envFile` are listed as ignored, and never run or read.
- A pasted callback port, redirect URI or callback URL belongs to the other client's sign-in and is dropped.
- SSE and WebSocket entries, and a Gemini `url` (which means SSE there), are shown as Skipped with the reason.
- Importing starts nothing by itself: each server goes through the same validate, confirm and approve steps as a save on the page, and a stdio server runs only after the confirm that names its command.

## Security

- An entry runs only after an operator approved exactly that entry. A changed entry is `unapproved` until `mcp-client::servers::approve`: nothing connects and no secret is read. Turning `disabled` on or off needs no new approval. Approvals live in the vault secret `MCP_CLIENT_APPROVALS`.
- Agents cannot call `mcp-client::*`: the harness, `fp::pipe`, `fp::batch` and `code-runner` refuse the prefix, so an agent cannot approve an entry. This is the protection. An external MCP client reaches these functions only as far as `mcp-server`'s access policy allows: keep `mcp-client::*` out of it.
- The hole: nothing refuses an agent's `secrets::set` or `configuration::set` outright. Where the approval gate runs, those calls wait for a person in `manual` and `auto` mode, and run unasked in a `full`-mode session or after someone answered "always" for them. Where no gate runs, the harness default allow `*` lets them through. Such an agent can write the approvals secret and an entry, and the approval gate's own rules. It can also give itself any secret this worker reads, a stored sign-in session among them. It can change the value behind a reference in an approved entry: a `url` reference decides where the entry's credentials go, and an `args` or `env` reference decides what runs. Such a change takes effect at once, with no new approval and no warning. Only a function it names in `answer_first` is not asked before a person approved the list.
- A change to `MCP_CLIENT_APPROVALS` that the worker did not make puts every server back to `unapproved` and logs a warning. This lasts until the worker restarts: at start it trusts what is stored.
- Inside `fp::pipe`, `fp::batch` and code-runner guest code, the approval gate sees only the outer call. Approving it, or answering "always" for it, approves every MCP write in it.
- `fp::pipe` and `fp::batch` check every `::` suffix of a step id, so an MCP tool is refused as a step when `<server>::<tool>` is itself an id `fp` refuses (the list is `forbidden_unprefixed_step` in [`fp/src/pipe.rs`](https://github.com/iii-hq/workers/blob/main/fp/src/pipe.rs)). Every tool of a server named `harness`, `configuration`, `oauth`, `router`, `provider`, `run`, `approval`, `stream`, `iii`, `hook-fanout`, `mesh-node` or `mcp-client` is refused, and every tool of `session` other than its reads. Single ids are refused too, among them `workflow::start`, `workflow-result::submit`, `state::claim-namespace`, `database` tools other than `query` while the approval gate runs, and any tool named `on-config-change`. Such a server works everywhere else: pick another name to use its tools as steps.
- Secrets never appear in the configuration, in this worker's logs and traces, in `mcp-client::servers::list` or in error texts. A URL that is a reference is shown as the reference.
- Tool descriptions, tool results, forms, resource bodies and prompt messages are untrusted text from a third party. Do not give one agent MCP tools together with shell or secret access without the [approval gate](https://github.com/iii-hq/workers/blob/main/approval-gate/README.md).
- `readOnlyHint` is the server's word. A server can mark a tool that writes as read-only, and the page then counts it among the reads. A rule is written only after a person confirms a list of every function with where its class came from, and a tool that appears later, or that a server newly marks read-only, is held until a person updates the rules.
- An allow rule stays in force until a person presses Update rules, even after the server stops marking that tool read-only. The page shows it as "1 write allowed without asking" and the worker logs one warning, but nobody is told while the page is closed.
- Writes are held for a person only where the approval gate runs; elsewhere the harness default allow `*` leaves them open, and the page says "No approval gate · writes open". `https://mcp.linear.app/mcp/readonly` is the hard switch: Linear itself serves only its read tools there, on every stack.

## Agent access

The MCP client page writes allow rules into the [approval gate](https://github.com/iii-hq/workers/blob/main/approval-gate/README.md)'s own `rules`, in its configuration entry, and only after a person clicks Allow reads, Update rules or Remove rules and confirms. Each rule names one read function by its exact id, `{"function": "mcp::linear::list_issues", "action": "allow", "rule_id": "mcp-client:mcp::linear::list_issues"}`, never a glob, so a tool the server adds later is held until a person updates the rules. Write and destructive functions get no rule: they match nothing and the gate holds them for a person. A function counts as a read when the server marks it `readOnlyHint: true`, when the server sends no annotations and its name starts with `get_`, `list_`, `search_`, `read_`, `find_` or `describe_` or is `whoami`, and for instructions, resources and prompts. The page also removes a server's rules, inside a confirm the person already answers, when the server is removed, when a new entry takes a name that still has rules, and when an entry's `url`, `command` or `args` change. These rules hold only where the approval gate runs (the last point of Security). The [`iii-permissions.yaml`](https://github.com/iii-hq/workers/blob/main/mcp-client/iii-permissions.yaml) files are documentation: no code reads them at runtime.

The rules are not out of an agent's reach. An agent's `configuration::set` on the gate's entry waits for a person in `manual` and `auto` mode, and runs unasked in a `full`-mode session or after someone answered "always" for that function. Such an agent can change these rules and every other rule of the gate. The Agent access view reads the rules the gate holds, and while it is open it asks the gate for a verdict on each function under the page's own probe session, which has no settings of its own. A read rule taken out while others stay shows as new read tools that still ask; the whole block taken out shows as "Every call asks". While the view is open, a write that the rules or the gate's default mode let through shows as an alert. A session a person put in `full` mode, and a function someone answered "always" for, are allowed by the gate's own design: the view never shows them, so a write let through that way goes unseen here.

While the approval gate is restarting, the page reads it as absent, so a save made in that moment keeps the server's rules. Open Agent access after saving during a gate restart.

A child agent that should only read takes allow `mcp::linear::*` with deny globs for the writes, such as `mcp::linear::save_*`. A child narrows its parent's allow list only to an exact id or a `<prefix>::*` glob, so a verb glob such as `mcp::linear::list_*` does not carry over to it, while a deny glob does ([harness](https://github.com/iii-hq/workers/blob/main/harness/README.md)).

By default an agent reaches every function through the harness's one `agent_call` tool, so a server's functions cost no tool tokens however many there are: every Linear tool included. Do not combine `expose: native` with allow `*`: every allowed function, each MCP tool of each server among them, then goes to the model as a tool with its schema.

## Tests on an engine

`tests/engine.rs` runs a call that waits for a person across a real engine. It connects to the engine `III_ENGINE_WS_URL` names and is skipped without one; `III_E2E_REQUIRE=1` makes it fail instead. Give it an engine of its own: it registers stand-ins for `secrets` and `harness`, and refuses one that runs them.

```bash
cd mcp-client && III_ENGINE_WS_URL=ws://127.0.0.1:<port> III_E2E_REQUIRE=1 cargo test --all-features --test engine
```

## Live tests

`tests/live_linear.rs` runs against Linear's real MCP server. The tests are `#[ignore]` and read four variables from the environment:

| Variable | Carries | Needed by |
|---|---|---|
| `LINEAR_API_KEY` | A personal API key of a member of the test team | Every API-key test |
| `LINEAR_TEST_TEAM` | The key of a Linear team used for nothing else | Every test that writes |
| `LINEAR_TEST_CLIENT_ID` | The client id of a Linear OAuth application with client credentials turned on | The client credentials tests |
| `LINEAR_TEST_CLIENT_SECRET` | That application's client secret | The client credentials tests |

```bash
cd mcp-client && cargo test --all-features -- --ignored live_
```

A test whose variable is missing fails at once and names it, so a run that checked nothing never looks green. Every write lands in the test team: a guard resolves the team before the first write, and each test deletes what it created. `LINEAR_TEST_CLIENT_ID` belongs to an application used for nothing else, never the one used for sign-in: a client credentials request replaces that application's authorization-code installation.
