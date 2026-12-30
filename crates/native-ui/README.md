# iii-native-ui

The worker-side half of a native app in the iii app, as a crate: one
builder that registers `<ns>::native-ui` (internal, with the `native_ui`
descriptor in its metadata), serves the bundle by path with its sha256, and
hot-reloads it in development. The authoring SOP:
`workers/docs/sops/native-ui.md`; the design:
`ide/projects/worker-native-ui/design.md` §2.

**Linked by path, never published**, and separate from `iii-console-ui` on
purpose: the descriptor needs `sha2`, which only workers with a native app
should take into their `Cargo.lock`.

```toml
# <worker>/Cargo.toml
[dependencies]
iii-native-ui = { path = "../crates/native-ui" }
```

The worker also lists `ui-runtime` among the `dependencies` of its
`iii.worker.yaml`: an iPhone or iPad runs the app's bundle through it (the
SOP's "Depend on `ui-runtime`").

## Usage

```rust
use iii_native_ui::NativeUi;

pub const BUNDLE_PATH: &str = "browser/native.js";
const BUNDLE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/native-ui/dist/native.js"));

pub fn native_ui() -> NativeUi {
    NativeUi::new("browser")
        .app("Browser", "globe", "The engine's browser: tabs, a live view of each page, its console and network.")
        .bundle(BUNDLE_PATH, BUNDLE)
}

/// After the worker's own functions are registered.
pub fn register(iii: &Arc<IIIClient>) -> iii_native_ui::NativeUiHandle {
    native_ui().register(iii)
}
```

| Default | Value | Override |
|---|---|---|
| Function | `<ns>::native-ui` | (fixed: the app reads the app's identity from it) |
| Hot-reload env var | `III_<NS>_NATIVE_UI_WATCH` | `.watch_env(…)` |
| Watch dir when the env var is `1`/`true` | `native-ui/dist` | `.watch_default_dir(…)` |
| Lowest catalogue version the bundle needs | 1 | `.catalog(n)` |
| Home widgets (catalogue 4) | none | `.widgets(include_str!(…"/native-ui/dist/native.widgets.json"))` |
| Messages of the Chat (catalogue 10) | none | `.messages(include_str!(…"/native-ui/dist/native.messages.json"))` |

What `register` does:

- computes the sha256 and size of the bundle and registers the function
  with `metadata = { internal: true, native_ui: { v: 1, app: {title, icon,
  blurb}, bundle: {path, hash, size}, catalog, widgets?, messages?, dev: false } }`;
  `widgets` is the list `buildNativeUi` wrote next to the bundle, present
  only when the app declares any, so the app lists them before it runs
  the bundle (`.widgets(json)` panics on a list that is not widget
  declarations, a `from` parameter outside `<ns>::`, or a parameter whose
  `sizes` are not some of the widget's sizes, in S M L XL order);
  `messages` is that of `native.messages.json`, in the same way (it panics on
  a function outside `<ns>::`, in `of` or `reads`, or one that two messages
  name). A worker with
  messages and no page anybody opens leaves `.app(…)` out: the descriptor then
  has no `app`, and no iii app lists it;
- the handler answers `{path}` with `{content, hash, size}` (it ignores the
  engine's `_caller_worker_id`) and any other path with the error code
  `UNKNOWN_NATIVE_UI_ASSET`;
- with the watch env var set, registers it with `dev: true` from the start, and checks `<dir>/<file of the bundle path>` every
  250 ms: a `stat` each time, and a read and a hash only when the size or
  mtime changed (or the mtime is under 2 s old, which a coarse filesystem
  clock cannot tell apart); on a new non-empty bundle under 1 MiB whose hash
  differs it swaps the served bytes,
  unregisters the function and registers it again with `dev: true` and the
  new hash (the SDK refuses a second registration of a live id, so the old
  one goes first). The app's dev poll (`engine::functions::info` every
  1.5 s) reloads on the new hash. The watcher also reads
  `native.widgets.json` and `native.messages.json` next to the bundle, so a
  changed declaration goes out with the new bundle.

The builder panics on what the app would refuse: a namespace outside
`^[a-z0-9][a-z0-9_-]{0,63}$`, a title outside 1–40 characters or a blurb
outside 1–120 (or only whitespace), an icon that is not a kebab-case Lucide
name of at most 64 bytes, a bundle path outside `[a-z0-9._/-]`, over 512
bytes, with a leading `/`, without `.js`, with empty, `.` or `..` segments
or not under `<ns>/`, an empty bundle or one above 1 MiB, catalog 0, and
`metadata()` or `register` before `.app` and `.bundle`.
`NativeUi::metadata()` gives the descriptor for a worker's own tests.

- The watch env var: unset, empty, `0` or `false` (any case) is off; `1` or
  `true` is the default dir; a path ending in `.js` is its directory; any
  other value is a directory, relative to the working directory. The first
  registration is always `dev: false`.
- The watcher is a `tokio::spawn`ed task: `register` needs a tokio runtime
  when the env var is set.
- `NativeUiHandle`: `function_id()`, `hash()` (async: the served bundle's,
  which the watcher changes), `unregister()` (the watcher stops at the next
  change it finds). Dropping the handle does not unregister.
- Also public: `DESCRIPTOR_VERSION` (1), `UNKNOWN_ASSET`,
  `MAX_BUNDLE_BYTES` (1 MiB), `sha256_hex(&str)`, and the handler's
  `NativeUiInput {path}` and `NativeUiContent {content, hash, size}`.

## Whose conversation

A widget beside a conversation needs to know what that conversation did, and a
function learns which one calls it in one of two ways.

- **iii's own agent.** The harness marks each call it runs with the
  conversation of the turn, in the call's baggage (`iii.session.id`). There is
  nothing to declare.
- **An agent with a shell of its own** (Claude Code, Codex) calls with
  `iii call`, and nothing of its turn comes with it. The function takes the
  conversation in a field of its payload, and says which in its metadata:

  ```rust
  RegisterFunction::new_async(move_ticket)
      .description("Move a ticket. …")
      .metadata(json!({ "title": "Move a ticket", "caller_session_field": "session_id" }))
  ```

  When such an agent starts, the worker that runs it (`provider-claude-code`,
  `acp-client`) puts in its environment, in `III_CALL_DEFAULTS`, that field
  with the conversation's id for every function that declares it, and `iii
  call` (iii 0.27 or later) sends it. The agent does nothing for it. What the
  call says itself wins, and so do defaults the person set.

`caller_session_field` means "the caller's own conversation goes here", for
anybody's worker. Declare it only where that is what the field is: not where it
names whichever conversation the function should act on. `harness::…`,
`session::…` and `engine::…` never get it, whatever they declare.

- **It is no proof.** The agent could always write the field itself, and can
  still write another conversation's: trust it as much as anything else in the
  payload. When a call has the harness's mark, take that one.
- **A conversation that already runs doesn't get it.** The functions are read
  when its agent starts, so a worker added afterwards is covered from the next
  start on. Until then, and when the engine doesn't answer that list within a
  second, the agent says the field itself or the call has no conversation:
  the function has to work without it.
