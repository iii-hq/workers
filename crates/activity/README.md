# iii-activity

The shared crate of the **activity provider contract** of the local control plane. Every Rust
provider (harness, workflow, ide, browser, cron) and the `control-plane` worker depend on it by path:

```toml
iii-activity = { path = "../crates/activity" }   # from a worker folder
```

**The JSON is the contract, not this crate.** A Node (or any) worker becomes a provider by
registering the same functions and producing the same JSON by hand; the crate is the Rust way to do it.

## What a provider registers (prefix `<p>` = `manifest.provider`)

| Function | Required | Notes |
| --- | --- | --- |
| `<p>::activities::snapshot` | yes | carries the manifest in its `metadata` under `iii.activity_provider` |
| `<p>::activities::on-changed` | yes | **private** event function; its handler returns the event it is called with |
| `<p>::activities::command` | if any activity has an action | `stop`, `pause`, ..., `admit` (with `lease_id`) |
| `<p>::activities::respond` | if it publishes attention items with actions | |
| `<p>::activities::inspect` | no | local details only |

`command`, `respond` and `inspect` refuse every caller that is not the worker registering
`control-plane::status` (`CallerCheck`, same check as the harness's `is_registrant`), with `FORBIDDEN`.

The control plane finds providers with `engine::functions::list` (metadata key `iii.activity_provider`,
`contract: 1`), **observes `on-changed` first** (`capture: [input]`, so the event arrives as
`{"input": <event>}`), then calls `snapshot`.

## The JSON

* `ActivityRecord`: `id = "<namespace>:<provider>:<kind>:<external_id>"` minted by the provider
  (`activity_id`), free-text `kind` and `capabilities`, `observed_state`, `process {pid, start_time, pgid?}`,
  `revision`, ms timestamps. Names and attributes hold only safe parts: never argv, env, URL, prompt, path.
* Event (`ProviderEvent`): `{instance_id, instance_started_at, seq, at, op, activity?, attention?, attention_id?}`;
  `op` is `upsert | attention_set | attention_clear`; `seq` is +1 per event from 1 per instance and
  `activity.revision == seq`. Emit **after** committing your own state, and only if someone observes.
* Snapshot: request `{since_ms?, cursor?, limit?}`, response `{instance_id, instance_started_at, as_of_seq,
  activities, attention, cursor}`; `as_of_seq` is read before the page is built.
* Command: `{command_id, activity_id, external_id, kind, action, args, keep_external_ids?, lease_id?, authority}`
  -> `{status: completed|accepted|refused|failed, reason?, message?}`.
* Respond: `{attention_id, action_id, input?, by: {origin, actor}}`. Inspect: `{activity_id, external_id, kind}` -> `{details}`.

## Execution Context

`ExecutionContext` is the baggage of W3C (`iii.activity.id`, `iii.activity.root`, `iii.project.id`,
`iii.session.id`, `iii.message.id`, `iii.workflow.run`, `iii.workflow.node`). `current()` reads it,
`with_context(&ctx, fut)` sets it for `fut`, `spawn(fut)` keeps it (and the invocation scope) across
`tokio::spawn`, `ctx.child(activity_id)` acts as another activity. Work that outlives the invocation
must store the context in the provider's own record and restore it with `with_context`.

## Admission

`admission::request(iii, AdmissionRequest)` asks `control-plane::resources::request` (1000 ms default)
and returns `Decision::Unavailable` when the function is missing, errors or times out: the provider then
proceeds and records `admission: "unavailable"`. `admission::release(iii, lease_id)` is best effort.
`command_parts(argv)` gives `basename(argv[0])` and `argv[1]` only when it is a plain word.

## Testing

`--features testing` adds `testing::FakeProvider` (N in-memory activities; `add`, `update`, `finish`,
`remove`; every update stamps `attributes.emitted_at_ms`). As a process:

```
cargo run --example fake_provider --features testing -- --url ws://127.0.0.1:49134 --provider fake --count 100
```

reads `add <n>`, `update <i|id>`, `finish <i|id>`, `remove <i|id>`, `list`, `quit` on stdin.
`tests/engine.rs` runs the contract against a live engine (`III_ENGINE_WS_URL`, `III_E2E_REQUIRE=1`).

## Hidden from agent catalogs

Every function `ProviderRuntime::register` creates (`snapshot`, `on-changed`,
`command`, `respond`, `inspect`, `start`) carries `metadata.internal = true`
(on `snapshot` next to the manifest), so the default `engine::functions::list`
does not offer them to agents. A reader that discovers providers lists with
`include_internal: true`.
