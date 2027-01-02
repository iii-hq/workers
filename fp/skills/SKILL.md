---
name: fp
description: >-
  Move and reshape big values between iii functions without routing them
  through the model — fp::pipe worker-side pipelines plus pure
  lodash-style transforms (get, pick, omit, take, drop, map, filter, split,
  join, uniq).
---

# fp

The fp worker moves bulk data worker→worker. `fp::pipe` runs a short
pipeline in one call: each step calls a function and its result lands in
the next step's payload at `into` (default `/value`); the caller receives
per-step sizes and a preview — never the value itself. The ten `fp::*`
transforms mirror their lodash namesakes, take input at `value`, and run
inline as pipe steps, threading the transformed value itself onward — their
`{ value }` response wrapper appears only on standalone direct calls (fine
for small values).

## When to Use

- Fetch a document and persist it without reading it: `browser::fetch` →
  `fp::get {path: "/content"}` → `fp::take {n: 20000}` → `state::set`,
  all inside one `fp::pipe`.
- Move any big function result into another function's arguments — never
  re-type a large value into a call by hand.
- Reshape a list worker-side: `fp::filter {matches}` → `fp::map
  {path}` → `fp::uniq` as pipe steps.
- Top-N worker-side: `fp::sortBy {path}` → `fp::reverse` → `fp::take {n}`
  as pipe steps.
- Probe a bulk result's shape cheaply: a `fp::get` step with a wrong
  `path` fails naming the keys that were available.
- Slice or subset a small value directly: `fp::take`, `fp::pick`,
  `fp::omit`, `fp::split`, `fp::join`.

## Boundaries

- Pipe steps run with the fp worker's authority, and the approval gate is asked
  about the `fp::pipe` call alone, so `fp::pipe` is not agent-callable without
  approval by default; the pure transforms are (see iii-permissions.yaml). A
  step you may not call yourself is refused with the pipe.
- Refused as steps: `shell::*`/`coder::*`, observer control
  (`engine::observers::dispose`; observe through `harness::observe`), `engine::workers::register`, nested pipes, `fp::batch` as a step (a batch is not a pipe step),
  and the agent-policy hard-denied classes (session writes/`approval::*`,
  credentials via `configuration::*`/`oauth::*`/`secrets::*` (but
  `secrets::list`/`get`/`status`/`detect`) and `auth::get_token` and its like, who is on a team via `identity::*`
  (but `identity::team::get` and `identity::servers::list`), the team chat via
  `chat-client::*`/`chat-server::*` (but `chat-client::status`/`person::list` and
  `chat-server::status`), model spend via
  `router::*`/`provider::*` (but `router::models::list`/`get`/`budget`/`supports`
  and `router::provider::list` are allowed), turn control via `harness::*`/`run::*`, bus
  internals (with `queue::publish`, what changes a queue, `bridge.invoke`/`bridge.invoke_async`, `mcp-server::handler` and `gantry::middleware`), event hooks (`*::on-*`, `*::on_*`), `voice::choices::set`/`remove`/`check`, `voice::voices::sample`, `voice::talk::*`, `voice::models::download`/`remove`, terminals and console UI, and every
  other call the agent policy denies) — call those directly. So is `workflow::start`, which needs the
  caller stamp a direct call gets; `workflow::status`/`stop` are allowed. Session reads (`session::get-attachment`,
  `session::read-attachment`, `session::messages-tail`, …), `state::*` and the kanban planning writes
  (not deletes) stay allowed on purpose, but no step writes state in the scopes `harness_*`, `approval_*` and
  workflow's own (`workflow_run` and the like); write the scope in the step's own payload. In a `fp::batch` give each `session::read-attachment` `max_chars: 4000`
  (its default window is larger than the 16 KB an entry keeps) and read the rest of a long file with direct
  calls from its `next_offset`.
- While the approval gate runs, a step naming another namespace is refused;
  call it directly with `namespace`.
- The first pipe step receives no threaded value — start with a producer
  (a fetch, `state::get`) or seed a leading transform via `payload.value`.
- 1–12 steps, 120 s per bus step; the whole pipe must fit the caller's
  dispatch timeout. Transforms error on type mismatches instead of silently
  threading `{}`; `map` errors when a path matches no element (pointers
  pluck stored fields, not computed properties like `/length`).

## Functions

- `fp::pipe` — `{ through: [{function, payload?, into?, namespace?}], preview_chars? }`
  → `{ steps: [{function, chars}], value_preview }`.
- `fp::get` / `fp::pick` / `fp::omit` — pointer extract / key
  subset / key drop.
- `fp::take` / `fp::drop` — first-n / skip-n on strings and arrays.
- `fp::map` / `fp::filter` / `fp::uniq` / `fp::uniqBy` — pluck /
  partial-object match / dedupe / dedupe by a pointer key on arrays.
- `fp::differenceBy` — `value: [array, ...arrays to exclude]`: the elements
  of the first array whose pointer key is in none of the others.
- `fold: true` on `fp::uniqBy`, `fp::differenceBy` and `fp::coverage`: a
  string key is compared trimmed, lowercased and with each run of whitespace
  made one space; the elements, and the keys coverage reports, stay as written.
- `fp::coverage` — `value: [expected, got]`, `path`, `ordered?`: reconcile by
  pointer key (compared as strings) → `{ expected, got, missing, unknown,
  duplicate, null, unkeyed, misplaced (only with ordered), complete, exact }`.
  `complete`: nothing missing or unknown, no null or keyless element; `exact`:
  also no duplicate or misplaced key. An expected element with no key or a
  repeated key errors naming its index.
- `fp::split` / `fp::join` — string ↔ array.
- `fp::size` / `fp::nth` — count a collection / element at index
  (negative counts from the end).
- `fp::getOr` — pointer extract with a `default` on a miss.
- `fp::compact` / `fp::flatten` — drop `null` elements / unnest one level.
- `fp::sortBy` / `fp::reverse` — stable ascending sort by pointer
  (`""` = the element itself) / reverse.
- `fp::sum` / `fp::mean` / `fp::min` / `fp::max` — fold an array of numbers to
  one number; `path` plucks the addend from each element
  (`fp::sum {path: "/amount"}` over rows). Integer inputs fold to an integer,
  a non-numeric element errors rather than being skipped, and an empty
  mean/min/max errors (an empty sum is `0`). `min`/`max` return the NUMBER,
  not lodash's `…By` element, so a `fp::when` guard can compare it directly.
- `fp::groupBy` / `fp::countBy` — bucket or count array elements by a plucked
  key (`""` = the element itself): `{ key: [elements] }` / `{ key: count }`.
  Per-key totals are `fp::groupBy` then `fp::sum` over a bucket. A null or
  container key errors rather than collapsing distinct groups into one bucket.
