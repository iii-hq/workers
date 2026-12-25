# state

Distributed key-value state storage with scope-based organization and an
observable change event. Values are addressed by a `scope` (namespace) and a
`key`, shared across every worker connected to the engine, and persisted
through a pluggable adapter (`kv` or `redis`). Callers reach the store
through `state::set`, `state::get`, `state::delete`, `state::update`,
`state::compare-and-set`, `state::list`, `state::list_keys` and
`state::list_groups` (the [Functions](#functions) table lists every function
the worker provides), and after every
successful mutation the worker calls `state::on-changed` with a
`state:created`, `state:updated`, or `state:deleted` event, so downstream
functions observe data changes without polling. This worker is the
standalone migration of the engine's legacy built-in state service.

## Install

Workers can reserve private scopes with `state::claim-namespace`. Their internal
`<worker>::state::compare-and-set` accessor accepts `durable: true` to persist
the scope before acknowledging the operation. It also persists on an unmatched
retry, so a cleanup that previously changed memory but failed to persist can be
retried safely. The default is `false`; the public state API is unchanged.
The `<worker>::state::*` accessors belong to `state`, which registers them for
each worker that claims a namespace, so the function list of `state` can show
another worker's name, such as `cron::state::get`.
The namespace has no delete accessor: a swap to `null` removes the key, where
the public `state::compare-and-set` stores a `null`. `expected` and `get` do not
tell the two apart. The nulls older versions left in a scope are removed when it
is claimed and at every boot. With
the file-based `kv` adapter the scope's file and its directory are synced to the
disk first, so an acknowledged write survives a power cut; with `redis`,
durability is the server's own.
The private response includes `durable: true` only after a requested flush
succeeds, allowing callers to detect workers that do not support the option.
It also includes `volatile: true` when the adapter keeps nothing past the
worker's process (`kv` with `store_method: in_memory`): the flush succeeded,
and the write is still lost when the worker stops. The field is absent with
every other adapter.

```bash
iii call compose::add worker=state
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.

## Functions

| Function | Input | Returns | Fires |
|---|---|---|---|
| `state::set` | `{ scope, key, value }` (`data` accepted as an alias for `value`) | `{ old_value, new_value }` | `state:created` (new key) or `state:updated` |
| `state::get` | `{ scope, key }` | the value, or `null` | — |
| `state::delete` | `{ scope, key }` | the deleted value, or `null` | `state:deleted` (even when the key did not exist) |
| `state::update` | `{ scope, key, ops }` — ordered atomic ops: `set`, `merge`, `increment`, `decrement`, `append`, `remove` | `{ old_value, new_value, errors }` | `state:created` or `state:updated` |
| `state::compare-and-set` | `{ scope, key, expected?, value, create? }` — writes `value` only when the stored value equals `expected`; without `expected`, only when the key is absent or holds `null`; with `create: true` (and no `expected`), only when the key is not there at all | `{ swapped, current? }` — `current` is the stored value when the swap did not happen | `state:created` or `state:updated` when it swaps |
| `state::barrier` | `{ event, condition_config: { id, expect, key_from?, carry? } }` — records one arrival at the barrier `id`: `expect` is a count or the list of arrival keys, `key_from` a JSON pointer to the arrival key in `event` (default `/key`), `carry` a JSON pointer to the value to keep (default: the whole event) | `{ decision: "allow", payload, reason }` exactly once, on the arrival that completes the set (`payload` carries every arrival's value); `{ decision: "skip", reason }` otherwise | — |
| `state::claim-namespace` | `{ functions_prefix, scopes }` — `functions_prefix` must equal the calling worker's name | `{ claimed, scopes, functions }` — the scopes leave the public `state::*` functions and `state::on-changed`; `claimed` is `false` when the worker already owned them all; `functions` names its accessors (next row) | — |
| `<prefix>::state::get`, `<prefix>::state::list`, `<prefix>::state::compare-and-set` | as `state::get`, `state::list` and `state::compare-and-set`, limited to the scopes the worker `<prefix>` claimed; `compare-and-set` also takes `durable`, and a `null` value removes the key (see [Install](#install)) | as their public counterparts; `compare-and-set` adds `durable` and `volatile?` | — (internal: registered by the first `state::claim-namespace` of `<prefix>`, and at every boot for each namespace claimed before) |
| `state::list` | `{ scope }` | flat array of every value in the scope | — |
| `state::list_keys` | `{ scope }` | `{ keys }` — the keys stored in the scope, adapter order (additive; no builtin counterpart — added for the console state UI, whose per-item navigation `state::list`'s values-only shape cannot drive) | — |
| `state::list_groups` | `{}` | `{ groups }` — sorted, deduplicated scope names | — |
| `state::entries` | `{ scope, cursor?, limit?, prefix?, keys?, reverse? }` — `cursor` is the previous page's `next_cursor`; `limit` defaults to 100, at most 500; `prefix` selects the keys that start with it; `keys` names them, at most 500; `reverse` gives the greatest keys first | `{ entries: [{ key, value }], next_cursor?, total, order? }` — one page in byte order of the keys, or the reverse (see [Reading a scope](#reading-a-scope)) | — |
| `state::scopes` | `{}` | `{ scopes: [{ name, keys }] }` — every scope with its number of keys, sorted by name | — |
| `state::watchers` | `{ scope, key? }` — without `key`, whoever listens to any key of the scope | `{ watchers: [{ target, worker?, label?, exact }], total }` — the functions a write would reach, at most 100 (see [Who reacts to a key](#who-reacts-to-a-key)) | — |
| `state::scope-options` | `{}` | `{ options: [{ value, label, detail }] }` — the 64 scopes with the most keys, as the options of a widget's parameter (internal; see [Native app](#native-app)) | — |
| `state::ui-content` | `{ path }` | `{ content, content_type }` — content function for the injected console UI (internal; see [Console UI](#console-ui)) | — |
| `state::native-ui` | `{ path }` | `{ content, hash, size }` — the bundle of the app for the iii app (internal; see [Native app](#native-app)) | — |
| `state::on-changed` | the change event (see [Observing changes](#observing-changes)) | the same event | — (observe it; private: only this worker calls it) |
| `state::on-config-change` | the `configuration:updated` event of the worker's entry (ignored) | `{ ok: true }` — internal: the target of the worker's observer of `configuration::on-updated`; it re-reads the entry and applies it (see [Configuration](#configuration)) | — |

The `harness_binding` and `harness_binding_owner` scopes are reserved
control-plane state: public functions reject direct access, omit them from
group listings, and never emit their bookkeeping writes as state events.

Every write refuses a value that the store could not read back after a restart,
and changes nothing: one nested more than 122 levels deep (arrays and objects),
or with the key `$serde_json::private::RawValue` in an object. For
`state::update` and `state::barrier` it is the value that would be left stored;
a barrier puts two levels around what an arrival carries, so that has 120.

With `store_method: file_based`, a new scope is refused when its name takes more
than 247 bytes as a file name: `A-Z a-z 0-9 - _ .` take one byte each, and any
other character three for each of its bytes in UTF-8.

### Reading a scope

`state::list` returns the values without their keys, all in one reply.
`state::entries` returns both, in pages:

- The order is the keys' byte order, and a page starts after the key its
  cursor names; with `reverse`, the greatest keys first, and a page starts
  below that key. A key that stays in the scope the whole time comes exactly
  once, whatever is written or deleted between two pages.
- A page ends at `limit` entries or at about 1 MB of JSON, never inside a
  value. A value larger than that comes alone, whole.
- With `redis`, `state::entries` runs a Lua script, so the Redis user needs
  the right to run scripts. A user with read-only rights on the keys
  (`%R~…`) cannot use it, even with that right. `state::get`, `state::list`
  and `state::scopes` need neither.
- A value over 8 MB is not sent, because a reply over the engine's 16 MiB
  frame closes the worker's connection. Its entry is
  `{ key, value: null, omitted_bytes }`.
- `next_cursor` is absent on the last page, and only there. A page may have
  fewer entries than `limit`, or none, and still carry it: the keys it was
  about to return were deleted meanwhile. So read until there is no cursor,
  not until a page comes empty.
- `total` counts the scope's keys now, or those that match `prefix`.
- `keys` reads the ones it names, without going over the others: the cost is
  theirs, not the scope's. It leaves out the ones that are not there, which
  tells a missing key from one that holds `null` (`state::get` answers `null`
  for both), and `total` counts the whole scope. `prefix` and `limit` do not
  apply; more than 500 is refused with `INVALID_KEYS`.
- `order` places the page among the changes: every change whose event has an
  `order` up to it is in the page (see
  [Observing changes](#observing-changes)). So a reader that observes first
  and reads after knows, for each key, whether the event or the page is newer.

### Who reacts to a key

`state::watchers` answers which functions a write of a key reaches, before it is
written. iii lets any function be observed, so it asks the engine who observes
`state::on-changed`, which is told of every change, and who observes the
functions that write (`state::set`, `state::update`, `state::delete`,
`state::compare-and-set`). It evaluates their filters with the code that decides
the deliveries, each against the input of the function it observes:

- `exact: true`: every write of the key reaches it. `exact: false`: it may
  react, because that depends on the write (a filter on `input.new_value.*`,
  `input.old_value.*`, `input.writer.*`, `caller.*` or a single
  `input.event_type`), because it observes only one of the functions that write,
  or, without `key`, on which key it is. A function whose filter cannot match is
  not listed.
- One row per function: two observers of one target, or two replicas of its
  worker, are one. The exact ones come first. `total` counts past the 100 rows.
- `worker` is the worker that observes, when the engine knows its name.
- An agent's observer (`harness::observe`) always has the target
  `harness::observer::deliver`, whatever it does in its chat. Its row says
  `label: "An agent in a chat"`, one per observer, and is never `exact`: the
  conditions an agent declares run in the harness, after the delivery. Which
  chat it is, the engine does not say.
- Left out: observers that are not delivering (suspended, pending, refused,
  disposed), and open screens, which show a value and do not react to it: the
  ADE's tabs, the iii app and an `iii observe` in a terminal (targets under
  `iii::`, `iii-desktop::` and `cli::observe::`).
- With `events_enabled: false` no change is told, so only the observers of the
  functions that write are listed.
- An empty list says that nobody observes, not that nothing depends on the key:
  a function that reads it on a schedule, one that follows the engine's traces
  or logs, and one that observes whoever calls this worker are not seen.

It tells the names of functions and workers, never the filters, which may quote
values. Allow it to whoever may call `engine::observers::list`: the worker asks
for itself, so an RBAC session's own limits on that list do not apply here.
`WATCHERS_ERROR` when the engine does not answer.

## Console UI

The worker ships its console UI into any running console (the injectable-UI
protocol, `iii/tech-specs/2026-07-17-injectable-ui`) — three contributions,
one module each under `ui/src/`:

| Module | Slot | What it does |
|---|---|---|
| `ui/src/page/` | `host.pages` | the state-manager page (page `state-manager`): browse scopes → keys → edit one value as JSON and save it back with `state::set` |
| `ui/src/configuration/` | `host.configForms` | deliberate form for the `state` entry in global Settings (adapter picker, persistence, change-event gate, limits) |
| `ui/src/function-call-message/` | `host.functionCalls` | how `state::set` / `state::get` calls render in chat and the traces span view (overrides the console's built-in family for those two ids; errors and other `state::*` ids fall through) |

`ui/page.tsx` is the esbuild entry: a thin `setup(host)` composing the three
registrations plus the shared scoped stylesheet (`ui/src/lib/styles.ts`).

The page is **live**: it observes `state::on-changed` once per tab (no
filters = every scope/key, `capture: ['output']`, the console host handing
the handler the event) with a per-tab handler as
the target (`iii::state-ui::events::<browserId>`), and applies the
created/updated/deleted events in place — new scopes and keys appear as
they are written, an open item editor updates in place when clean, and
unsaved edits are never clobbered (a "changed on the server" notice offers
the incoming value instead). The observer is disposed with the page; the
`iii::` prefix keeps the per-event invocations out of the trace feed.

- Build: esbuild over `ui/page.tsx` and `ui/styles.css` (`cd ui && pnpm
  build`; `build.rs` does this automatically) with `react` and
  `@iii-dev/console-ui` external — they resolve through the console's
  import map at runtime. Types come from the workspace-linked
  `packages/console-ui` (repo-root pnpm workspace).
- Deployment: boot observes `ade::ui::asset` twice, with args
  `{ kind: 'script', path: 'state/page.js' }` and
  `{ kind: 'style', path: 'state/styles.css' }`, both targeting
  `state::ui-content`; the ADE worker fetches, hashes, and serves the assets,
  and drops them when this worker disconnects. The
  stylesheet is scoped under `[data-iii-ui="state"]` and mounted as a
  `<link>` (styles-before-scripts on boot, link-swap on change).
- Dev loop: run `cd ui && pnpm watch` and start the worker with
  `III_STATE_UI_WATCH=1` — it polls `ui/dist/` and replaces a changed
  asset's observer, hot-swapping it in every open console tab.

## Native app

The worker also ships an app for the iii app (phone, tablet, computer),
published as `state::native-ui` and built from [`native-ui/`](native-ui) with
the `@iii-dev/native-ui` SDK. It needs catalogue 5.

- **Home**: the keys the person pinned, as the control each value asks for, then
  the scopes, the most active first. Nothing moves while a page is open: the
  order is taken when it opens and when the person comes back to it, a new
  scope goes at the end, and counts and times change in place. A number is a figure with what it did since
  the app opened. A boolean is a switch when it is the flag of the key: the whole
  value, a field named `enabled`, `on` or `active`, or the only field besides a
  percentage, which is a slider. The card names the field it writes when its
  name doesn't say it (`enabled`, `on` and `active` do). Any other record is
  shown, not switched: an order is not refunded by a tap.
  Scopes a machine names (`session-<uuid>`) are one row with a count. In a wide
  window the scopes, the keys and the value stand side by side; the value says
  the last writes seen, and who listens. Where the value would have less than
  400 dp (the host's `iii.env.width`), the keys narrow to 240 dp, and past that
  a key opens over the keys with a way back to them; a host that doesn't say
  its width keeps the three side by side. The save bar puts its buttons under
  the count where they would not fit beside it.
- **Live**: every write as it happens: the field that changed, before and after,
  and the function that wrote it, in the order the store made them, of one
  scope or all, of one kind of change or all. A pause holds the list and counts
  what arrives. The app has no history: it says when it began to watch.
- **A scope**: a table with a summary per column when at least 80 % of its
  values are objects that share their fields, else a list. Both open with the
  greatest keys first, the newest of keys that grow (`order-4822`, a time), read
  with `reverse`; in the list a key heard changing keeps its place and says
  when, and a key created while it is open comes at the top.
  In a wide window the table opens with its first row beside it. It reads up to
  2,000 keys and says how many of the scope that is. A search looks at the keys and at
  every text and number in their values; past the 2,000 it also asks for the
  keys that begin with the text, and it says what it did not look at.
- **A key**: the value by its types, and its JSON. A key has one edit, wherever
  it is open, kept while the app runs. A save writes only the fields that
  changed, with `state::update`; when somebody changed the same field meanwhile
  it stops and shows both values, and when the store changed anything besides
  the edit it says what. A value of more than 3,000 fields is shown as JSON, to
  read; one over about 500 KB or 10,000 fields is not shown. A number past 2^53
  is shown as rounded and never written back. Beside it, who wrote it last, when
  what that write left is still there, and who listens to the key, and who only
  may.
- **Turning a switch on** asks first when a function reacts to the key, or may,
  and says how many; or when the person marked the pin to always ask. When the
  worker cannot tell who listens, only the mark asks, and nothing is claimed.
- **Widgets** for the iii app's Home: a pinned key, the pinned switches, the
  live rate, and a scope counted by one of its fields. They show values only of
  pinned keys and, in the last one, of the field chosen for it; without a field
  it shows none. The first one is told its key by the pin's number, which does
  not change when pins move and is not given to another key: after an unpin the
  widget says so. Each draws only whole rows in the body's box the host gives
  it under its header, and writes its numbers as the person's locale groups
  them (the scopes the form offers, asked without a locale, as English does).

What is on screen follows the events: of each key, the change with the greatest
`order` wins, whatever order they are heard in, and nothing is read again once
a read of the key has answered: until then, changes heard say nothing of those
made before, and the store is asked whatever they are. The store is asked
again after a disconnection, for a key this app wrote until its
event comes, and, on a Redis whose user may not read the clock, for the keys
whose events do not follow one another. It is asked too for a change older by
its `order` that goes on from what is shown, or from what a change heard after
it left: the store's `order` went back, or the value came back to what it was
in an instant (a switch turned off and on). A store whose `order` goes back
costs a read, not a wrong screen; only an older change given a greater `order`
(a store that lost writes, a failover to a replica that is behind) can leave a
page behind its store until it is read again. The questions go
together, in one call a second at most and a tenth of the time, never more than
half a minute apart; one that fails is repeated with a growing pause, and while
a key is in doubt for more than three seconds the page says it is not live.

Fields are shown by what they tell, the same on a key's page, in a table and on
the cards, since the store hands them in alphabetical order: choices, numbers,
yes or no, times, texts (an object with a `name`, `title` or `label` reads as
one), then objects and lists, by name within each; the fields most keys of the
scope have come first. Inside a value an object's name comes first. A field
whose numbers have at most two decimals, some of them two, shows two (189.90).

Pins, the view of each scope and hidden columns are kept on the device, by
name; values never are.

To work on it: `pnpm --dir state/native-ui test` runs the app in the SDK's test
host; `pnpm --dir state/native-ui watch` with the worker started with
`III_STATE_NATIVE_UI_WATCH=1` reloads an open page with each build. How a
worker ships such an app is in
[`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## Observing changes

`state::on-changed` is the change event. After every committed write the
worker calls it with the event, and its handler returns that event, so
observers see it as the call's `input` and `output`.

| Function | Args | Delivery | Event |
|---|---|---|---|
| `state::on-changed` | none; filter on `input.scope`, `input.key`, `input.event_type` | iii delivers every call to each observer whose filters match | `{ type: "state", event_type, scope, key, old_value, new_value, writer?, order? }` |

```typescript
iii.registerFunction('orders::on-status-change', ({ output: event }: { output: StateEvent }) => {
  // event: { type, event_type, scope, key, old_value, new_value, writer?, order? }
})

const observer = iii.observe(
  {
    function_id: 'state::on-changed',
    filters: { 'input.scope': { $eq: 'orders' }, 'input.key': { $eq: 'status' } },
    capture: ['output'],
  },
  'orders::on-status-change',
)
await observer.ready()
```

The target receives the `Observed` envelope; its `output` is the event:

```json
{
  "type": "state",
  "event_type": "state:updated",
  "scope": "orders",
  "key": "status",
  "old_value": { "status": "pending" },
  "new_value": { "status": "shipped" },
  "writer": { "function_id": "checkout::confirm", "worker_name": "checkout" },
  "order": 1797793257148795
}
```

- `event_type` is one of `state:created`, `state:updated`, `state:deleted`;
  `old_value` is `null` for created keys and `new_value` is `null` for
  deleted keys.
- `writer` is who called the `state::*` function: `function_id` is the
  function the write was made from, absent for a call made outside any
  function (a script, the iii app, `iii call`). The whole field is absent
  when the engine does not say.
- Filters read any field of the event: `input.scope`, `input.key`,
  `input.event_type`, `input.old_value.*`, `input.new_value.*`. With no
  filters an observer receives every change.
- The target receives the `Observed` envelope; with `caller` captured (the
  default capture is `input`, `output`, `caller`) its `caller.function_id` is the `state::*` function that made the write
  and `caller.parent` the worker (and function) that called it. Filters on
  `caller.parent.worker_name` select or skip one writer's changes.
- Every committed write emits: `state::set`, `state::update`,
  `state::delete` (even of a missing key) and a swapped
  `state::compare-and-set`. Private namespaces never emit, and
  `events_enabled: false` silences the function.
- Delivery is asynchronous: targets run after the write completes, and a
  target's failure never rolls the write back. With nobody observing,
  nothing is built or called.
- Writes made within milliseconds of each other can be delivered in any order,
  also when each was awaited before the next. `order` tells which came last: a
  number that grows with each change of the store, taken where the change is
  made. A target that keeps a copy of a value keeps the `order` it came with,
  and ignores an event with a smaller one. It is a count that follows the clock
  (microseconds since the epoch), and is one more than the last one when the
  clock is behind it; it is not a sequence without gaps, and compares only
  changes of one store. The store keeps the last one, so it goes on growing
  when the clock goes back, also after a restart.
- With `kv`, the last `order` is kept in `last-order`, next to the scope files,
  with each save: a store that dies before a save may give again the places
  of the changes it lost.
- With `redis`, `order` comes from the server's clock, inside the write, and
  the last one is kept in the key `iii-state:order` by the same script: the
  changes of every worker on that Redis are in order whatever its clock does.
  A failover to a replica that missed writes goes back to the last one it has.
  A Redis user that may not run `TIME`, or not touch that key, gets events
  without `order`, and its writes go on.
- The function is private: any call from another worker is refused with
  `FORBIDDEN`, so its observers see real changes only. The observer's
  metadata reaches the target as the call's metadata sidecar.

## Configuration

| Field | Default | Description |
|---|---|---|
| `adapter` | `kv` | Storage adapter: `kv` (in-process; `store_method: file_based` — the default, persisting under `file_path`, default `data/state` relative to `III_COMPOSE_DIR` — or `in_memory`, volatile) or `redis` (`redis_url`, default `redis://localhost:6379`). Restart-tier: a runtime change is logged and takes effect at the next worker start. |
| `events_enabled` | `true` | Call `state::on-changed` after every committed write. Applied live. |
| `max_value_bytes` | unset (no limit) | Reject `state::set` writes whose JSON-serialized value exceeds this many bytes (`VALUE_TOO_LARGE`). Minimum `1`. Applied live. |
| `save_interval_ms` | `5000` | Persistence flush cadence (ms) for the file-backed `kv` adapter: a rest of this long between two saves. `100`–`3600000`. Applied live by respawning the adapter's save loop (hot-retune; no-op for in-memory/redis). |

In a sealed run, make the folder `data/state` beside the compose file before the
first start (`mkdir -p data/state`), or set `adapter.config.file_path` in
`config_override` to a folder that exists.

A save writes each changed scope to a temporary file, syncs it to the disk and
only then renames it over the old one, and at the end syncs the directory: a
power cut leaves the old file or the new one, whole, never an empty or torn
scope, and undoes no save that was over. What was written since the last
save is lost then; a `durable` write is not. The changed scopes are synced side
by side, up to 64 at once, off the request path: on an NVMe SSD a save of 150
takes about 30 ms and one of 3,000 about half a second, and a durable write
asked for meanwhile waits for one round of them, about 15 ms.

When the worker stops, what is not saved yet is saved first. Compose kills it
after 10 s, so it waits for the disk for at most 5 s: past that the rest is
written and renamed without a sync, with a warning in the log. An ordinary stop
loses nothing then; a power cut in the next seconds could.

Configuration is owned by the `configuration` worker — edit it from the
console (**Configuration → Workers → state**) or seed it once via the
worker's config block in `config.yaml` on first boot. `events_enabled` and
`max_value_bytes` apply on the next write, `save_interval_ms` hot-retunes
the save loop, and `adapter` takes effect on the next restart. An entry or
seed written by a release before 0.26 names the `events_enabled` knob
differently; the worker rewrites the stored entry to the field names above
when it boots, before it reads it.

### Requires removing the legacy built-in state service

The legacy built-in state service also owns the `state::*` functions. Two owners of the same surface on one engine collide —
whichever registers last wins — so this worker requires it to be
absent: omit it from the engine's `config.yaml` (a config that doesn't list
a worker won't run it).

On boot, this worker queries the engine for connected workers and refuses to
start with a clear error if the legacy built-in is still active, so a stale config
fails loudly instead of silently racing the built-in worker for ownership of
`state::*`.

**Store migration:** if the builtin used a file-based `kv` store, point this
worker's `adapter.config.file_path` at the builtin's existing directory
(the default engine config used `./data/state_store.db`). The on-disk format
(one rkyv `.bin` file per scope) is identical, so the existing data loads
as-is — no export/import step.

## Latency

The builtin ran in-process inside the engine, so a `state::*` call cost
microseconds; as a standalone worker every call crosses the engine⇄worker
WebSocket, which puts round-trips in the low-millisecond range. That
order-of-magnitude delta is inherent to the migration and applies to every
externalized builtin. A formal benchmark was waived by project decision
(2026-07-06).

## Parity vs builtin

| Behavior | Builtin | This worker |
|---|---|---|
| Function ids | `state::set/get/delete/update/list/list_groups` | same (exact) |
| `set` input | `{scope, key, value}` (`data` alias) | same |
| Events | `state:created`/`updated`/`deleted`, payload `{type:"state", event_type, scope, key, old_value, new_value}` | same plus `writer`, as the input and output of `state::on-changed` |
| Selecting events | `scope` / `key` equality, `condition_function_id` | observer filters on any event field (`input.scope`, `input.key`, `input.event_type`, …) |
| Per-subscriber metadata | forwarded to handlers via call_with_metadata | the observer's `metadata`, delivered by iii as the sidecar |
| Store adapters | kv (in_memory/file_based), redis, bridge | kv, redis (bridge not ported — see docs/adr/0001) |
| kv on-disk format | rkyv `.bin` per scope | identical — builtin data loads as-is |
| `save_interval_ms` | default 5000ms, floor 100ms, hot-retune | same; each file is synced to the disk before it replaces the old one |
| `max_value_bytes` | guards `set` only, `VALUE_TOO_LARGE` | same (code is the message prefix) |
| Error codes | coded `ErrorBody` (`SET_ERROR`, ...) | code as message prefix (SDK handler errors carry a message) |
| Durability | store dies with the ENGINE process | store dies with the WORKER process (ADR 0001; file_based/redis unchanged) |
| Latency | in-process µs | engine⇄worker WS round-trip (low ms) — formal benchmark waived by project decision 2026-07-06 |
| Telemetry (`track_state_*`) | engine-internal counters | none — out of scope for this migration; lands with the shared worker observability story |
