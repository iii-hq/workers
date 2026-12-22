# ui-runtime

Runs workers' native-UI scripts on the engine, for the iii app.

A worker with a native UI (`<ns>::native-ui`, see [`crates/native-ui`](https://github.com/iii-hq/workers/tree/main/crates/native-ui)) ships a JavaScript bundle that draws its
screens in the iii app. On the Mac and Android the app runs that bundle in its own QuickJS VM. The iPhone and iPad
can't run JavaScript, so there the app asks `ui-runtime` to run it: one VM per open screen, here on the engine, with
the same C (the app's `native/iiiui` and `native/third_party/quickjs`, vendored byte for byte), the same limits and
the same globals. The app sends the VM its input and gets the VM's batches back as events. The device never
downloads the script.

## Install

```bash
iii call compose::add worker=ui-runtime
```

## Quickstart

The iii app does all of this itself when it runs a worker's screen on the engine. By hand, with a worker that has a
native UI (here `kanban`) on the same engine:

```bash
# 1. Watch the VM's events (an observer on ui-runtime::on-vm-event with args {vm_id}), before opening it.
# 2. Open a VM on the worker's bundle; hash is the sha256 its native-ui descriptor names.
iii call ui-runtime::open --json '{"vm_id":"demo-1","ns":"kanban","hash":"<sha256>"}'
# 3. Send it the host's entries: init, then the root page's mount (the app's json-v0 protocol).
iii call ui-runtime::post --json '{"vm_id":"demo-1","seq":0,"entries":[{"text":"[\"init\", …]"}]}'
# 4. Renew it while it is on screen, and close it after.
iii call ui-runtime::renew --json '{"vm_id":"demo-1"}'
iii call ui-runtime::close --json '{"vm_id":"demo-1"}'
```

`examples/smoke.rs` does the whole round with Kanban's UI and prints every event with its time:

```bash
cargo run --example smoke -- --url ws://127.0.0.1:49134 --ns kanban
```

## Configuration

| Flag | Environment | Default |
|---|---|---|
| `--url` | `III_URL` | `ws://127.0.0.1:49134` |
| `--max-vms` | `UI_RUNTIME_MAX_VMS` | 64 (`CAPACITY` past it) |
| `--lease-ms` | `UI_RUNTIME_LEASE_MS` | 20000 |

## Functions

All of them are the app's plumbing; `iii-permissions.yaml` denies them to agents.

| Function | Payload | Answer | Errors |
|---|---|---|---|
| `ui-runtime::open` | `{vm_id, ns, hash, namespace?}` | `{engine, abi, lease_ms}` once the VM's thread is loading the bundle | `INVALID_ARGS`, `VM_EXISTS`, `CAPACITY`, `NO_NATIVE_UI`, `BUNDLE_UNAVAILABLE`, `BUNDLE_TOO_LARGE`, `BUNDLE_CHANGED` |
| `ui-runtime::post` | `{vm_id, seq, entries: [{text, key?, drop?}]}` | `{}` | `INVALID_ARGS`, `UNKNOWN_VM` |
| `ui-runtime::renew` | `{vm_id}` | `{lease_ms}` | `UNKNOWN_VM` |
| `ui-runtime::close` | `{vm_id}` | `{}` (an unknown id too) | |
| `ui-runtime::gc` | `{vm_id}` | `{}` | `UNKNOWN_VM` |

- `vm_id` is the caller's, `^[A-Za-z0-9._:-]{1,128}$`. Observe the VM's events with it **before** `open`, or the
  bundle's `ready` may be gone by the time the observer is on.
- `open` finds `<ns>::native-ui` in `engine::functions::list {include_internal: true}` (in `namespace`, default
  `default`, when several engine namespaces have it), takes `metadata.native_ui.bundle.path` under the descriptor's
  path rule (`[a-z0-9._/-]`, starts with `<ns>/`, ends in `.js`), fetches `<ns>::native-ui {path}` in that
  descriptor's namespace, and checks the sha256 of the content against `hash`. A mismatch is fetched once more, then
  `BUNDLE_CHANGED`; more than 1 MiB is `BUNDLE_TOO_LARGE`. The bytecode is cached in memory by sha256 (64 bundles).
- `post` entries are the app's json-v0 host→VM entries (each a JSON array as text), with the queue's coalesce key and
  droppable flag. `seq` counts the VM's posts from 0: they apply in that order, a duplicate is ignored (applied or
  still held: the first stays), and one ahead waits for the missing ones. The VM fails with `protocol` past 64 posts
  held, or after 5 s without one applying while some wait (each post that applies starts the 5 s again, even with
  later ones still held). So does a VM whose input waiting, the posts held and the entries queued together, passes
  64 MiB (it fell that far behind its input).
- A VM lives 20 s without `renew` or `post` (the lease), then fails with `lease` and closes.
- `close` is silent: no event follows it.

## Event functions

`ui-runtime::on-vm-event` is a private function; observe it with `args: {vm_id}`, delivering the output. Each event
is `{vm_id, seq, kind, …}`, `seq` counting the VM's events from 0. Events may reach an observer out of order: hold
one that comes early until the missing ones arrive. The events the engine hasn't taken yet (a slow link, or while the
worker's connection is down) wait in the worker, 64 MiB at most: past that, a VM with another `batch`, `log` or
`memory` fails (`internal`) instead. `ui-runtime::fence`, private, is how the worker learns what the engine took.

| `kind` | Fields |
|---|---|
| `batch` | `data`: one `__host_send` message, bin-v1, base64 |
| `log` | `level` (0 debug … 3 error), `message` |
| `memory` | `malloc_size`, `memory_used_size`, `object_count` (after the load, then every 2 s) |
| `failure` | `failure` (`exception`, `out_of_memory`, `watchdog`, `bytecode`, `protocol`, `internal`, `lease`), `message`, `details?`; the last event |

## Privacy

What the person types in a worker's screen comes in through `ui-runtime::post`, and what the screen shows goes out
through `ui-runtime::on-vm-event`. iii records every call's input and output in the engine's traces; this worker always
turns that off for its own functions, whatever the environment says. Its spans keep their names, times and errors. An
error about a wrong value says where it is and what was expected there, not the value; one may name an open VM's id or a
worker's namespace. The log says that a script wrote a line or failed, not what it said, whatever `RUST_LOG` asks for.

The screen's own worker still records what its functions receive when the screen calls them: set
`III_DISABLE_TRACE_PAYLOADS=1` on that worker if it matters there. Versions up to 0.1.5 recorded it all here too; what
they stored goes with the traces' retention, 30 days by default.

## The VM

As on the device: a thread of 2 MiB per VM (`iii-vm-<ns>`), the compile in a throwaway VM with eval (here only, within
5,000 ms) and the run in one without, a heap of 64 MiB and a stack of 1 MiB, 2,000 ms for the load and 250 ms for
each step (the watchdog), `ready` (bin-v1 entry 23) during the load, a queue of 2,000 entries with 256 a turn, five
exceptions in 10 s, a memory sample every 2 s (95 % of the heap is fatal) and 8 MiB a message.

The 2,000 entries are not a bound on the queue: past them the oldest droppable entry goes, but an entry that can't be
dropped (a response, a mount) is queued all the same. What bounds a VM's input is the engine's own 64 MiB, the queued
entries and the held posts together.

## The vendored C

`vendor/` is a byte-for-byte copy of the iii app's `native/iiiui`, `native/third_party/quickjs` and `native/windows`;
the app's copy is the canonical one. `vendor/MANIFEST.sha256` names the app's commit and each file's sha256, and
`tests/vendor_manifest.rs` checks them. To update:

```bash
scripts/vendor-iiiui.sh ~/path/to/iii/app
cargo test --test vendor_manifest
```

`build.rs` compiles it with the flags of the app's `native/Package.swift`. On Windows (`*-pc-windows-msvc`, x64 and
arm64) it uses `clang-cl` (on `PATH`, or LLVM's install folder; a `CC_<target>` or `CC` wins), never MSVC's `cl`,
which has none of the GNU extensions QuickJS is written in, with `vendor/windows` for the `pthread.h` and
`sys/time.h` QuickJS takes from a Unix. The app's `native/README.md` has the rest: the watchdog on Windows's own
lock and thread, and the local patch Microsoft's ABI needed. The 128-bit division of QuickJS's BigInt (`__udivti3`)
links against Rust's compiler builtins. CI runs the tests on Windows x64 and builds arm64 (`ci.yml`,
`ui-runtime-windows`). From Linux: `cargo xwin test --target x86_64-pc-windows-msvc` (cargo-xwin, with Wine).

## Development

```bash
cargo test                         # unit tests, the VM on real QuickJS, the runtime's sessions, the manifest
cargo clippy --all-targets -- -D warnings
cargo run --example smoke -- --url ws://127.0.0.1:49500 --ns kanban   # against a running engine with kanban
```
