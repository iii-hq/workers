# Native UI — shipping a worker's app to the iii app

How a worker in this repo ships a native app to the iii mobile and desktop
app: the TSX project, its build, the Rust side that registers and serves the
bundle, hot reload in development, and the tests. A native app is not the
injected console UI ([`injectable-console-ui.md`](injectable-console-ui.md));
a worker may have both.

The worker publishes a JavaScript bundle; the iii app fetches it, checks its
sha256, compiles it and runs it in a QuickJS VM on the device, and draws
what the script describes with its own native components. The script may
only call the worker's own functions (`<ns>::…`) and observe its own
functions (`<ns>::…`).

## What lives elsewhere

| Topic | Read |
|---|---|
| The design: delivery, the VM, the capability object, the protocol, the catalogue, the SDK | `ide/projects/worker-native-ui/design.md` (§2, §4, §5, §6, §10) |
| The platform as the iii app builds it: discovery, the VM and its limits, what the host decides (layout, sheets, menus, the Mac), `RemoteScreen`, trust | `ide/docs/worker-native-ui.md` |
| How a worker app shows up in the iii app (hub, toolbar, install) | `ide/docs/apps.md` (§2.1; the browser's app in §5.8) |
| The SDK: components, lists, the `iii` object, hooks, build, test harness, conformance files | `packages/native-ui/README.md` |
| The canonical schema (types, props, events, enums, codes, limits) | `packages/native-ui/catalog.json` (changes go through the ide copy too) |
| The crate: defaults, overrides, what `register` does | `crates/native-ui/README.md`, `crates/native-ui/src/lib.rs` |
| A small complete app | `packages/native-ui/examples/hello` |
| Catalogue 2 (Markdown, Lanes, drag and drop, `listFill`, hues), one page each | `packages/native-ui/examples/catalog2` |
| Catalogue 5 (time and data: `Countdown`, `Timeline`, `ValueView`, `DataGrid`, …), a page per piece | `packages/native-ui/examples/catalog5`; the rules they share: `catalog.json` › `timeAndData` |
| Catalogue 6 (`Video`, `HtmlView`, pictures by file and region, held buttons, the Chat, the microphone, …), a page per piece, with the functions that serve it | `packages/native-ui/examples/catalog6`; the rules they share: `catalog.json` › `media` |
| Catalogue 7 (`Canvas`, `Compare`, `Blocks`, `Pin`, an `HtmlView` at a width of its own, files to the clipboard and to other apps), a page per piece, with the functions that serve it | `packages/native-ui/examples/catalog7`; the rules they share: `catalog.json` › `surface` |
| Catalogue 8 (`Ring`, `Road`, `Tiles`, `Spine`, a `Timeline` with `spans`, a `Chart` with its way ahead, …), five pages of a kanban, then a page per piece | `packages/native-ui/examples/catalog8`; the rules they share: `catalog.json` › `parts` |
| Catalogue 13 (`MessageField`, and what a conversation around it needs of older pieces), two examples | `packages/native-ui-docs/examples/message-field.tsx` and `message-field-chat.tsx`; the rules of the field: `catalog.json` › `field` |
| Home widgets (catalogue 4): the design, sizes, parameters, the protocol | `tech-specs/2026-11-worker-widgets/README.md`; the SDK in `packages/native-ui/README.md` (Home widgets) |
| Three widgets with every parameter kind | `packages/native-ui/examples/widgets` |

## Reference workers

| Piece | Path |
|---|---|
| The app project (four pages, a `List` with templates, a `ListDetail`, a `RemoteScreen`) | `browser/native-ui/` |
| `build.rs` with both frontends (`ui/` and `native-ui/`) | `browser/build.rs` |
| Registering with the crate, and its three tests | `browser/src/native_ui.rs` |
| The boot line | `browser/src/main.rs` (`browser::native_ui::register(&iii)`, after the console UI) |
| App tests: one build for the suite, a fake worker | `browser/native-ui/test/global-setup.ts`, `browser/native-ui/test/fake.ts` |

## 1. The app project

```
<worker>/native-ui/
  package.json
  tsconfig.json          the app (VM code: no DOM, no Node)
  tsconfig.test.json     the tests (Node)
  vitest.config.mjs
  build.mjs
  src/app.tsx
  test/*.test.ts
```

```json
{
  "name": "@iii-workers/<worker>-native-ui",
  "private": true,
  "type": "module",
  "scripts": {
    "build": "tsc --noEmit && node build.mjs",
    "watch": "node build.mjs --watch",
    "test": "vitest run",
    "typecheck": "tsc --noEmit -p tsconfig.json && tsc --noEmit -p tsconfig.test.json"
  },
  "dependencies": { "@iii-dev/native-ui": "workspace:*" },
  "devDependencies": {
    "@types/node": "^25.8.0",
    "solid-js": "catalog:",
    "typescript": "catalog:",
    "vitest": "catalog:"
  }
}
```

`solid-js` is a dev dependency for the types only: TypeScript resolves the
JSX types (`solid-js/jsx-runtime`) from the app's own directory, and under
pnpm's strict layout an app that does not list it fails with TS2875. The
bundle still holds the SDK's one copy (the same catalog version).

```jsonc
// tsconfig.json: the app, with exactly the VM's globals
{ "extends": "@iii-dev/native-ui/tsconfig.app.json", "include": ["src"] }
```

```jsonc
// tsconfig.test.json: the tests run in Node (ES2023, Node types)
{ "extends": "@iii-dev/native-ui/tsconfig.test.json", "include": ["test", "vitest.config.mjs"] }
```

Keep the two apart: the app's config has no Node types (`process`, `fs`
must not compile in a bundle), and the tests need them. `build` checks the
app; `typecheck` checks both. (The browser's `tsconfig.test.json` extends
`tsconfig.app.json` and repeats the test options inline; extending the SDK's
`tsconfig.test.json`, as above, is the shorter form.)

```js
// build.mjs
import { buildNativeUi } from '@iii-dev/native-ui/build'

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: '<ns>',
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
```

Add `- <worker>/native-ui` to `pnpm-workspace.yaml` and run `pnpm install`
at the repo root (the lockfile is the root one).

`<ns>` is the prefix of the worker's functions (`browser` in
`browser::navigate`); it is the app's identity in the iii app
(`worker:<ns>`) and the only namespace the script may call. The test
harness and the hosts refuse anything else.

Rules the SDK and the app enforce, so they are worth knowing before the
first line:

- `src/app.tsx` calls `defineApp({ pages: { root, … } })` once, at the top
  level. `root` is the page the app opens; the others are pushed with
  `iii.nav.push`.
- An app that uses catalogue 2 (`Markdown`, `Lanes`, `hue`,
  `List.dragGroup`/`onDrop`, `ListDetail.listFill`) declares it:
  `defineApp({ catalog: 2, … })`, and `.catalog(2)` on the crate's builder
  (§4). Both say the same number; the SDK warns when an app uses a newer
  piece than it declared. An app that needs none of it stays on 1 (the
  browser) and keeps running on older iii apps. The later catalogues work
  the same way (the SDK's README, "The catalogue an app needs", lists what
  each one added).
- The script sends moments (epoch ms) and the host writes them, in the
  person's locale and zone. The VM has no time zones: a day's start, the
  next run of a schedule or a schedule in words come from the worker, which
  takes the zone as an argument (`iii.env.timeZone` is the device's).
- The script decides **what** appears; the host decides **how**: no layout
  per device. The only adaptive input is `iii.env.windowClass`
  (`compact`/`wide`), for choices like where a toolbar sits. `Lanes` and
  `ListDetail.listFill` pick columns or pages from the host's own width:
  never from `windowClass`.
- The VM has no DOM, network, `URL`, `TextEncoder`, `Intl` or `eval`.
  Everything outside the tree goes through `iii` (`call`, `on`, `nav`, `ui`,
  `storage`, `clipboard`, `openUrl`, `share`, `saveFile`, `chat`, `mic`,
  `files`).
- Long lists are `List` with `createList` (items on the host, templates
  bound to item fields), never a `For` of a thousand rows.
- Compute the strings a row shows into the item: the host formats nothing.
- JSX is typed for the VM: a component returns `JSX.Element`, a plain
  object is not one, and `<Show when={tab()}>{(t) => …}</Show>` types `t`.
  `Accessor`, `Setter`, `Component`, `ParentProps` and the other Solid types,
  and `createStore` from `solid-js/store`, come from `@iii-dev/native-ui`.
- Stop what costs only while visible when `iii.env.visible` turns false
  (`useObserve` takes `enabled`).
- Frames, pictures, video, sound and anything streaming never go through
  the script: a component (`RemoteScreen`, `Image` with `file`, `Video`,
  `HtmlView`), `iii.mic` or `iii.files` moves them between the app and the
  worker (§8).

### Pitfalls

Each of these has broken an app in review; write the test for it with the
harness:

- **Never run a regex built from user text inside the VM.** Catastrophic
  backtracking passes the 250 ms step deadline and the app stops for good
  (every page shows "stopped responding"). Filter with a substring in the
  script; send a regex only to the worker.
- **Check worker data entry by entry.** Skip a bad entry, don't fail the
  list: one session with a numeric title must not blank the whole tab list.
- **Calls fail and hang.** Always pass `timeoutMs` or rely on the 30 s
  default (the host and the harness both enforce it), and make the UI state
  recover when the call rejects. Test it: a `calls` handler that never
  settles, then `host.tick(30_000)`.
- **Gate what reaches navigation-like calls.** One function decides what
  may be opened, and every path to the worker goes through it: the browser's
  `webUrl` (`browser/native-ui/src/address.ts`) admits only well-formed
  http(s) URLs, from the address bar, Retry and history alike.
- **Unique List keys.** Pass worker data that may repeat a key through
  `lastPerKey(items, key)` before `createList().set`.
- **Markdown never opens a link.** A tap is `onLink(href)` only; the href is
  worker data. Route the app's own links (`kan:KAN-12`) to `iii.nav.push`
  and hand the rest to `iii.openUrl` (http, https and mailto, and it asks).
- **A drop is optimistic; splice in the handler.** The host shows the
  dropped item in its new place only until the next batch that changes
  either List, or 1 s. `onDrop` splices both lists in one `batch`, then
  calls the worker, and puts the item back with a toast if the call fails.
  Test it: `host.drop(target, key, index, source)`, then `host.keys(…)`.

## 2. Build: limits and smoke run

`pnpm --dir <worker>/native-ui build` writes `dist/native.js` (git-ignored):
one minified IIFE bundle. The build fails above 256 KiB, warns above
128 KiB, and runs the bundle in the test harness first (it must send `ready`
with a `root` page and mount `root` without an error); a bundle that fails
is not written. An app that is really bigger passes `buildNativeUi` a
`failBytes` of its own, with a line that says why, once what is there twice
is gone. The app refuses bundles above 1 MiB.

## 3. Keep `native-ui/dist` fresh from `build.rs`

The Rust worker embeds the bundle with `include_str!`, so its `build.rs`
must guarantee `native-ui/dist/native.js` exists and is current, exactly as
it does for `ui/dist`. Copy `browser/build.rs`: next to the console UI call,
one call to the shared helper (`crates/console-ui/src/ui_build.rs`) for the
app:

```rust
ui_build::ensure_built(&ui_build::Frontend {
    dir: "native-ui",
    assets: &["dist/native.js"],
    // The SDK is bundled in, unlike the console UI's import map.
    packages: &["packages/native-ui"],
    // Anything else the app imports from outside its project.
    extra: &["ui/src/lib/address.ts"],
    skip_env: "SKIP_UI_BUILD",
});
```

- inputs are the top-level files of `native-ui/` and its `src/` tree, the
  same for each `packages` entry, the root lockfile and workspace manifest
  and each `extra` path (a directory is walked), each with
  `rerun-if-changed`, as is `dist/native.js`; `node_modules`, `dist` and dot
  directories are never entered;
- return early when the bundle exists and the `native-ui/.ui-build` marker
  of the last successful build lists the current inputs and is newer than
  them (without a marker, when the bundle is newer than every input);
- otherwise mark the build as running, `pnpm install` then `pnpm build`
  inside `native-ui/`, and write the marker; a failed build keeps
  `dist/native.js` with the marker saying "building", so it is rebuilt next
  time, and a missing one after success panics;
- honour `SKIP_UI_BUILD` (any non-empty value: use the last written `dist/`
  as-is, and panic if it is missing) and `PNPM=<path>`, the same switches
  as the console UI.

The CI finds `native-ui/` like `web/` and `ui/`: the `rust` job and the
binary build set up pnpm and Node and pre-build it, also for the projects of
a worker's path dependencies (`.github/workflows/ci.yml`). The app's own
suite runs in the `native-ui` job (§6), and a change to the SDK puts every
worker whose sub-project depends on `@iii-dev/native-ui` in the `rust`
matrix, so its embedded bundle is rebuilt and tested
(`discover_changed_workers.py`, `BUNDLED_PACKAGES`).

## 4. Register with the crate

```toml
# <worker>/Cargo.toml
[dependencies]
iii-native-ui = { path = "../crates/native-ui" }
```

```rust
// <worker>/src/native_ui.rs
use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "<ns>/native.js";

/// Built by `build.rs` (`buildNativeUi` over `native-ui/`).
const BUNDLE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/native-ui/dist/native.js"));

pub fn native_ui() -> NativeUi {
    NativeUi::new("<ns>")
        .app("<Title>", "<lucide-icon>", "<One line for the hub, up to 120 characters.>")
        .bundle(BUNDLE_PATH, BUNDLE)
}

/// Call once, after the worker's own functions are registered.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}
```

- `register` registers `<ns>::native-ui`, internal, with the descriptor in
  its metadata (`native_ui: {v, app, bundle: {path, hash, size}, catalog,
  dev}`); its handler serves `{path}` → `{content, hash, size}` and answers
  any other path with `UNKNOWN_NATIVE_UI_ASSET`. Keep the returned handle
  (dropping it does not unregister; `handle.unregister()` does).
- The builder panics on what the app would refuse: the namespace pattern
  `^[a-z0-9][a-z0-9_-]{0,63}$`; a title of 1–40 characters and a blurb of
  1–120, not only whitespace; a kebab-case Lucide icon of at most 64 bytes
  (outside the app's subset it draws a neutral icon); a path of 1–512 bytes
  in `[a-z0-9._/-]`, under `<ns>/`, ending in `.js`, without a leading `/`
  or an empty, `.` or `..` segment; a bundle that is not empty and at most
  1 MiB; `catalog(0)`; `metadata()` or `register` without `.app` and
  `.bundle`.
- `register` needs a tokio runtime when the watcher is on (it spawns the
  poller). The handle also gives `function_id()` and `hash()` (the served
  bundle's, which the watcher changes).
- `.catalog(n)` is the lowest catalogue the bundle needs (default 1), the
  same number as the app's `defineApp({ catalog })`, which goes in its
  `ready`. Raise both only when the bundle uses what that version added
  (catalogue 2: `Markdown`, `Lanes`, `hue`, `dragGroup`, `listFill`;
  catalogue 5: the time and data pieces; catalogue 6: media, held buttons,
  marked rows, `iii.chat`, `iii.mic`; catalogue 7: `Canvas`, `Compare`,
  `Blocks`, `Pin`, `HtmlView.page`, a file to the clipboard; catalogue 8:
  `Ring`, `Road`, `Tiles`, `Spine`, `Timeline` spans, `Chart` cone and marks,
  a `Sentence` that counts; catalogue 9: a `RemoteScreen` with `foot`, `mark`
  and `onDrag`, `Image.mark`; catalogue 10: `Band`; catalogue 11:
  `iii.files`; catalogue 12: `FileFace`, `FileView`, `Mosaic`, `Band.ground`,
  `Page.titleEnd`; catalogue 13: `MessageField`, `Card.kind`, `Box.above`,
  `Band.fill`); an iii app with an older catalogue then shows
  "Needs a newer iii app" in the hub (from the descriptor) and on opening
  (from `ready`). An app that asks `drawsCatalog(n)` and has another way where
  a piece is missing keeps the lower number (the SDK's README, "The catalogue
  an app needs").

### Workers in TypeScript or Python

No helper: it is one function (design §2.6). Hash the UTF-8 bytes of the
bundle with sha256 (lower-case hex), register `<ns>::native-ui` with
`metadata: { internal: true, native_ui: { v: 1, app: { title, icon, blurb },
bundle: { path, hash, size }, catalog, dev: false } }` (`catalog` as the
app's `defineApp` declares it, 1 by default), answer
`{ path }` with `{ content, hash, size }` and throw
`UNKNOWN_NATIVE_UI_ASSET: <path>` for any other path. Build the bundle with
the same `@iii-dev/native-ui/build`.

### Depend on `ui-runtime`

An iPhone or iPad runs no worker script itself: the iii app runs the app's
bundle there through the engine's `ui-runtime` worker, one VM per open
screen (iii-hq/app `projects/worker-ui-on-engine`). The Mac and Android run
it on the device. So a worker with a native app lists `ui-runtime` in its
`iii.worker.yaml`, and `compose::add` brings it along:

```yaml
dependencies:
  ui-runtime: "latest"
```

Without it, on an engine that doesn't run `ui-runtime`, an iPhone or iPad
can't open the app.

## 5. Hot reload in development

```bash
pnpm --dir <worker>/native-ui watch                     # rebuild dist/native.js on every change
cd <worker> && III_<NS>_NATIVE_UI_WATCH=1 cargo run     # serve each new bundle
```

With the env var set, the worker checks the bundle every 250 ms (a `stat`;
it reads and hashes the file only when its size or mtime changed, so an
idle loop costs nothing): `1` or
`true` watch `native-ui/dist`; a path ending in `.js` watches its directory;
any other value is a directory, relative to the worker's working directory;
unset, empty, `0` or `false` turn it off. With the watch on, the first registration
is already `dev: true` (so the app polls before the first rebuild too); without it, `dev: false`. It skips a missing, empty, unchanged or over-1-MiB file. On a new bundle it swaps the served
bytes and registers the function again with `dev: true` and the new hash;
while one of the app's pages is visible, the iii app asks for the
descriptor every 1.5 s and reloads the app when the hash changes (the
pages' state starts over, the deck stays). The build writes the bundle
atomically and only after its smoke run, so the poller never serves a
broken file (`pnpm watch` skips the `tsc` of `pnpm build`: run the
typecheck before you commit). `<NS>` is the namespace upper-cased, every
character outside `[A-Z0-9]` as `_` (`III_IOS_SIMULATOR_NATIVE_UI_WATCH`).
`workers-dev` has no switch for it yet (unlike the console UI's
`--ui-watch`): set the variable yourself.

## 6. Tests

- **The app**, with the harness (`@iii-dev/native-ui/testing`): build the
  bundle once for the whole suite (the browser does it in a vitest
  `globalSetup`, `test/global-setup.ts`, and hands it to the tests with
  `provide`/`inject`; a `beforeAll` per file works for a small app), then
  `createTestHost` with `calls` answering the worker functions the app uses
  (the browser keeps them in a fake worker, `test/fake.ts`), and drive it
  like a person (`press`, `type`, `itemPress`, `emitObserved`, `tick`,
  `env`). Assert on `tree()`, `requests`, `toasts`, `menus`. The harness
  fails the test on any protocol violation, so a passing test also means
  the host will accept the ops. See `packages/native-ui/test/*.test.ts`,
  `examples/hello` and `browser/native-ui/test/`.
- **The worker**, in `src/native_ui.rs`: what only it knows, as the
  browser's three tests do. `builder_accepts_the_app`: constructing
  `native_ui()` runs the builder's validation.
  `embedded_bundle_is_a_native_ui_app`: the embedded bundle is not empty,
  under 1 MiB, and defines `__vm_receive`.
  `descriptor_carries_the_app_and_the_bundle_hash`:
  `native_ui().metadata()["native_ui"]["bundle"]["hash"]` equals
  `iii_native_ui::sha256_hex(BUNDLE)`. The registration machinery itself is
  tested once, in the crate.
- **In CI**, the `native-ui` job runs when `packages/native-ui/`, any
  `<worker>/native-ui/`, `crates/native-ui/`, the root `pnpm-lock.yaml` or
  `pnpm-workspace.yaml` (or the CI itself) changes. It installs only the SDK
  and the native apps, then runs biome over them, the SDK's typecheck and
  tests, the freshness of its generated catalogue and conformance files, and
  every app's `typecheck` and `test` scripts (so a new app needs both, and
  nothing in the workflow). It selects the apps by name
  (`@iii-workers/*-native-ui`), so keep that name; an app that imports source
  from its worker's console UI (the browser's address helpers) lists that UI
  as a `workspace:*` devDependency, or the job doesn't install it. Locally, the same:
  `pnpm --filter '@iii-dev/native-ui' test`, `… typecheck`, and
  `pnpm --filter './<worker>/native-ui' test` / `typecheck`.
- **On a device**: the iii app lists the worker's app in the environment's
  hub once the worker runs; a bundle with a fatal error shows the app's
  failure screen with Restart and the message in "Copy details".

## 7. Home widgets

An app can also put widgets on the iii app's Home (catalogue 4,
`defineApp({ widgets })`; the SDK's README says how to write them). Three
things change for the worker:

- **`build.rs`** lists the declarations file as an asset, so a missing one
  rebuilds: `assets: &["dist/native.js", "dist/native.widgets.json"]`.
- **The descriptor** carries them:
  ```rust
  const WIDGETS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/native-ui/dist/native.widgets.json"));

  NativeUi::new("<ns>")
      .app(…)
      .bundle(BUNDLE_PATH, BUNDLE)
      .widgets(WIDGETS)
  ```
  The builder panics on a list that is not widget declarations, so the
  worker's `builder_accepts_the_app` test covers it. `.catalog(n)` stays
  the pages' catalogue: each widget carries its own.
- **`param.from` functions** (the options of a parameter the worker knows:
  its hosts, its projects) are plain functions of the worker's namespace
  answering `{ options: [{ value, label, detail? }] }`. The app calls them
  when the person opens the widget's form, not the VM.
- **A parameter's `sizes`** (`sizes: ['L', 'XL']`) shows it in the form
  only at those of the widget's sizes, and `when: { key: value }` only
  while that other parameter is shown and has that value. A hidden
  parameter keeps its value, so the view decides what it means at each
  size. The build refuses sizes the widget lacks, an empty list, a wrong
  order or a repeat, and a `when` that loops (`.widgets(…)` checks the
  sizes again); the harness's `h.widgetForm(id, size, params)` lists what
  the form shows.
- **Charts in a cell**: a Stat with `chart="backdrop"` draws its series
  behind the text, filling the height its Row gives it (a `weight`, with
  `align="stretch"` on the Row), so a widget's Stats use the whole cell
  instead of a sparkline under each value. Widgets need nothing more for
  it: their views run at catalogue 4. On a page, `Stat.chart` and
  `Chart.curve` need `catalog: 4`.

Keep a widget cheap: it is mounted whenever its cell is on screen, and
several can be on Home at once. Observe what it shows rather than polling,
and send at most one update a second.

A worker can also draw what the Chat shows where one of its functions ran
(catalogue 10, `defineApp({ messages })`; the SDK's README, "Messages of the
Chat"). It is the same three steps: `dist/native.messages.json` in the
`assets` of `build.rs`, `.messages(MESSAGES)` on the builder, and a test that
mounts each message with real inputs and answers of the function
(`host.mountMessage`). A worker that has messages and no page of its own
leaves `.app(…)` out. The functions a message reads its pictures from (section
8) are as any other's, and are named in the message's `reads` with the ones it
calls by itself: the app asks for no other before somebody touches it.

A widget can stand in the Context too, the pane beside a conversation
(catalogue 10, `places: ['context']`; the SDK's README, "Widgets of the
Context"). It is in the same `native.widgets.json`, and the worker adds the two
functions its `context` names:

- **`of`**, `{ session_id }` → `null` or `{ params, line, quiet?, pip? }`: what
  the worker knows about that conversation. Answer `null` for a conversation it
  knows nothing of; that is most of them. It is asked with 2 s to answer, so
  read what is kept, and call nobody.
- **`on`**, a private function that others observe (as `<ns>::on-…` elsewhere),
  whose event is `{ session_id }`. Work out who is touched only while it is
  observed (`is_observed`).

The worker knows whose conversation a call comes from by the harness's mark in
the call's baggage (`iii.session.id`), or by a `session_id` that the caller
gives. Declare that field for agents that call from a shell, as `metadata` says
in `crates/caller-session`.

## 8. Files and sound

From catalogue 6 on the iii app itself calls two kinds of functions of the
worker, that the script only names, and from catalogue 11 a third, which takes
the person's own files. All are plain functions of its namespace; register them
`internal`, as nobody else should be offered them.

- **A file** (`Image`, `Video`, `HtmlView`, a `Markdown`'s pictures; from
  catalogue 7 a `Canvas`'s boards and the page that plays, a `Compare`,
  `iii.clipboard.writeFile`, `iii.share` and `iii.saveFile`:
  `{ fn, payload?, key? }`) is asked for in parts: `payload`'s fields plus
  `offset` and `length` (at most 768 KiB), answered with
  `{ data, size, mime }`: `data` the base64 of at most `length` bytes from
  `offset`, `size` the whole file's, `mime` its type.
  - Parts come in any order, two at a time for a file and four for the whole
    worker, and one that failed again: keep nothing between calls. Seek and
    read the part; don't load a recording of 80 MB for each.
  - `size` is the same in every answer. A file that may change is named by
    its version in `payload` (a commit, an artifact's id).
  - `payload` comes from a device: look the file up by an id the worker
    gave, or resolve the path and check that it is still inside its folder.
  - `key` (a hash, a commit) promises that the same `fn`, `payload` and `key`
    are the same bytes for ever: the app keeps them on the device for up to
    7 days and doesn't ask again. Leave it out for a picture that shows
    private things: then nothing is kept.
  - The limits are the app's: 8 MiB for a picture, 100 MiB for a file,
    2,000,000 characters for a page.
  - A board of a `Canvas` names one picture at several widths, and the app
    asks for the one it needs, dozens in a row when a surface opens: have
    them made beforehand, small (WebP), each with its `key`. A surface of
    large pictures without a `key` is slow every time it is opened.
- **A page** (`HtmlView`, by `src` or `html`) is somebody else's script, so
  the app shows it in a sealed box: it opens no connection, keeps nothing and
  sees neither the app nor the engine. What it needs has to be in it.
  - Sealed is the app's work (`media.sealed` in `catalog.json`), and not only
    a Content-Security-Policy, which stops no bare connection. A worker adds
    nothing to it, and serves the page as it is.
  - It isn't the same everywhere. On Android a page can still have a name
    looked up, and with it say that it was opened, what was tapped or what it
    already held; so there it takes no text from the person.
  - Never ask for typing in it, on any device. Buttons, sliders and filters
    by taps work; a field goes in the worker's own page, a `TextField`.
  - Don't put in it what whoever wrote the page shouldn't have.
  - Out of sight it is silent, and what sounded goes on when it is back. No
    page has `speechSynthesis`, and on an iPhone or an iPad a frame inside it
    has no Web Audio.
  - A report with tabs may use its own history (`pushState`, back). On an
    iPhone or an iPad `location` stays `about:blank`: it reads where it is
    from `history.state`.
- **Sound** (`iii.mic`) arrives at the function in `to`, with `args` filled
  in: 16-bit little endian mono PCM at 16,000 samples a second, in base64.
  - One call at a time, in order, `$seq` from 0 numbering the calls; what
    waited while the network was slow comes joined in one, up to 2 s. A call
    that failed is sent once more: drop a `$seq` already taken.
  - `$last` is true in the last one, which may be empty. When a device goes
    away it never comes: drop a session that has been quiet for a while.
  - Answer when the chunk is stored or queued, not when it is transcribed.
- **The person's files** (`iii.files`, catalogue 11, and what is pasted into a
  `MessageField` or dropped on it, catalogue 13) arrive at the function in
  `to`, a piece of at most 768 KiB in each call, in order and one at a time for
  a file, with `args` filled in: `$data` its base64, `$offset` where it begins,
  `$more` whether others follow, `$name`, `$mime` and `$size` the file's.
  - **A piece may come twice, and so may those before it**, when the connection
    went as one was on its way: write it at its `$offset`, or pass over one
    that ends within what you have, and answer the same to both. Never only add
    it to the end.
  - An empty file is one call, with empty `$data`. The answer to the last piece
    is what the script gets from `sendTo`: put the file's id or its path there.
  - Two files go at once: tell them apart by an id that the script puts in
    `args`, never by `$name`.
  - `$name` and `$mime` are a stranger's text. The app takes off folders and
    control characters, and an engine can be called by others too: give the file
    a name of your own on the disk, look at its first bytes before you trust its
    type, and hold it to a size of your own.
  - Whoever sends may go away and never come back: drop what is half there once
    it has been quiet for a while.
  - Answer within 60 s, once the piece is stored.

Test the first with the harness's `host.readFile(target)`, which asks as the
app does and throws at an answer it could not use, the second with
`host.speak(ms)` and `host.recordings`, and the third with
`host.files.next([…])`, which says what the person chooses, and
`host.files.fail('connection_lost', { arrives: true })`, after which a piece
comes twice. `packages/native-ui/examples/catalog6/fixtures.mjs`
has both sides of the first two without an engine.

The functions of a `RemoteScreen`'s `input` (in any catalogue, from the iii app
that draws catalogue 6 on) get what the person did in the order it was done,
and the app waits for their answers: keys and text for the answer of
everything before them, a press or a scroll for that of the keys and text
before it.

- Answer as soon as the act is done, not when the page it opened has loaded:
  until then what is typed after a press stays on the device.
- Answer with an error only when the act didn't happen (the press was
  refused, the tab is gone), never for what came of it: an error throws away
  everything that already waits behind it, or what was typed after a press on
  a field would land in another one.
- The same goes for an act that never left: nothing is sent more than 15 s
  after the person did it. The app says so once, and what the person does
  from then on comes as ever.
- An error is one that the function itself answers, its own `timeout` too. A
  call that got no answer in 15 s, lost its connection once it had left or was
  ended by the engine may have happened: the app says that once, and it counts
  as answered and drops nothing. What had already left on a connection that
  died may still come later.

## Checklist

- `<worker>/native-ui/` builds clean (`pnpm build`: types, size, smoke run),
  `pnpm typecheck` passes for the app and the tests, and it is listed in
  `pnpm-workspace.yaml`.
- The app's tests run in the harness with `calls` for every function it uses.
- `defineApp({ catalog })` and the builder's `.catalog(n)` say the same
  version: the lowest that has every piece the app uses (1 when it uses
  nothing a later one added).
- `Cargo.toml` links `iii-native-ui` by path; `build.rs` builds
  `native-ui/` with `ui_build::ensure_built`, `packages/native-ui` among
  its packages.
- `src/native_ui.rs` embeds `native-ui/dist/native.js`; boot calls
  `native_ui::register` after the functions; its tests pass.
- `iii.worker.yaml` lists `ui-runtime` among its `dependencies`.
- With `III_<NS>_NATIVE_UI_WATCH=1`, a rebuild reaches an open page of the
  app within a few seconds.
- With widgets: `build.rs` lists `dist/native.widgets.json`, the builder
  calls `.widgets(…)`, and each `param.from` function answers `{ options }`.
- With files (§8): the function answers any part alone, and refuses a
  `payload` that leaves its folder.
- With the person's files (§8): a piece that comes twice leaves the file as it
  should be, and a test says so.
