---
name: iii-backend
description: Designs and builds lean backends on iii (the engine of functions, workers and observers, 0.28 or later) from the registry's workers instead of libraries. Use it whenever you design, build or review a backend, an API, live updates for a UI, queues, schedules, file storage or a database in a project that uses iii or could, whenever you are about to add a database driver, an ORM, a cloud SDK, an HTTP framework, a queue client or a WebSocket server, when you connect a browser or a mobile app to a backend, and when you decide how many workers a project has and which language each is written in, Rust included.
---

# iii backend: build on workers, not libraries

This skill says how to think about a backend on iii. It does not replace the official documentation. For
signatures, options and error codes, read:

- the docs: https://iii.dev/docs (index at https://iii.dev/docs/llms.txt; every page has a `.md` version, such as
  https://iii.dev/docs/using-iii/observers.md);
- each worker's page in the registry, such as https://iii.dev/registry/workers/database;
- the changelog: https://iii.dev/docs/changelog.

**Target version: 0.28.x.** The engine, the CLI and the SDKs move together, on the same minor version. If the
project runs another version, read the changelog before you follow the examples here: 0.26 replaced triggers with
observers, and 0.27 replaced channels with streams.

## The idea in one sentence

The project's code holds business rules only. Databases, files, HTTP, queues, schedules, secrets, client
authentication and live updates already exist as ready-made workers in the iii registry. The project calls their
functions and imports no infrastructure library.

## 1. How iii works

- A **function** is the only primitive. It has an id `namespace::name` (`orders::create`, `database::query`), takes a
  JSON payload and returns a JSON result. The caller does not know which language or machine it runs on.
- A **worker** is any process that connects to the engine over WebSocket and registers functions: a registry
  binary, your own service in Rust, TypeScript, Python or Go, a browser tab.
- A function id's prefix is a name, not a process. One worker may register functions under several prefixes: the
  `queue` worker registers `queue::*` and `iii::durable::publish`.
- The **engine** keeps a live registry of functions and observers and routes each call to a worker that offers the
  function. Workers never talk to each other directly. When a worker goes down, its functions leave the routing
  table and the rest keep serving.
- **Two operators:**
  - `call` runs a function now. By default it waits for the result. `CallAction.Void()` returns without waiting.
    `CallAction.Enqueue({ queue })` goes through a durable queue with retries.
  - `observe(a, b)`: every time `a` runs, `b` runs. `filters` select the calls (by `input`, `output`, `error`,
    `caller`, `metadata`), `capture` selects what the target receives, and `args` are read by the worker that
    hosts `a` (for example, the route of an `http::on-request`).
- **Events are functions.** `http::on-request`, `database::on-row-changed`, `state::on-changed`, `cron::on-tick`,
  `queue::on-message`, `storage::on-object-created`. Reacting to anything is always `observe`. There is no separate
  trigger system.
- **Hooks of the worker that hosts an observable function:** `onObserverAdded` accepts or rejects an observer and
  sets up resources; `onObserverRemoved` cleans up; `onObservationMatch` decides which observer receives each call,
  with indexed keys; `onObservationDeliver` takes over delivery.
- **Streams** (since 0.27) are an `InputStream` and an `OutputStream` inside a call's payload or result. They carry
  large or continuous data for one operation, with backpressure and a single reader.
- **Namespaces** separate environments (dev, prod) and sessions or tenants.
- **Compose** (`worker-compose.yaml` and its lock) declares which workers the project runs, and at which version.

## 2. Reuse workers instead of libraries

Look for every infrastructure need in the registry first. As of December 2026 the registry has more than 120
workers, and the infrastructure ones are native Rust binaries.

| Need | Registry worker | Instead of |
| --- | --- | --- |
| HTTP routes, REST, webhooks | `http` (observe `http::on-request` with `{ method, path }`) | express, fastify, hono, axum |
| SQL (PostgreSQL, MySQL, SQLite), transactions, row events | `database` | pg, drizzle, prisma, knex, sqlx |
| Key-value, counters, compare-and-set, cache | `state` | a Redis client |
| Files (S3, GCS, R2, local disk), signed URLs | `storage` | aws-sdk, multer |
| Durable queues, retries, dead letters | `queue` | bullmq, amqplib |
| Schedules | `cron` (observe `cron::on-tick` with the expression) | node-cron |
| Secrets and configuration, reloaded live | `secrets`, `configuration` | dotenv spread through the code |
| The public door for browsers and apps, with auth and RBAC | `rbac-proxy` | your own WebSocket server, session middleware |
| Email (SMTP, IMAP with push) | `email` | nodemailer |
| Reading PDFs and office documents | `pdf`, `document` | pdf-parse, mammoth |
| Image thumbnails | `image-resize` | sharp |
| LLMs | `llm-router` and the `provider-*` workers | each provider's SDK |
| A web console to inspect and operate | `ade` | your own admin panel |
| Function search and introspection | `iii-directory` | — |

How to use it:

1. Search https://iii.dev/registry, such as https://iii.dev/registry/search?q=queue.
2. Read the worker's page: its functions, its configuration, what it observes and what it emits.
3. Add it with `iii call compose::add worker=<name>`. The call writes the version and the dependencies into
   `worker-compose.yaml`.
4. When the registry lacks an infrastructure worker you need, write an adapter worker (section 7). That library lives only inside it,
   never in a worker of the project.

What may stay in the project's code:

- the iii SDK;
- the library that does a domain's own work when no registry worker does it (a solver, a geometry kernel), in that
  domain's worker (section 4);
- pure logic: validation, calculations, dates and time zones, formatting;
- token verification inside the authentication function (JWT/JWKS), when the identity provider has no worker.

Quick test for any other dependency: if it opens a socket, a pool, a file or a process, it is infrastructure and belongs in a
worker.

What you get:

- Pools, retries, TLS, credentials and drivers live in a binary that is tested and updated outside the project.
- The domain stays small, easy to review and easy to rewrite in another language.
- Every call shows up in the console and can be observed (audit, metrics) without touching the code.
- Moving from PostgreSQL to SQLite in development, or from S3 to local disk, is configuration, not code.

## 3. Project layout

```
worker-compose.yaml        # registry workers (with versions), the project's workers and the cloud: block
worker-compose.lock        # committed (iii compose build writes it)
worker-compose.dev.yaml    # optional: the dev namespace and dev-only workers
workers/                   # one worker per domain (section 4)
  orders/
    Cargo.lock             # committed: iii cloud installs from it
    migrations/0001_init.sql   # plain SQL, this domain's tables
    src/main.rs
  billing/
  auth/                    # the authentication function and the rbac-proxy hooks
web/                       # the front end (iii-browser-sdk)
```

```yaml
# worker-compose.yaml (versions as of December 2026; prefer compose::add, which resolves and writes them)
namespace: shop
containers:
  database:   { worker: package://database,   version: "0.6.8" }
  state:      { worker: package://state,      version: "0.23.5" }
  storage:    { worker: package://storage,    version: "0.2.11" }
  http:       { worker: package://http,       version: "0.23.7" }
  queue:      { worker: package://queue,      version: "0.22.6" }
  cron:       { worker: package://cron,       version: "0.22.4" }
  secrets:    { worker: package://secrets,    version: "0.2.5" }
  rbac-proxy: { worker: package://rbac-proxy, version: "1.1.11" }
  orders:                  # auth has the same shape
    worker: path://./workers/orders
    start_after: [database, state]
    scripts: { build: cargo build --release, run: ./target/release/orders }
    restart: on-failure
  billing:
    worker: path://./workers/billing
    start_after: [database, secrets]
    scripts: { build: cargo build --release, run: ./target/release/billing }
    config_override:
      stripe_key: secret://STRIPE_KEY                    # every key the worker reads, named here (section 10)
    environment:
      PUBLIC_URL: ${IIICLOUD_URL:-http://localhost:3111} # links the app hands out: iii cloud's address there
    restart: on-failure

cloud:                     # read by iii cloud only; iii compose ignores it (section 10)
  web:
    container: rbac-proxy  # the apps' and browsers' door, at /
    port: 49200
    api: { prefix: /api, strip: false }  # the http worker's routes, all under /api, same path here and there
  healthcheck:
    path: /api/health
```

- **Configuration.** Each registry worker reads its own configuration from the `configuration` worker (the id is
  the worker's name) and reloads it without a restart. Change it with `configuration::set`, or seed it with
  `--config <file>` on first boot.
- **Keys.** Every credential (an API key, a signing key, a webhook secret, a password) lives in the `secrets` worker's
  vault and is named by a `secret://NAME` reference, never written as a value in configuration or code. A registry
  worker's credential field takes the reference as it is. A project worker gets its references from its own
  configuration (the container's `config_override`, as `stripe_key: secret://STRIPE_KEY` above), resolves them with
  `secrets::resolve` when it starts, and stops with a message naming any key that is missing. Set a value once on
  your machine with `secrets::set` (`consumers` the workers that read it); never pass it on a command line you
  keep (`secrets::import` reads it from `.env` or the environment).
- **Migrations.** The `database` worker has no migration tool, and that does not call for a library. Each worker
  keeps the `migrations/NNNN_description.sql` files of its own tables and applies the pending ones with
  `database::transaction`, recording each with the worker's name in a `schema_migrations` table, when it starts and
  before it registers its functions (not in `scripts.pre_run`, which iii cloud does not run). It is about 30 lines.
- **Invariants in the database itself.** The `database` worker's connections are named for their data (`primary`).
  Keep invariants (a table that only takes inserts, a balance that never goes negative) in constraints and
  triggers that the migrations create. A second connection to the same database with a narrower role (the app's
  beside the migrations' owner) is fine on your own Postgres, but on iii cloud every connection of one database
  logs in with the owner role: the triggers hold there, the narrower role does not.

## 4. The project's workers

One worker per domain, each in the language whose ecosystem has a ready library for that domain's work. Do not
split existing code unasked.

- **A domain is a part of the product that its description names, with its own kind of work:** orders, billing,
  authentication, search, reports. A product whose function ids all share one prefix still has its domains; a
  table, an entity or a technical layer is not one. A domain writes only its own tables, and the others reach it
  by calling its functions. Such a call is outside the caller's transaction: a step that must not be lost is a row
  written in that transaction, enqueued (`queue`, section 5) after the commit and again on a `cron::on-tick`,
  until it is marked sent.
- **Each worker registers its own domain's functions and no other's.**
- **The language follows the library.** When a ready library does the domain's work, the worker is written in
  that library's language: a library that exists only in Python makes that domain a Python worker. Do not rewrite
  the library by hand to keep one language, and do not start a helper program from a worker to use a library of
  another SDK language. When no library decides, see section 8.
- **Callers address function ids, not workers.** Calls between domains go through the engine, so a domain changes
  language or machine without changing a caller or an `rbac-proxy` allowlist.

Each of the project's workers:

- exposes reads (`orders::get`, and a paginated `orders::list` with a cursor and a limit) and commands
  (`orders::create`, `orders::cancel`);
- declares closed `request_format` and `response_format` schemas (JSON Schema). In Rust they come from the types;
- hosts the change event `orders::on-changed`, registered with `private: true` (only it calls it; anyone may
  observe it);
- registers functions whose input carries credentials with `observable: false`;
- writes and bumps the revision in one statement or transaction, and announces the change only after the commit.

An example in TypeScript. The only import is the SDK:

```ts
import { registerWorker } from "iii-sdk";

const worker = registerWorker(process.env.III_URL ?? "ws://127.0.0.1:49134", { workerName: "orders" });

// The change event carries an id and a revision, never the whole record.
worker.registerFunction(
  "orders::on-changed",
  async (e: { tenant_id: string; order_id: string; revision: number }) => e,
  { private: true },
);

worker.registerFunction("orders::set-status", async (input: { tenant_id: string; order_id: string; status: string }) => {
  const r = await worker.call({
    function_id: "database::execute",
    payload: {
      db: "primary",
      sql: `UPDATE orders SET status = $1, revision = revision + 1
            WHERE tenant_id = $2 AND id = $3 RETURNING id, status, revision`,
      params: [input.status, input.tenant_id, input.order_id],
    },
  });
  const [row] = r.returned_rows; // rows are objects, column to value
  if (!row) throw new Error("NOT_FOUND");
  await worker.call({
    function_id: "orders::on-changed",
    payload: { tenant_id: input.tenant_id, order_id: row.id, revision: row.revision },
  });
  return row;
});
```

## 5. Communication: which mechanism

| Situation | Use |
| --- | --- |
| I need the answer now | `call` |
| Fire and forget, and losing it is fine | `call` with `CallAction.Void()` |
| It must not be lost (retries, dead letters) | `queue`: `CallAction.Enqueue({ queue })` to a queue defined with `queue::define` |
| React to something that happened (audit, side effects, live screens) | `observe` an observable function |
| A lot of data, or continuous data from one operation | a stream in the payload or the result |
| Run on a schedule | observe `cron::on-tick` |

Rules:

- Observers deliver at most once, with no history and no retry. Whatever must not be lost goes through `queue`,
  which delivers at least once.
- Make handlers idempotent. The same notice can arrive twice, and some can go missing.
- The producer of an event defines its shape. Do not build a generic topic bus.
- Observer chains have a depth limit (`max_observe_depth`, 8 by default), which stops loops.

## 6. Live updates

### Names that changed

- `iii-stream` (`stream::set`, `stream::get`, `stream::list`, port 3112) and `pubsub` are deprecated since 0.26. Do
  not use them in a new project.
- Since 0.27, a "stream" is the data pipe of one call (`InputStream`/`OutputStream`), not a subscription channel.
- Live updates for many screens = observable functions + `observe`, with clients connected through `rbac-proxy`.

### Three recipes

1. **Ephemeral notice:** something happened and nobody needs to read it back later. The producer hosts a function
   that returns the event and calls it when the event happens. Consumers observe it with filters.
2. **Records with live updates:** the default for lists, dashboards and detail screens.
   - The owner writes with a revision per record and, after the commit, calls `x::on-changed { id, revision }`.
   - The consumer observes first, then does the initial read (`x::get` or `x::list`), applies only notices with a
     higher revision than the one it has, and reads everything again after a reconnect.
   - A consumer that falls behind fetches the current state instead of replaying every change.
3. **Continuous content of one operation** (progress, LLM tokens, an export, a file): the function returns a stream,
   and the caller reads it. One stream per operation and per reader; for several readers, use recipe 1 or 2.

`database::on-row-changed` and `state::on-changed` can be observed directly too, but they are infrastructure
events: they suit audits and internal jobs. For clients, publish the domain event (recipe 2), whose shape is stable
and which already carries the tenant.

### Browser: `iii-browser-sdk` through `rbac-proxy`

```
browser / app ──wss──> TLS terminator ──> rbac-proxy (the only public door)
                                            │ authenticates the connection, applies the allowlist and the hooks
                                            ▼
                                         engine (49134, internal network only) ── workers
```

`rbac-proxy` is the only door clients reach. The engine's port stays on the internal network, without an `rbac`
block. The `rbac-proxy` configuration (in the `configuration` worker, id `rbac-proxy`):

```yaml
host: 127.0.0.1          # the TLS terminator in front of it faces the internet
port: 49200
middleware_function_id: auth::middleware
rbac:
  auth_function_id: auth::session
  on_observer_registration_function_id: auth::on-observer
  expose_endpoints:
    - match("/")              # the iii protocol
    - match("/ws/channels/*") # streams
  expose_functions:
    - match("orders::get")
    - match("orders::list")
    - match("orders::set-status")
    - match("orders::on-changed")
```

The authentication function runs once per connection. A browser sends no headers on a WebSocket, so the token goes
in the query string or in a cookie:

```ts
worker.registerFunction("auth::session", async (input: { headers: Record<string, string>; query_params: Record<string, string[]> }) => {
  const token = input.query_params.token?.[0];
  const user = await verifyToken(token); // JWT/JWKS of your identity provider; throws when invalid
  return {
    allow_function_registration: true, // the browser registers its observers' target function
    context: { user_id: user.id, tenant_id: user.tenantId, role: user.role },
  };
});
```

The tenant and the user come from the session's `context`, never from the payload, the `args` or the filters the
client sends:

- `auth::middleware` receives `{ function_id, payload, context }` for every call through the public door. It refuses
  what the role does not allow and rewrites the payload with the context's `tenant_id` before it forwards the call.
- `auth::on-observer` receives the observer and the `context` and may replace the filters. Use it to pin every
  observer to the session's tenant:

```ts
worker.registerFunction("auth::on-observer", async (o: { function_id: string; filters?: object; context: { tenant_id: string } }) => {
  if (o.function_id !== "orders::on-changed") throw new Error("FORBIDDEN");
  // Top-level keys are ANDed; the server's key overrides the same key from the client.
  return { filters: { ...(o.filters ?? {}), "input.tenant_id": { $eq: o.context.tenant_id } } };
});
```

In the browser (recipe 2):

```ts
import { registerWorker } from "iii-browser-sdk";

const iii = registerWorker(`wss://api.example.com/?token=${token}`);
const applied = new Map<string, number>(); // id -> highest revision applied

iii.registerFunction("ui::order-changed", async ({ input }: { input: { order_id: string; revision: number } }) => {
  if ((applied.get(input.order_id) ?? 0) >= input.revision) return; // a repeat or an old one
  const order = await iii.call({ function_id: "orders::get", payload: { order_id: input.order_id } });
  applied.set(order.id, order.revision);
  render(order);
});

// 1. Observe first, 2. read next, 3. read again on every reconnect.
await iii.observe({ function_id: "orders::on-changed", capture: ["input"] }, "ui::order-changed").ready();
async function loadAll() {
  const { items } = await iii.call({ function_id: "orders::list", payload: { limit: 50 } });
  for (const o of items) applied.set(o.id, o.revision);
  renderList(items);
}
await loadAll();
iii.addConnectionStateListener((s) => { if (s === "connected") loadAll(); });
```

More rules for clients:

- Expose domain functions only. Never expose `database::*`, `state::*`, `storage::*` or `queue::*` to clients.
- Files: a domain function checks the permission and returns a `storage::presignUrl` URL; the client uploads or
  downloads straight from the storage, and the bytes never cross the engine.
- By default every tab gets a unique `workerName`. Do not fix one, or one tab evicts the other.
- A browser reader cannot pause its socket. Bound the size and the duration of streams sent to it.
- For strong isolation between tenants, give each tenant or session its own namespace (`namespaces` or
  `registration_namespace` in the authentication result).

### Native mobile apps

The docs list SDKs for Node, Python, Rust, Go and the browser. There is no official SDK for Kotlin or Swift. Keep one
contract (the domain functions) for every client, and pick a path:

1. **A minimal client of the protocol**, the leanest. The protocol is JSON over WebSocket
   (https://iii.dev/docs/reference/engine-protocol.md). The app needs little: connect to `rbac-proxy` with the
   token, `InvokeFunction` to call, `RegisterFunction` for the target function, `Observe` to subscribe, answer the
   target's invocations, and reconnect by reading the state again.
2. **A Rust core with the official SDK**, exposed to Kotlin and Swift through FFI (for example, UniFFI). It reuses
   the SDK's reconnection and streams, at the cost of a cross-platform build.
3. **A WebView with `iii-browser-sdk`**, only for screens that are already web.

For screens that operators use (an admin view of a worker's data), a worker can ship its own native screen in the
iii app instead of a separate admin app: see the `iii-native-ui` skill.

## 7. Writing an adapter worker

Write one when the registry lacks a capability that other projects could use too: an external API, a protocol, a
file format:

- One function per operation and one observable function per kind of event (a webhook, a change feed). The external
  library lives only inside it.
- Events are `private: true`, with closed `request_format` and `response_format`. Then a filter with a wrong path
  fails when the observer is created (`INVALID_FILTER_PATH`).
- When the event takes `args`, declare `args_format` and validate them in `onObserverAdded`, rejecting with
  `ObserveRejection`. `args` must never widen what the consumer may see.
- With many observers filtering on the same field (tenant, user), use `onObservationMatch` with keys, or top-level
  `$eq` filters, which the engine indexes.
- Keep it generic: no business rule of the project, and configuration instead of values written in the code. If it
  only fits this project, it belongs in the project's worker for that domain instead.
- Write it in the language of the library it wraps, or in Rust when it wraps none, and publish it to the registry (see "Worker manifest" in the docs). Other projects then reuse it
  with no code.

## 8. Rust in the backend

The registry's infrastructure workers are already Rust binaries. In a backend built this way, the heavy work (pools,
I/O, TLS, queues) already runs in native code.

A ready library for the domain's work decides a worker's language first (section 4). When none does, write a
project worker in Rust for:

- long-lived processes with many observers or many concurrent calls;
- CPU work: batch calculations, reports, images, parsing;
- hosts with little memory, or when the cost per instance matters;
- workers you will publish to the registry;
- when the team already works in Rust.

What you get:

- predictable memory, with no garbage collector and no pauses;
- a small static binary that starts fast;
- `serde` + `schemars` types that generate `request_format` and `response_format` on their own: the function's
  contract is the type itself.

TypeScript and Python remain good for prototypes, glue between workers, LLM-heavy flows and screens that change every
week. Because the contract is the function id plus its JSON Schema, you can start in TypeScript and rewrite a worker
in Rust later without touching its callers. Measure before you port: latency per function, resident memory and
`iii.observer.dropped.total`.

Recommendation: where no library decides, the project's workers and reusable workers in Rust in production; TypeScript in the front
end (`iii-browser-sdk`) and in prototypes.

A Rust worker's skeleton (crate `iii-sdk`, plus `serde`, `schemars` and `serde_json`):

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
struct GetOrder { tenant_id: String, order_id: String }

#[derive(Serialize, Deserialize, JsonSchema)]
struct Order { id: String, status: String, revision: i64 }

fn main() {
    let url = std::env::var("III_URL").unwrap_or_else(|_| "ws://127.0.0.1:49134".into());
    let worker = register_worker(&url, InitOptions::default());

    let w = worker.clone();
    worker.register_function(
        "orders::get",
        RegisterFunction::new_async(move |input: GetOrder| {
            let w = w.clone();
            async move {
                let res = w.call(CallRequest::new("database::query", json!({
                    "db": "primary",
                    "sql": "SELECT id, status, revision FROM orders WHERE tenant_id = $1 AND id = $2",
                    "params": [input.tenant_id, input.order_id],
                }))).await?;
                let row = res["rows"][0].clone();
                Ok::<Order, iii_sdk::Error>(serde_json::from_value(row)?)
            }
        })
        .description("Reads one of the tenant's orders"),
    );

    std::thread::park(); // the connection runs on a background thread
}
```

Memory care, in any language:

- Use a stream for anything large. The `storage` worker's `putObject` and `getObject` stop at 10 MiB; files go
  through signed URLs.
- Bound reads with `max_rows` and cursor pagination.
- Bound observer concurrency with `max_in_flight`.
- The event carries an id and a revision; the record stays in the database.

## 9. Operations

- Start everything: `iii compose --up`. Development in its own namespace:
  `iii compose --up --namespace dev -f worker-compose.dev.yaml`.
- Try any function from the CLI: `iii call orders::get tenant_id=t1 order_id=42`.
- Watch calls live (0.28): `iii observe orders::set-status --once`.
- A web console: the `ade` worker.
- Commit `worker-compose.lock`. In CI, `iii compose build --frozen` requires the file and the lock to match.
- Deploy: iii cloud runs this same compose file (section 10); the first deploy is the `iii-cloud-deploy` skill, and
  later ones are a push. From a CI of your own: `iii cloud deploy --env <name>`. Or the compose daemon as a service
  on your own server (`--namespace prod`, systemd with `Restart=always`).
- The engine's port (49134) is never exposed. Only `rbac-proxy`, behind TLS, faces the internet.

## 10. Ready for iii cloud

A backend built by this skill deploys to iii cloud with no change when it follows these rules from the first commit.
iii cloud reads the project's own `worker-compose.yaml`, connects the resource workers to managed services, builds
the project's workers from their lockfiles and serves the project at an HTTPS address. Each rule below is one that a
deploy would otherwise stop on, or fail on after it.

- **One compose file, here and there.** `iii compose --up` runs it on your machine and iii cloud runs it as it is.
  iii cloud ignores `engine:` and `namespace:`, and reads the top-level `cloud:` block that `iii compose` ignores.
- **The `cloud:` block from the start** (the example in section 3):
  - `web`: what answers at `/`. With apps or browsers, the `rbac-proxy` container and its port. The `http`
    worker's routes then answer under a prefix: put every route under `/api` and set
    `api: { prefix: /api, strip: false }`, so a route has the same path on your machine and on iii cloud. Without
    `web`, the `http` worker answers the whole address.
  - `healthcheck`: a `GET` route of the `http` worker that answers 200 when the worker is up (`/api/health`).
    Without it a deploy is Ready even when nothing answers.
  - `build`: one command for the whole project, run in each project worker's folder, so it must succeed in each.
    Only for a TypeScript or Python worker with a build step (`pnpm build`): iii cloud compiles a Rust or Go
    worker itself, as `scripts.build` does here, and runs no `scripts.install`, `scripts.setup` or `scripts.pre_run`.
    A compiled worker's `scripts.run` names its binary where that build leaves it (`./target/release/orders`), with no
    `${VAR}` in it: the image is built without the environment, so `${CARGO_TARGET_DIR:-./target}` breaks the build.
  - `release`: a command that runs once before each release, in one worker (`release: { worker: orders, command:
    ... }`), for work that must not run in every replica.
- **Locks committed:** `worker-compose.lock` (`iii compose build` writes it) and each worker's own lockfile
  (`Cargo.lock`, `pnpm-lock.yaml` or `package-lock.json`, `uv.lock` or `requirements.txt`, `go.sum`). iii cloud
  installs from them and refuses a worker without one.
- **Every key named in the compose file** (section 3): each `secret://NAME` the code resolves is written in the
  `config_override` of the container that reads it, never only in the code's defaults. iii cloud reads the compose
  file, not the code: it lists each named key for the person to type on its page and puts the value in the
  environment's own `secrets` vault, with that container as its reader, so `secrets::resolve` answers there as it
  does on your machine. A reference only the code knows is invisible to it, and resolves to nothing there.
- **The resources are iii cloud's.** It connects the `database` worker to a managed Postgres per database (two
  connections to one local database share it, with the owner role), a `storage` bucket with `provider: local` to
  a managed bucket, a `builtin` `queue` to RabbitMQ and `state` to Redis. Their configuration here stays as it is
  (localhost, a local folder, a `secret://` password): iii cloud replaces the whole connection. So: invariants in
  the database itself (section 3), SQL that runs on Postgres, and no address of a local service in what the app hands out (a storage `public_url`
  on localhost): links come from `storage::presignUrl`, and the app's own public address from `IIICLOUD_URL`
  (`PUBLIC_URL: ${IIICLOUD_URL:-http://localhost:3111}`).
- **Nothing kept on the worker's disk.** Each deploy starts the worker on a fresh disk: records go to the database,
  files to storage.
- **Wait for what you call.** On iii cloud the resource workers run in a pod of their own, so `start_after` does not
  order them before the project's workers. When a worker starts, it retries its first call to `database::*` (the
  migrations) for up to a minute before it gives up, instead of exiting on `function_not_found`.
- **The repository on GitHub**, with the default branch pushed: iii cloud builds what is there.

## 11. Anti-patterns

- A driver, an ORM or a cloud SDK imported into a worker of the project.
- Two domains in one worker, a worker that registers another domain's functions, or a worker per table or per
  entity.
- A library rewritten by hand, or a helper program started from a worker to use a library of another SDK
  language, to avoid a second language.
- A business rule of the project inside a reusable worker.
- Your own WebSocket or SSE server for live updates.
- `iii-stream`, `pubsub` or `stream::*` in a new project.
- The whole record in a change event instead of an id and a revision.
- A notice before the commit, or a notice without a revision.
- Trusting a `tenant_id` that comes from the client.
- Infrastructure functions on the public door, or `match("*")` in `expose_functions`.
- An observer for something that must not be lost.
- Files in base64 through the engine.
- Different versions across the engine, the SDKs and `iii-browser-sdk`.
- A key written as a value, a `secret://` reference only the code's defaults know, an invariant that only a database
  role keeps, or files kept on the worker's disk (section 10).

## 12. Checklist for a new backend

- [ ] List the domains. Each becomes a worker, owning its tables.
- [ ] For each infrastructure need, find the registry worker and add it with `compose::add`. When none exists, write
      a generic worker that other projects can reuse (section 7).
- [ ] Define each domain's functions: reads, commands and the `x::on-changed` event, with closed schemas.
- [ ] Write the migrations in plain SQL, and the step that applies them.
- [ ] Name every key as `secret://NAME` in the config of the worker that reads it, set it with `secrets::set`, and
      check them when the worker starts.
- [ ] Set up `rbac-proxy`: authentication, middleware, the observer hook and a minimal allowlist.
- [ ] In the clients: observe, read, apply by revision and read again on reconnect.
- [ ] Choose each worker's language (sections 4 and 8).
- [ ] Pin the versions, commit the lock and try every function with `iii call`.
- [ ] Write the `cloud:` block (web, health route) and check every rule of section 10, so the first deploy to iii
      cloud needs no change.

## Related skills

- `iii-database`: read and change the engine's data by hand (inspect a table, try a query, fix a row), with every
  write shown in the iii app's Database.
- `iii-storage`: hand the user a file (an export, a report, a build) with a link that opens it in the iii app.
- `iii-native-ui`: give a worker its own screen in the iii app.
- `iii-cloud-deploy`: put the backend on iii cloud, from the account to the first deploy, with the person typing
  every key.
