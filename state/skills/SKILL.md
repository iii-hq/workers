---
name: state
tags: state, key-value, storage, observe, reactive
description: >-
  Shared, adapter-backed key/value store addressed by scope and key; observe
  `state::on-changed` to react to every create, update, or delete without
  polling.
---

# state

The `state` worker is a server-side key/value store. Values are addressed by a `scope` (namespace) and a `key`, shared across every worker connected to the engine, and persisted through a pluggable adapter (`kv` or `redis`). Callers reach the core store through six `state::*` functions called with `iii.call({ function_id: 'state::...', payload })`. The worker also exposes the reads `state::list_keys`, `state::entries`, `state::scopes` and `state::watchers`, and, for its own interfaces, the internal `state::ui-content`, `state::native-ui` and `state::scope-options`. Install it with `iii call compose::add worker=state`; it replaces the engine's legacy built-in state service, which must be removed from the engine config first.

State does not push updates to SDK clients. After every successful mutation the worker calls `state::on-changed` with a `state:created`, `state:updated`, or `state:deleted` event; functions that observe it react to data changes without polling. The `kv` adapter (default) supports `file_based` persistence (the default) or a volatile `in_memory` mode; `redis` proxies to a Redis backend. The function surface is identical across adapters.

## When to Use

- Two or more functions need shared state without standing up a separate database.
- A counter or per-entity document needs atomic partial updates instead of read-modify-write.
- A write in one function should cause side effects elsewhere (cache invalidation, audit logs, notifications, projections).
- You want a specific `scope`/`key` watched and reacted to only when that slot changes.

## Boundaries

- Schema-free by design — every value is opaque JSON. Use the `configuration` worker when entries need a registered JSON Schema and validation.
- Reads (`state::get`, `state::list`, `state::entries`, `state::list_groups`, `state::scopes`, `state::watchers`) never emit `state::on-changed`; only `set`/`update`/`delete` and a swapped `compare-and-set` do.
- Delivery to observers is asynchronous and does not roll back the write on a target's failure; a delete of a missing key still emits `state:deleted` with a null old value.
- Stream-shaped, broadcast-to-subscribers data belongs in the engine's stream surface, not here.
- The store lives in the worker process: the `kv` `in_memory` backend is lost when the worker stops. The default `file_based` backend (and `redis`) survives restarts.

## Functions

- `state::set` — write or replace the value at a `scope`/`key`; emits `state:created` or `state:updated`.
- `state::get` — read one value by `scope` and `key`.
- `state::delete` — remove a key and emit `state:deleted` with the prior value.
- `state::update` — apply ordered atomic ops (`set`, `merge`, `increment`, `decrement`, `append`, `remove`) to the stored value.
- `state::list` — enumerate every value stored in a scope, without the keys.
- `state::entries` — read a scope's keys with their values, one page at a time in key order; pass `next_cursor` back as `cursor` until it is absent. Takes `prefix` and `limit` (100 by default, at most 500), or `keys` to read only the ones it names. Prefer it to `state::list` for a large scope.
- `state::list_groups` — enumerate which scopes currently contain data.
- `state::scopes` — the same scopes, each with how many keys it holds.
- `state::watchers` — who reacts when a key of a scope changes (any key, without `key`): `{ watchers: [{ target, worker?, label?, exact }], total }`. It covers the observers of `state::on-changed` and of the functions that write. `exact: false` means it only may react, because that depends on what is written, how or by whom. Ask it before changing a flag other workers act on.
- `state::on-changed` — the change event: observe it, never call it (private to the state worker).

## Observing changes

Observe `state::on-changed` when a function should run automatically after a value changes — without polling `state::get`. It takes no args: select changes with filters on `input.scope`, `input.key` and `input.event_type` (any event field works, including `input.new_value.*`).

Reach for it when:

- A write in one worker should drive side effects in another (audit logs, cache invalidation, notifications, projections).
- You want only some changes: filters select them, for example `{ 'input.event_type': { $eq: 'state:deleted' } }`.

If you only need the new value inside the same function that wrote it, use the mutator's returned `old_value` / `new_value` instead of observing.

### How to observe

1. Register a handler: `iii.registerFunction('orders::on-status-change', handler)`.
2. Observe the change event with it:

```typescript
iii.observe(
  {
    function_id: 'state::on-changed',
    filters: {
      'input.scope': { $eq: 'orders' },  // omit to match every scope
      'input.key': { $eq: 'status' },    // omit to match every key in the scope
    },
    capture: ['output'],
  },
  'orders::on-status-change',
)
```

Filters take explicit operators (`$eq`, `$in`, `$ne`, …). To watch several specific keys, use `{ 'input.key': { $in: ['status', 'total'] } }`. Mutations that emit: `state::set`, `state::update`, `state::delete`, a swapped `state::compare-and-set`.

The handler receives the `Observed` envelope; with `capture: ['output']` its `output` is the event `{ type: "state", event_type, scope, key, old_value, new_value, writer?, order? }`, where `event_type` is one of `state:created`, `state:updated`, or `state:deleted`, and `writer` is `{ function_id?, worker_name? }`, the function and worker that wrote. Pass `{ metadata }` as the third argument of `iii.observe` to hand the handler a sidecar with every event.

Events of writes made close together arrive in any order, also when each write was awaited before the next. `order` is a number that grows with each change of the store: when the handler keeps the last value of a key, keep its `order` too and ignore an event with a smaller one. `state::entries` answers an `order` as well: every change up to it is in that page.
