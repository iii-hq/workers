# mcp-server

Formerly the `mcp` worker; renamed so its job is clear from its name.

Model Context Protocol (MCP) server for the [iii engine](https://iii.dev), as a
single Rust binary worker. It serves MCP 2025-06-18 over **Streamable HTTP**
(`POST`, `GET` and `DELETE` on `/mcp`, through the `http` worker) and gives
MCP clients (Claude Code, Codex, OpenCode, Cursor, ...) access to the engine
through thirteen gateway tools by default:

- **`iii_call`** calls any function by id;
- **`iii_secret_store`** stores a credential in the
  [`secrets`](../secrets) vault and returns a `secret://NAME` reference for
  the agent to pass on instead of the value;
- **`iii_observe`** observes a function: each matching invocation becomes an
  observation, buffered in the client's MCP session and read with
  **`iii_observations_poll`**, or handed to a target function the engine
  runs; **`iii_observations_sse`** streams observations on the session's
  `GET` stream instead;
- **`iii_project_list`**, **`iii_chat_list`**, **`iii_chat_read`** and
  **`iii_chat_wait`** find a chat, read it and wait until it is done or needs a
  person (see [Chats](#chats));
- agent profiles and skills come from the `iii-directory` worker.

It runs **behind [`rbac-proxy`](../rbac-proxy)**, so RBAC decides what MCP
clients may call and observe, and refuses to start otherwise.

## Setup

Five steps. The first four are one-time; commands assume a compose project in
the `default` namespace.

### 1. Add the workers

```bash
iii call compose::add worker=mcp-server
```

`mcp-server` declares `http`, `rbac-proxy`, `secrets` and `iii-directory` as dependencies, so they
come with it.

The http worker listens on every interface (`0.0.0.0`) by default, and `mcp-server`
refuses to serve an endpoint other machines can reach. Bind it to loopback
(its configuration entry is `default-http`; `iii call http::configuration-id`
names it in other namespaces):

```bash
iii call configuration::get --json '{"id": "default-http"}'
# then set the same value with "host": "127.0.0.1"
iii call configuration::set --json '{"id": "default-http", "value": { ..., "host": "127.0.0.1" }}'
```
`mcp-server` will not start yet: it is not behind rbac-proxy until step 4.

### 2. Provide an auth function

rbac-proxy authenticates every connection by calling **your** auth function
(`rbac.auth_function_id`); with none configured it refuses everything. It
receives `{ headers, query_params, ip_address }` and returns the session's
grants, or throws to refuse. The smallest useful one checks a shared bearer
token. As a Node worker (`workers/mcp-auth/index.mjs`, `npm i iii-sdk`):

```js
import { timingSafeEqual } from 'node:crypto'
import { registerWorker } from 'iii-sdk'

const iii = registerWorker(process.env.III_URL, { workerName: 'mcp-auth' })
const expected = Buffer.from(process.env.MCP_TOKEN ?? '')

iii.registerFunction(
  'mcp-auth::authenticate',
  async ({ headers = {} }) => {
    const auth = Object.entries(headers).find(([k]) => k.toLowerCase() === 'authorization')?.[1]
    const token = Buffer.from(String(auth ?? '').replace(/^Bearer\s+/i, ''))
    if (expected.length < 32 || token.length !== expected.length || !timingSafeEqual(token, expected)) {
      throw new Error('invalid token')
    }
    return {
      allowed_functions: [],
      allow_function_registration: true,
      // mcp-server keeps its own name, so compose sees it start.
      worker_names: ['mcp-server'],
      // Agents store secrets; nothing on the MCP server may read one back.
      forbidden_functions: ['secrets::resolve'],
    }
  },
  // It sees bearer tokens: nothing may observe it.
  { observable: false },
)
```

Put a long random token in your project's `.env` (`openssl rand -hex 32`):

```bash
MCP_TOKEN=<token>
```

and add the worker to `worker-compose.yaml`:

```yaml
  mcp-auth:
    worker: path://./workers/mcp-auth
    env_file: [./.env]
    scripts:
      run: node index.mjs
```

### 3. Point rbac-proxy at it

rbac-proxy's settings live in the `configuration` worker. In a compose project
the entry is `<namespace>-rbac-proxy` (`default-rbac-proxy`):

```bash
iii call configuration::set --json '{
  "id": "default-rbac-proxy",
  "value": {
    "host": "127.0.0.1",
    "port": 49200,
    "engine_url": "ws://127.0.0.1:49134",
    "rbac": {
      "auth_function_id": "mcp-auth::authenticate",
      "expose_endpoints": ["match(\"/\")", "match(\"/ws/channels/*\")", "match(\"/otel\")"],
      "expose_functions": ["match(\"*\")"]
    }
  }
}'
```

rbac-proxy applies it live. Two lists decide what gets through:

- `expose_endpoints` is which of the engine's endpoints rbac-proxy serves.
  **It serves none until you list them.** `mcp-server` needs `/` to connect at
  all; `/otel` carries its logs and traces (without it the log shows
  `HTTP error: 403 Forbidden` and no telemetry is exported); keep
  `/ws/channels/*` for functions that stream.
- `expose_functions` is what MCP clients may reach:
  `match("*")` is everything; narrow it (`match("orders::*")`,
  `metadata: { public: true }`, ...) to limit agents. Keep `secrets::set`
  in it for `iii_secret_store`, and keep `secrets::resolve` out: it returns a
  secret's value, so any agent on the MCP server could read every secret.
  `match("*")` and `match("secrets::*")` both include it, which is why the
  auth function above forbids it.

See [rbac-proxy](https://iii.dev/registry/workers/rbac-proxy) for the rules,
scoped grants and hooks. Check it with `iii call rbac-proxy::status`:
`rbac_enabled: true` and the three endpoints in `expose_endpoints`.

### 4. Point mcp-server at rbac-proxy

In `worker-compose.yaml`, give `mcp-server` the proxy's address and the token:

```yaml
  mcp-server:
    worker: package://api.workers.iii.dev/mcp-server
    env_file: [./.env]
    environment:
      III_MCP_ENGINE_URL: ws://127.0.0.1:49200
```

and in `.env`, `III_TOKEN` is the token mcp-server sends (the same value as
`MCP_TOKEN`):

```bash
III_TOKEN=<token>
```

Then restart it: `iii call compose::restart container=mcp-server`.

Use `III_MCP_ENGINE_URL`, not `III_URL`: compose sets `III_URL` to the engine
itself for every worker.

### 5. Connect a client

The endpoint is the http worker's URL plus `/mcp`
(`iii call http::status` reports the base, by default
`http://127.0.0.1:3111`). For Claude Code:

```bash
claude mcp add --transport http iii http://127.0.0.1:3111/mcp
```

Ask the agent for `iii_status`: it reports `"access_control": "rbac-proxy"`
and the rules in force.

Several MCP servers can share one http worker. Each needs:

- its own **worker name**: the engine keeps one live worker per name, and a
  second `mcp-server` under the same name replaces the first. Under compose,
  each container's name is its worker name (compose sets `III_WORKER_NAME`),
  so run them as separate containers, for example `mcp-server-team` and
  `mcp-server-ops`;
- that name in its auth function's `worker_names` grant, so compose sees it
  start (rbac-proxy lets one live session at a time hold a granted name);
- its own `api_path`, and its own rbac-proxy and token to give each
  different rules.

### Serve clients on other machines

The http worker of a hosted app listens on every address, and `mcp-server`
refuses that unless `III_MCP_DANGEROUSLY_ALLOW_PUBLIC_HTTP=true`. Before you
set it, decide who may call the endpoint: name your auth function in
`middleware_function_ids` of mcp-server's `config.yaml` (in its working
directory), and the http worker runs it before every request to `api_path`,
and to no other route:

```yaml
api_path: "/mcp"
middleware_function_ids: [app::mcp-auth]
```

`app::mcp-auth` is a function of your app. It gets the request's
`request.headers` and answers `{"action": "continue"}` for a key it issued,
or `{"action": "respond", "response": {"status_code": 401}}`. Return
one of the two: `http` refuses the request on any other answer (500), and
older versions let it in. A call that fails or times out is refused
(500, 504). Your app issues and revokes those keys;
rbac-proxy still decides what every client let in may call. A revoked key
does not close a session stream (`GET`) that is already open.

`mcp-server` stops at boot when `config.yaml` does not parse (a missing file
is the defaults), and its warning at boot names the functions that check
callers, or says that none does.

### Local development without RBAC

On a machine you alone use, you can skip steps 2 to 4:

```yaml
  mcp-server:
    worker: package://api.workers.iii.dev/mcp-server
    environment:
      III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC: "true"
```

Every MCP client can then call every function on the engine; the server logs
a warning and tells every client in its `initialize` instructions and
`iii_status`.

## The RBAC check

Before registering anything, `mcp-server` calls `rbac-proxy::session`, which
rbac-proxy answers itself for every proxied connection and never forwards; a
connection straight to the engine gets `function_not_found`.

| Situation | Outcome |
|---|---|
| Behind rbac-proxy | Starts. If the proxy's `expose_functions` include `match("*")` **and** it has no auth function, it logs a warning. When the proxy admits connections with `rbac.loopback_auth`, the warning says that every process on this machine can call every function. |
| Not behind rbac-proxy | Refuses to start (exit 1), with the message below. |
| Not behind rbac-proxy, `III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC=true` or `1` | Starts, warns in the log, `initialize` instructions and `iii_status`. |
| `III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC` set to anything else | Refuses, naming the accepted values. |
| Behind rbac-proxy with the flag set | Starts; logs at `info` that the flag is ignored. |
| The probe cannot be made (engine or proxy down, connection refused by auth, timeout) | Refuses to start. |

```text
mcp: refusing to start: not behind rbac-proxy.
  The MCP server exposes iii_call and iii_observe, which can reach every function
  on this engine. It must connect through rbac-proxy so RBAC decides what MCP
  clients may do.
  Connected to: ws://127.0.0.1:49134 (rbac-proxy::session: function_not_found)
  Fix: install rbac-proxy (iii call compose::add worker=rbac-proxy), set its
  rbac.auth_function_id, and give mcp:
    III_MCP_ENGINE_URL=ws://127.0.0.1:49200   (rbac-proxy's port)
    III_TOKEN=<a token your auth function accepts>
  To run without RBAC anyway (local development only):
    III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC=true
```

The check guards against a misconfigured URL, not an attacker: anything that
can register functions on the engine directly could register a fake
`rbac-proxy::session`. All MCP clients share the worker's one proxied
identity, so RBAC decides what "agents via MCP" may do as a whole.

Next, `mcp-server` reads `http::status`. If the http worker listens anywhere but
loopback (`0.0.0.0`, `::`, a LAN or public address), or its bind cannot be
read, it refuses to start and says how to bind it to `127.0.0.1`;
`III_MCP_DANGEROUSLY_ALLOW_PUBLIC_HTTP=true` (or `1`) serves anyway, with a
warning. The check repeats after every reload of the http worker: `mcp-server`
observes `http::on-config-change`, and a rebind to a public address withdraws
the `/mcp` routes until it is back on loopback (rbac-proxy must expose
`http::status` and `http::on-config-change`). The routes are served only
once that observer is active: if rbac-proxy refuses it, `/mcp` is not served
and the log says what to expose, since a later rebind would go unseen.
`III_MCP_DANGEROUSLY_ALLOW_PUBLIC_HTTP=true` serves without it.

Interface collection (release publishing and the CI smoke) boots the worker
with `config.collect.yaml`, which sets `interface_only: true`: it registers its
functions and serves nothing (no `/mcp` route, every MCP request answered
503, no downstream call), so it starts without rbac-proxy or an http worker.
It is not a way to run the server. When a check cannot read
`http::status` (it timed out during a reload, say), the routes stay withdrawn
and the check runs again after 2, 5, 10, 30 and 60 seconds, stopping at the
first that reads the bind; after that, the next reload checks again.

## Tools

| Tool | What it does |
|---|---|
| `iii_call` | Call a function by id with a JSON `payload` (default `{}`). `timeout_ms`; `void: true` to fire and forget; the reply is compact JSON of at most `max_chars` (default 100000, at least 80): over it, the result's JSON text is cut so the whole reply fits, with `truncated` and `total_chars`. `mcp-server::` functions (this worker's internals) are refused, as observe sources and targets too; everything else is RBAC's decision. |
| `iii_secret_store` | Store a credential: `name` (`secret://<name>`), `value`, `consumers` (worker names allowed to resolve it, at least one), `description`. Calls `secrets::set` and returns only `{ ref, hint, consumers }`. Storing an existing name rotates it. rbac-proxy must expose `secrets::set`. |
| `iii_observe` | Observe a function: `function_id`, `filters`, `args`, `capture`, `namespace`, `max_observations`, `expires_in_ms`, and optionally `target_function_id`. Without a target, observations are buffered for `iii_observations_poll`. With one, the engine runs that function with each observation and nothing comes back to the session. Returns `{ observer_id, function_id, state, delivery, target_function_id? }`. Needs a session. |
| `iii_observations_sse` | Same arguments without `target_function_id`: each observation is sent on the session's `GET` stream as a `notifications/iii/observation` message, and waits in the session while no stream is open. Needs a session. |
| `iii_observations_poll` | Read and remove buffered observations of poll observers, oldest first, for one `observer_id` or all of them; `max` (default 50). Returns `{ observations, remaining, dropped }`. Needs a session. |
| `iii_observers` | The session's observers with `delivery`, `state`, `buffered`, `received`, `dropped` (and `target_function_id`). Needs a session. |
| `iii_unobserve` | Remove one observer, discarding its unread observations. Needs a session. |
| `iii_status` | Server version, session id, the session's `active_profile` (`default` until another is activated), and `access_control`: `rbac-proxy` with its `policy` (the exposed globs), or `disabled` with a warning. |
| `iii_get_agent` | Loads an agent profile from `directory::agents::get`: the `default` profile without an `id`. With `activate: true` the profile becomes the session's active profile. |

Listing profiles and reading skills need no tool of their own: call
`directory::agents::list`, `directory::skills::list` (`search`, `prefix`) and
`directory::skills::get { id }` with `iii_call`. `directory::agents::list`
returns every profile, hidden helper profiles included, each row with `hidden`.
The removed `iii_list_agents` left those out, so a client that shows profiles
filters them itself (the iii Claude plugin does). Skills are also MCP resources at
`iii://<id>`. Only loading a profile keeps a tool, because `activate` changes
this server's session.

With all tools enabled, the `initialize` instructions tell the agent to:

1. load the default profile with `iii_get_agent { activate: true }` (no id; it reads
   `directory::agents::get {"id": "default"}` from iii-directory) and
   follow it, reading its harness functions as the MCP tools (`agent_call` as
   `iii_call`, `harness::observe` as `iii_observe`, …) and ignoring its ban
   on the `iii` CLI;
2. call functions with `iii_call` or, from a shell, `iii call`: whichever is
   available, then whichever fits. The CLI bypasses rbac-proxy, so a
   `FORBIDDEN` call is never retried through it;
3. discover the system with `iii_call`: `directory::search_functions` for
   candidate ids by capability, `engine::functions::list`,
   `engine::workers::list`, and `engine::functions::info` for a contract
   before the first call; `directory::skills::index` for the relevant
   skills (guidance documents, not one per worker), sparingly;
4. use higher-order functions, which call other functions for it: `fp::pipe`
   chains calls worker-side (large values never pass through the agent) and
   `fp::batch` runs independent calls at once.

They also say the server cannot register functions: to add one, the agent
creates or changes a worker it controls and registers it with the iii-sdk.

Engine errors come back as tool results with `isError: true` and the engine's
code, as the MCP spec prescribes for tool execution errors, so the model reads
them; JSON-RPC errors are kept for protocol errors. Unknown tool names are
tool errors too.

## Chats

Four tools read the chats of the [`harness`](../harness) and
[`session-manager`](../session-manager), so an agent needs no function ids for
"what is running in project Garden, and tell me when it is done". They change
nothing. Without those two workers they answer an error that names the missing
one.

| Tool | What it does |
|---|---|
| `iii_project_list` | The projects: `project_id`, `name` and the names of their folders, without the paths. |
| `iii_chat_list` | Chats, last changed first, by `project_id` and `status` (`idle`, `working`, `done`, `error`). `limit` up to 50, `next_cursor` for the next page. Sub-agents and archived chats only with `include_sub_agents` and `include_archived`. Side chats, what they start, and sessions of the kinds `automation` and `e2e` are never listed or read. `note` says when something could not be looked up. The worker keeps the last 1,000 cursors until it restarts; with one that is gone, list again from the start. |
| `iii_chat_read` | A chat's newest messages. A function call is its name, the agent's own label and whether it `worked`: no arguments, no result. A run of calls is one message; `more_calls` counts those beyond 20. `user` is whoever wrote to the chat: a person, or another agent or worker that sent it a message. The role `notification` says that iii told the agent something, `iii` that a message came from no sender known here; both without the text. `error` and `still_writing` mark an answer that failed or is not finished. Thinking is left out, a file is its name. `older` leads to the page before; a text longer than `max_chars` has `next_text_offset`; `left_out` counts messages beyond 200, which `older` leads to as well. |
| `iii_chat_wait` | Waits up to `wait_ms` (default 20000, at most 25000: the http worker ends a request after 30 s, and a last look can take some seconds) and answers `done` with the reply, `failed`, `stopped`, `idle`, `needs_person` with the `kind` of each card and a line about it (its sub-agents' cards too), or `still_working`. Only a question and the function of a held call are shown as they are; any other card says just what kind of thing is asked, without the command, the path or another chat's name. `reply_truncated`: longer than 20,000 characters, read the chat for the rest. `goes_on_by_itself`: the time ran out between two turns, and something the chat observes, such as a sub-agent's end, starts the next (chats iii runs itself). `stop_reason`: `max_turns` when it ran out of steps. `note`: what it could not ask, twice; ask again to be sure. |

A wait observes `harness::on-turn-completed` and `harness::on-needs-you` for
that chat instead of asking again and again. If rbac-proxy does not let it, it
answers when its time is up, and `note` says so. Up to 32 waits run at once.

Behind rbac-proxy, expose `harness::projects::list`, `harness::status`,
`harness::needs-you::list`, `harness::on-turn-completed`,
`harness::on-needs-you`, `session::list`, `session::get`,
`session::messages-tail` and `session::messages-range`. The tools reach nothing
`iii_call` could not reach with the same rules. To leave them out, list the
tools you want in [`tools`](#configuration).

## Secrets

An agent that holds a credential stores it with `iii_secret_store` and passes
the `secret://NAME` reference to the function that needs it, which resolves
it through `secrets::resolve` if it is a listed consumer. A value is never
retrievable through the MCP server: otherwise any agent connected to it could
read every secret. rbac-proxy keeps `secrets::resolve` out (see setup step 2),
and the `secrets` worker only resolves for listed consumers. To keep the value
out of the engine's records:

- `mcp-server::handler`, which receives every request body, is registered
  `observable: false`, so no observer gets a copy;
- this worker turns off payload capture in its trace spans
  (`III_DISABLE_TRACE_PAYLOADS=1`);
- tool results and error messages never contain the value.

The value still crosses the `http` worker, and anything that records
request bodies there (its own traces, a proxy in front of it) can see it.
The agent's model has seen it too.

## Sessions and observe

`initialize` opens a session and returns its id in the `Mcp-Session-Id`
response header; clients send it back on every request. An unknown or expired
id gets **404**, which tells the client to initialize again. `DELETE /mcp`
with the header ends the session (200; 404 if unknown, 400 without the
header). Requests without the header work for every tool except the observe
ones.

An observer delivers in one of three ways:

- **poll** (`iii_observe`): the engine sends each observation to
  `mcp-server::observed`, one sink for the worker, which routes it to its session by
  `observer_id`; the client reads it with `iii_observations_poll`;
- **sse** (`iii_observations_sse`): through the same sink, then out on the
  session's `GET /mcp` stream, each with an SSE event id. They stay in the
  session after they are written, so a client that reconnects with
  `Last-Event-ID` gets every observation after that id: a dropped connection
  loses nothing. A `GET` without it gets only what no stream wrote yet.
  Nothing is written on a schedule: a quiet stream is ended by the http
  worker's idle timeout (`default_timeout`, 30 s), and the client reconnects.
  If the cap dropped observations the client never got, the replay starts
  with a `notifications/iii/observations_dropped` message naming the ids.
  A stream more than `max_buffered_observations` behind is closed rather
  than queued without bound; the client resumes with `Last-Event-ID`;
- **target** (`iii_observe` with `target_function_id`): the engine runs that
  function with each observation; nothing reaches the session.

Limits and cleanup:

- at most `max_sessions` sessions (default 16) and
  `max_observers_per_session` observers (default 100). At the limit,
  `initialize` ends the session seen least recently (its client gets 404 and
  initializes again), so clients that never end theirs, such as headless
  Claude Code turns, cannot lock the server; it answers **503** only when every
  session holds an open SSE stream;
- each session holds up to `max_buffered_observations` (default 500) across
  its observers; beyond that the oldest are dropped and counted;
- the idle-session sweep, a task in `mcp-server` that runs once a minute, ends every
  session idle for `session_idle_ttl_secs` (default 1800) and disposes its
  observers; the worker also disposes every observer on shutdown;
- an observer of a function nobody hosts yet stays `pending`; a refused one
  (bad filter, unknown capture, RBAC) is reported with the engine's code.

`mcp-server::observed` is public because the engine refuses a private observer
target; it is marked internal and hidden from traces. The engine stamps every
call a worker makes with the caller's worker id, and its own deliveries carry
no stamp, so the sink accepts a stamped delivery only from the worker that
hosts the observed function. Another worker calling it with a forged
`observer_id` is dropped.

## Origin

The MCP spec requires validating `Origin`, so a web page cannot drive a local
MCP server through the browser: no `Origin` header (CLI and SDK clients) and
loopback origins (`localhost`, `*.localhost`, `127.0.0.1`, `[::1]`, any port)
pass, exact entries in `allowed_origins` pass, anything else gets **403**.

## Resources

Skills are resources at `iii://<id>` (`resources/list`, `resources/read`,
`resources/templates/list`), read from `iii-directory`. The server offers no
prompts.

## Configuration

`config.yaml` (optional: a missing file is the defaults; a file that does not
parse stops the worker):

```yaml
api_path: "/mcp"
middleware_function_ids: []
allowed_origins: []
session_idle_ttl_secs: 1800
max_sessions: 16
max_observers_per_session: 100
max_buffered_observations: 500
```

To offer only synchronous calls and server status, add these settings and
restart the worker.

```yaml
tools: [iii_call, iii_status]
allow_void: false
```

Omitting `tools` enables all thirteen tools. An empty list disables all gateway
tools. Only enabled names appear in `tools/list` and the initial instructions.
Calling a disabled tool returns the same error as calling an unknown one.
By default `allow_void` is true. When false, the gateway omits `void` from
the `iii_call` schema and rejects any top-level `void` argument before
calling the engine. A field named `void` inside `payload` still belongs to
the target function.

If you enable observers, include `iii_unobserve` so clients can remove
individual observers before the session ends. Include `iii_observations_poll`
to read observations buffered by `iii_observe` without a target.

Tool selection does not change MCP resources or function permissions.
Keep rbac-proxy rules for the functions `iii_call` can reach, including
calls that other tools would have made on the client's behalf.

Unknown configuration keys and unknown or duplicate tool names stop startup.
When upgrading, remove obsolete keys such as `hidden_prefixes`,
`require_expose` and `max_buffered_events`. Replace `tools: functions` with
an explicit list of gateway tool names or omit it to use the defaults.

| Environment | Meaning |
|---|---|
| `III_MCP_ENGINE_URL` | rbac-proxy's WebSocket URL (wins over `III_URL`; `--url` wins over both) |
| `III_TOKEN` | Bearer token sent to rbac-proxy's auth function |
| `III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC` | `true` or `1` to start without rbac-proxy (local development only) |
| `III_MCP_DANGEROUSLY_ALLOW_PUBLIC_HTTP` | `true` or `1` to serve on an http worker that is not bound to loopback |

## Development

```bash
cargo test --lib                       # unit tests, no engine needed
III_ENGINE_WS_URL=ws://127.0.0.1:49134 \
III_ENGINE_HTTP_URL=http://127.0.0.1:3111/mcp \
  cargo test --test bdd                # end to end against a running engine
tests/e2e/run-tests.sh                 # the chat tools, on an engine it starts itself
```

The BDD harness connects straight to the engine, so it runs in the mode
`III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC` would select.

## Restricted reads

Use `--restricted seed.yaml --bundle-sha256 <digest>` on Unix for a coding client that should only make
synchronous reads. This is an alternative transport in the same binary.
It binds `127.0.0.1` at the specified port, accepts JSON responses over
Streamable HTTP at `/mcp` and never registers the usual http routes or
observer sink. Keep the listener private. Without `public_host`, Host must
be `127.0.0.1:<port>` or `localhost:<port>`. The worker rejects requests
carrying Forwarded, X-Forwarded-For or X-Forwarded-Host in this mode.
Absence of those headers does not prove a direct connection. Never expose
this mode through a proxy or rewrite Host to the loopback address.

For remote access, the trusted HTTPS proxy must be the only way remote
clients can reach the configured Host. Preserve Host, the exact path,
Authorization and Mcp-Session-Id. Set `public_host` to the proxy's DNS name
and include any nonstandard port (e.g. `mcp.example.org:9443`). Only port
443 can be omitted from Host. Once configured, even a local health check
must send this Host while connecting to the loopback socket.
Other hosts, duplicate Host headers,
browser origins and query strings are refused. GET returns
405 because this mode offers no server stream.

```yaml
port: 8082
public_host: mcp.example.org  # optional
clients_function: accounts::active-clients
guard_function: policy::check
reads:
  "books::list": books
hints:
  library: ["books::list"]
```

Give each client a different cryptographically random 32-byte bearer,
encoded as 64 lowercase hex characters. Keep it in the client's credential
store. Supply a trusted `clients_function` that accepts `{supports_functions: true}`
from this worker only, with observation and trace payloads disabled. It
returns `{clients: [{id, digest}]}` for active clients only. The digest is
the lowercase SHA-256 hex string of the ASCII bearer. Authentication runs
on every request, including DELETE. A session belongs to the client id and
digest that opened it. Revocation takes effect on the next fresh lookup (three-second timeout).
In-flight reads can complete. An unavailable client list refuses access.
Concurrent authentication attempts share a single lookup. Each account
can occupy at most half the shared session limit, rounded up, and 16 of
32 simultaneous requests. Two busy accounts can fill either pool. Apply
connection and rate limits at the trusted proxy as well.
The audit log records the account id, tool, known function id and outcome.
Policies see an opaque per-session id. Use non-sensitive account ids.

Clients may have an optional `functions` list of up to 256 exact function ids.
For example, `functions: ["books::list"]` restricts a client to that one
read if the operator also included it in `reads`. Omitting the field keeps
the full operator list for legacy clients. An empty list permits no reads.
Each id must match `^[a-z0-9][a-z0-9_-]*(::[a-z0-9][a-z0-9_-]*)+$` and
be at most 128 characters. A malformed list or an unsupported `scope`
field refuses authentication for that client.

Search filters the results before pagination. Describe and call check the
same intersection before looking up a function. Existing sessions use
the current grant on each fresh lookup. Clients with a function list do
not receive the `skills` tool because a worker's instructions can describe
other functions. Function lists do not restrict accounts or arguments.

The registry must select records by the authenticated calling worker.
If a record includes `doors`, the list must include `"mcp"` for this
server. Omitting it means MCP only. An empty list, an unknown name or
a malformed list refuses access. A record that also names `"engine"`
requires an explicit function list. Never return engine-only records
to this server, including to versions that ignore the field.

Only return clients with function lists when the caller sends
`supports_functions: true`. Older servers send `{}` and cannot enforce
these limits. Keep restricted records out of any legacy store that
could drop the field on rollback. Never remove a restriction in place.

Restricted mode requires rbac-proxy even in local development. Give the
worker only exact `allowed_functions` for the reads, both configured
functions, `engine::functions::info`, `engine::observers::list`,
`harness::hook::on-pre-call`, `approval::gate`, `approval::evaluate`
and `directory::search_functions`. Keep `expose_functions` empty, scope the grants to
the default namespace, and disable function registration. The read map pairs
each exact function id with its expected worker name. At call time the
function must also have `metadata.read_only: true`, be model-visible,
and have no `on_behalf` or `returns_credential` marker. Only include
trusted reads whose output is safe for the client. A content filter cannot
detect arbitrary secrets in free text or prevent indirect calls made by
an allowed function. Keep raw dispatch, credential access and administrative
functions out of both lists.

This mode supports a specific two-hook policy. The guard must observe
`harness::hook::on-pre-call` ahead of `approval::gate`, both active,
unfiltered, fail-closed, for every session and function. Any additional
pre-call observer visible through the proxy stops reads. The guard accepts
`{session_id, call: {function_id, namespace}}` and must return
`{decision: "continue"}` without mutations. Each read, including a
directory or schema lookup, then needs `approval::evaluate` to return
`{verdict: "allow"}` for that session, function and arguments. An approval
requirement refuses the call without opening a pending approval. A missing
hook or unexpected response refuses the call as well. The startup log
and the authenticated JSON-RPC method `mcp::status` report whether the
expected hooks are active. This checks registrations only. The method
requires a session and registers no engine function.

A client is told why the guard refused when it answers `{decision: "deny",
reason}`, for example which limit was reached and when it resets. Keep
private details out of the reason. It becomes one line without control
characters, and the whole refusal has at most 500 characters. A reason that
contains `Bearer ` in any letter case, `secret://`, the header of a PEM,
OpenPGP, SSH2 or PuTTY private key or the client's own bearer is replaced by
the general refusal. This is only a backstop. The guard is also asked about
the directory and schema lookups behind a read, so the reason can name one
of those functions.

Supply the expected lowercase SHA-256 from a trusted launch configuration
outside the bundle. Add `--check-bundle` to verify offline. The worker hashes
the files it opens before connecting, then serves the same bytes from memory.
It refuses symlinks, hard-linked files, unexpected entries and changed bytes
or permissions. Keep the executable and launch configuration protected.
A checksum cannot protect against someone who can replace the verifier itself.

The bundle contains `mcp-server` (up to 256 MiB), `seed.yaml` (4 MiB) and
`skills/` with up to 1,024 worker directories. Each worker in that folder
must occur in the read map and contain only `SKILL.md` (64 KiB). Worker
names use ASCII letters, digits, hyphens and underscores. The policy path
must not traverse symlinks or contain `..`. To compute the digest at build
time, hash the following UTF-8 records in order, each ending in one LF.
Use octal permission bits without a leading zero and lowercase SHA-256
of the raw file bytes. Sort worker names by ASCII within each group.

```text
F mcp-server <mode> <sha256>
F seed.yaml <mode> <sha256>
D skills <mode>
D skills/<worker> <mode>                (one per worker)
F skills/<worker>/SKILL.md <mode> <sha256>   (one per worker)
```

The two parenthetical notes above are omitted from the records. Root
`.commit` and `.content-sha256` are excluded. If present, the latter must
contain the same digest followed by one LF.

Use YAML front matter between lines of three hyphens in each skill.
Missing or malformed front matter and `disable-model-invocation: true`
hide a document. Restart to reload. Project overrides have no effect.
The guard and gate still check the corresponding `directory::skills::list`
and `directory::skills::get` operations. Leave both out of the proxy grants.
The worker never queries the directory for skill content.

The four tools for legacy clients are `search` (query, optional worker namespace and offset),
`describe` (function_id), `skills` (list, or read a listed id) and `call`
(function_id and input). Search combines the directory's installed results
with optional phrase hints and a worker fallback. When the directory finds nothing
the client may read or cannot be asked, or when a match has no description now,
the answer has a `note` that says so, since a short list alone reads as "no such
function". It never says whether a function outside the grant was found. A failed
search in which no name matched is an error. With a namespace every function the
client may read of that worker is matched, whatever the directory answers, so only
a match without a description is noted, and a failed search is no error.
Directory settings govern
whether search queries also reach a registry or a judge. Results larger
than 100,000 bytes are refused. Disabled operations cannot be invoked
through the ordinary gateway tool names.
