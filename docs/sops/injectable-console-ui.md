# Injectable console UI — the Rust worker side

How a Rust worker in this repo embeds its built console UI assets, registers
them through the `iii-console-ui` crate, keeps them fresh from `build.rs`,
hot-reloads them in development, and tests the embedding. Nothing here is
about what the UI contains.

## What lives elsewhere

Everything an author reads before touching `ui/` is a console skill. This SOP
does not restate any of it.

| Topic | Read |
|---|---|
| How injection works, the `ui/` project layout, `setup(host)` and every slot, the wire contract, the shared build driver and its lint, scoped CSS, hooks/format/icons, debugging, the testing layers, the definition of done | `ade/skills/injectable-ui.md` (`ade/injectable-ui`) |
| Responsive UX, archetypes, configuration and provider forms, the validation matrix | `ade/skills/design-console-ui.md` (`ade/design-console-ui`) |
| Tokens, typography, shared components, every number | `ade/skills/design-system.md` (`ade/design-system`) |
| The ADE worker: functions, the observable functions it hosts (`ade::ui::asset`, `ade::ui::on-assets-changed`), `ade::ui-manifest` | `ade/skills/SKILL.md` |
| Observer-activity renderer authoring and its test matrix | `ade/web/docs/custom-observer-components.md` |
| Per-worker conformance inventory and the deliberate local exceptions | `docs/sops/console-ui-conformance.md` |
| The crate: defaults, overrides, what `register` does | `crates/console-ui/README.md`, `crates/console-ui/src/lib.rs` |
| Node workers | No helper exists; implement the wire contract directly (`ade/injectable-ui` › Registration). `pi`, `vscode`, `onboarding` and `claude-code` are the examples. |

## Reference workers

| Piece | Path |
|---|---|
| Two assets, the template to copy | `state/Cargo.toml`, `state/build.rs`, `state/src/ui.rs`, `state/src/boot.rs` |
| More than one script asset | `ade/src/ui.rs`, `ade/build.rs` |
| A lazy `module` asset (xterm, loaded when a terminal opens) | `ide/src/ui.rs`, `ide/build.rs`, `ide/ui/build.mjs` |
| A page whose body loads when it opens | `database/src/ui.rs`, `database/build.rs`, `database/ui/build.mjs`, `database/ui/page.tsx` |
| Custom content function id | `code-runner/src/ui.rs` |
| A worker that hosts an event source | `cron/src/ui.rs` |

## 1. Link the crate

```toml
# <worker>/Cargo.toml
[dependencies]
iii-console-ui = { path = "../crates/console-ui" }
```

Linked by path, never published: it versions with the ADE worker in this
repo, not with the SDK.

## 2. Keep `ui/dist` fresh from `build.rs`

`src/ui.rs` embeds `ui/dist/page.js` and `ui/dist/styles.css` with
`include_str!`, so the build script must guarantee they exist and are current
before rustc runs. Copy `state/build.rs`: it forwards `TARGET` as
`env!("TARGET")` for the manifest and makes one call to the shared helper,
which it compiles straight from source (std only, no build-dependency):

```rust
#[path = "../crates/console-ui/src/ui_build.rs"]
mod ui_build;

fn main() {
    // ...the TARGET line...
    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);
}
```

`ensure_console_ui` (`crates/console-ui/src/ui_build.rs`):

- watches every input with `rerun-if-changed`: the top-level files of `ui/`
  and its `src/` tree, the same for `packages/console-ui` (its `/format`,
  `/hooks` and `/ui-classes` subpaths are bundled into `page.js`), and the
  root `pnpm-lock.yaml` and `pnpm-workspace.yaml`. It never enters
  `node_modules`, `dist` or dot directories, so the build does not loop on
  its own output. It also watches each asset, so deleting one rebuilds it;
- returns early when every asset exists and `ui/.ui-build`, the marker a
  successful build writes, lists the current inputs and is newer than all
  of them (an added or deleted input, or an unreadable directory, is
  stale). Without a marker, as after a plain `pnpm build` (CI pre-builds
  that way), the assets must be newer than every input instead;
- otherwise marks the build as running and runs `pnpm install` then
  `pnpm build` inside `ui/`, then writes the marker dated to the start of
  the build, so an input saved meanwhile rebuilds next time. A failed or
  interrupted build leaves the assets in place and the marker saying
  "building", so the next build runs pnpm again (the shared builder checks
  its output after esbuild wrote it), and an asset still missing after a
  successful build panics. Builds of one checkout from several cargo
  processes (another target dir, rust-analyzer) take turns on the
  gitignored `.ui-build.lock` at the repo root;
- honours `SKIP_UI_BUILD=1` (use whatever `dist/` was last written, even by
  a build whose checks failed, as release jobs restore it; panic if an
  asset is missing) and `PNPM=<path>` when pnpm is not on `PATH`.

List every embedded asset (`ade/build.rs` lists four). A project in
another directory, another bundled package or an input outside the project
uses `ui_build::ensure_built(&Frontend { .. })` (`ade/build.rs` for `web/`,
`browser/build.rs` for `native-ui/`).

## 3. Embed and register in `src/ui.rs`

```rust
use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

pub const PAGE_PATH: &str = "mywork/page.js";
pub const STYLES_PATH: &str = "mywork/styles.css";

/// Built by `build.rs` (esbuild over `ui/`).
const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("mywork")
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
}

/// Call once, after the worker's regular functions are registered.
pub fn register(iii: &Arc<IIIClient>) {
    console_ui().register(iii);
}
```

- `pub mod ui;` in `lib.rs`; `crate::ui::register(&iii)` in the boot path
  right after the functions are registered (`state/src/boot.rs`). Each asset
  is an observer of `ade::ui::asset` with args `{ kind, path }` and the
  content function as its target, so the content function must exist before
  the observers name it. The ADE worker may come up later: each observer stays
  `pending` until the ADE worker registers `ade::ui::asset`.
- The name passed to `ConsoleUi::new` is the worker's registry name. Every
  asset path starts with it: the first segment becomes the `data-iii-ui`
  style scope and the only attribution, and the builder warns when it does
  not match.
- One more `script` asset (a vendor bundle, a second page) is one more
  `.script(path, include_str!(…))` here, one more dist asset in `build.rs`,
  and one more `entryPoints` entry in `ui/build.mjs`.
- Code only one view needs (the ide's xterm terminal) ships as a
  `module` asset instead: `.module(path, include_str!(…))` here, the dist
  asset in `build.rs`, and an `entryPoints` entry that emits a fixed-name
  `dist/<name>.js`. The console serves it but never imports it at mount; the
  page calls `host.importModule<typeof import('./<name>')>(path)` and imports
  the library itself only as types (`ade/injectable-ui` › Lazy modules).
- A page whose body is most of `page.js` ships that body as a `module` asset
  too, so that no tab downloads it before somebody opens the page:
  `.module("mywork/page-body.js", include_str!(…))` here, `dist/page-body.js`
  in `build.rs`, and `pageModules: { 'page-body.tsx': [] }` instead of an
  `entryPoints` entry in `ui/build.mjs`. The registrations stay in `page.js`,
  with `pageFromModule` as the page's `render` (`ade/injectable-ui` › Pages
  that load when opened).
- Modules come first, in every SDK. The console commits assets in the order
  their observers reach it, and every SDK sends a worker's observers to the
  engine in the order the worker created them, on the first connection and
  on every reconnect. `register` observes modules and styles at once, and
  each script once every module observer is active or has failed, so the
  console serves the modules a script imports before the script reaches a
  tab. A Node or Go worker that observes `ade::ui::asset` itself
  observes its module assets before its scripts.
- The builder panics on a path the ADE worker would reject: empty, over 512
  characters, a leading `/`, an empty, `.` or `..` segment, characters outside
  `[a-z0-9._-]`, an extension that does not match the asset kind, or a
  duplicate. An asset observer the console rejects at runtime is warn-logged,
  not fatal.
- Defaults derive from the worker name (`<worker>::ui-content`,
  `III_<WORKER>_UI_WATCH`, `ui/dist`) and each has a builder override
  (`.content_function_id`, `.watch_env`, `.watch_default_dir`). Only
  `code-runner` overrides one today.

## 4. Hot reload in development

With the watch env var set, the crate polls the build output once a second.
`1` or `true` means the default directory; any other value names a directory
(a `.js` file path means its parent). On change it swaps the served bytes,
observes `ade::ui::asset` for the same path afresh, then disposes the
previous observer, so open tabs never see a window without the asset and the
SDK replays one observer per path across reconnects.

```bash
pnpm --dir mywork/ui watch                    # esbuild --watch → ui/dist
cd mywork && III_MYWORK_UI_WATCH=1 cargo run  # poll ui/dist, re-observe on change
```

`workers-dev` does both for a container whose `ui/` declares a `watch`
script: `w` on the container, or `--ui-watch` for every one
(`workers-dev/README.md`). A release binary embeds the bytes, so without the
watcher a UI change needs a `cargo build`, which `build.rs` turns into a
`pnpm build`.

## 5. Tests

The registration machinery is tested once, in the crate: path validation,
dispatch, content types, byte swapping, watch-target parsing. A worker asserts
only what it alone knows, as `state/src/ui.rs` does:

- `ui_builder_accepts_the_assets` — constructing the builder runs the path
  validation;
- `embedded_page_is_nonempty_esm` — the built script contains `export`;
- `embedded_styles_are_scoped` — the built sheet contains
  `[data-iii-ui="mywork"]` or the unquoted `[data-iii-ui=mywork]` esbuild
  prints.

Everything past the embedding — the manifest, the served bytes, the hash
moving on hot reload, rendering — is the ladder in `ade/injectable-ui` ›
Testing.

## Checklist

- `ui/` exists per `ade/injectable-ui` › Project layout and builds clean.
- `Cargo.toml` links the crate by path.
- `build.rs` calls `ui_build::ensure_console_ui` with every embedded asset.
- `src/ui.rs` embeds every asset, `lib.rs` exports the module, boot calls
  `ui::register` after the functions.
- `cargo test` runs the three UI tests.
- `ade::ui-manifest` lists the paths with an empty `warnings` array.
