# Worker widgets

Status: proposed 2026-11-29; decisions W1–W8 accepted the same day on the
canvas review, W9–W16 added from the code survey below, W17–W19 answered
on 2026-11-29, W20–W21 from the chart-style review the same day. Design canvas (row
"Home com widgets de worker"):
<https://claude.ai/artifact/DmrW3p6QvnQmQUHj1JUbcx> — artboards
`Home-Widgets-iPhone`, `Home-Widgets-Mac`, `Widgets-Quatro` and
`Widgets-Arquitetura`.

Base: workers `main` at `fbd5fa21c` (native-ui catalogue 3, #1952; the web
host and the docs site, #1956); app
(`iii-hq/app`) `main` at `cde2ef26` (catalogue 3 hosts, #49). The machine
worker has its own page: [system-worker.md](system-worker.md). The app side
of the work is tracked in the app repository at `projects/worker-widgets/`.

## Why

The app's Home already has a widget grid: S, M and L cells, an edit mode, a
gallery and a long-press sheet (app `projects/home-widgets`). Every widget
on it is built into the app (Chat, tmux, Agents, Recent folders, Engine,
Quick actions…). A worker cannot put anything there:
`docs/apps.md:117` in the app says "A worker app has no widget on Home",
and `projects/home-widgets` lists worker widgets as out of scope because
"they would need a `widget` entry in the `native-ui` descriptor".

Workers already draw native screens through the worker native UI (one
QuickJS VM per environment and worker, components drawn in Compose and
SwiftUI). A widget is the same thing at a smaller, fixed size. If a widget
is a native-ui surface of its worker, then:

- each worker shows on Home what it knows, with the data it owns;
- the namespace rule holds (a bundle calls only its own worker), so no
  central "dashboard" worker has to read everybody's data;
- the same bundle runs in the ADE through `native-ui-web`, the browser host
  built for the docs site.

This replaces the earlier canvas idea of one dashboard worker that drew
everything.

The first four widgets:

| Widget | Worker | What it shows |
|---|---|---|
| Machine | `system` (new) | CPU, memory, temperature, GPU, disk I/O, space, network, load: the number and its recent history |
| Needs you | `harness` | questions, approvals and conversations that stopped waiting for the person |
| Sessions | `tmux` | sessions waiting, working, and the ones that stopped recently |
| Projects | `kanban` | projects by milestone, with progress and the next due date |

## Goals and non-goals

Goals:

- A worker declares widgets next to its pages, in the same bundle.
- A widget has a fixed set of sizes and a few typed parameters that change
  its context (which metrics, which project, which folder). The app draws
  the parameter form natively from the descriptor, without the VM.
- The same widget kind can sit on Home more than once with different
  parameters.
- A widget costs nothing while it is off screen, and shows its last frame at
  once when it comes back.
- One contract for every host: the app now, the ADE later.

Non-goals (for now):

- Syncing the layout between devices or with the ADE (W4).
- Widgets on the system home screen (iOS WidgetKit, Android Glance). Those
  run without the app and without a VM; they would need a different model.
- Machines other than the engine's in the Machine widget (W7).
- Claude Code sessions outside tmux (W8).
- Widgets from workers that have no app page (W10).

## What exists today

SDK and crate (this repository):

- `defineApp({catalog, pages})`, `packages/native-ui/src/app.ts:31-81`. A
  page renders one root node (`:86-96`); `mount(inst, name, params)` at
  `:98-127`; instances by host-allocated id at `:83`.
- The protocol lives in `packages/native-ui/catalog.json` (`protocol`,
  lines 673-732). `mount` is `[6, page, name, params]` (`:692`); `ready` is
  `{sdk, catalog, features, pages}` (`:684`); `init` is
  `{catalog, features, host, engine, app, env}` (`:687`). Unknown codes are
  ignored by the SDK (`src/runtime/wire.ts:158-186`).
- Versions: the catalogue (`catalogVersion` 3) versions tags and props; the
  `features` list (`ops.json.v0`, `list.splice.v1`, `text.handshake.v1`,
  `remote-screen.v1`) versions protocol capabilities. The SDK sends its
  features in `ready`, the host sends its own in `init`; nothing reads them
  yet (`hostInfo` is stored, `host()` is not exported).
- `buildNativeUi` (`src/build.mjs:128-171`) bundles with esbuild, fails above
  256 KiB, smoke-runs the bundle in the QuickJS test harness and returns the
  `ready` info, which nothing writes anywhere.
- `NativeUi` (`crates/native-ui/src/lib.rs`) registers `<ns>::native-ui`
  with this descriptor (`:360-371`):
  `{"internal": true, "native_ui": {"v": 1, "app": {title, icon, blurb},
  "bundle": {path, hash, size}, "catalog": n, "dev": bool}}`. `.app()` is
  mandatory (`parts()` panics without it, `:209-221`). There is no Node or
  Python builder; `docs/sops/native-ui.md:283-292` tells those workers to
  register the metadata by hand.
- Test host: `src/testing/index.mjs` (`createTestHost`, `mount`, `env`,
  `deliver`); conformance flows in `conformance/apps/*.tsx`, checked by
  `test/conformance.test.ts` and by CI (`ci.yml:1066-1070`).
- Web host (`packages/native-ui-web`, #1956): `NativeUiPreview` mounts a page
  by name with params and fills its box (no size prop; wide from 720 px);
  `NativeUiStill` draws a named-form tree with no VM.
- Only `kanban` (catalogue 2) and `browser` (catalogue 1) have a native app.

App (`iii-hq/app` at `cde2ef26`; paths under
`android/app/src/main/java/dev/iii/ide/` and `apple/IiiIde/`):

- Home kinds are a closed enum, each tied to one built-in app
  (`ui/home/HomeLayout.kt:25-53`, `UI/Home/HomeLayout.swift:33-109`).
- The layout is `home.<envId>` in `SharedPreferences`/`UserDefaults`, a list
  of `"<kind>:<S|M|L>"`. Reading drops unknown kinds and repeats
  (`HomeLayout.kt:170-185`), and every edit writes back what was read
  (`ui/shell/EnvShellState.kt:90-95`): **an entry the app does not know is
  deleted by the first edit of Home.**
- Discovery reads `engine::functions::list {include_internal:true}` and
  parses each `<ns>::native-ui` (`engine/WorkerUiApi.kt:144-195`,
  `Engine/WorkerUiApi.swift:140-215`). Both parsers ignore unknown keys (a
  `widgets` key is safe), refuse `v` other than 1, and **refuse a
  descriptor without `app.title`**.
- A page mounts only inside a deck card: `WorkerApp.attach(cardId, deck,
  screen)` (`workerui/WorkerApp.kt:218`), unmounted when the card leaves
  (`:279-303`). `env.visible` is "any view visible and the app in the
  foreground" (`:337-354`). There is no size negotiation and no cached last
  frame (only `RemoteScreen` keeps one).

ADE: no home or dashboard page and no native-ui host. Workers inject UI
through `ConsoleUi` scripts into page slots (`ade/web/src/types/injectable-ui.ts`).

## Decisions

| # | Date | Decision | Why |
|---|---|---|---|
| W1 | 2026-11-29 | A widget is a native-ui surface of its worker, declared in the worker's bundle, not code in the app. | The same widget then serves the app and the ADE, and the worker keeps its data. |
| W2 | 2026-11-29 | Sizes are today's S 1×1, M 2×1 and L 2×2, plus XL 4×2. XL exists only with 4 columns or more; with 2 columns an XL is drawn as L. | The Mac and the tablet have room for a chart with numbers; the phone does not. |
| W3 | 2026-11-29 | A worker widget kind with parameters may sit on Home more than once; the long-press menu gets Duplicate. Built-in widgets keep one per kind. | Machine for CPU and another for the GPU; Projects for two different projects. Changes the app's D9 for worker widgets only. |
| W4 | 2026-11-29 | The layout stays on the device, per environment (the app's D8). Syncing comes later, if it is missed. | No engine state to design now; the ADE gets its own layout. |
| W5 | 2026-11-29 | The built-in Chat and tmux widgets are replaced by the harness's Needs you and the tmux worker's Sessions, migrating the layout. | One widget per piece of data, owned by the worker that has it. See W13 for when. |
| W6 | 2026-11-29 | The harness owns Needs you (questions, approvals, stopped conversations); it gathers the approval-gate's pending approvals. | The harness already owns the questions and the sessions; control-plane's needs-you has no approvals. |
| W7 | 2026-11-29 | Machine shows the engine's machine in v1. Mesh machines come later, polled every 5 s through the node's namespace. | Observers do not cross machines (`mesh/README.md:832-834`). |
| W8 | 2026-11-29 | Claude Code sessions outside tmux (headless, background) are out of v1, for a later claude-code widget. | Sessions keeps to what tmux knows. |
| W9 | 2026-11-29 | The v2 layout is written under a new key, `homeLayout.<envId>`; `home.<envId>` is read once to migrate and never rewritten. Items the app does not know are kept as they are. | Today an unknown entry is deleted by the next edit; a new key also keeps an older app (a downgrade, a second install) from reading JSON it cannot parse. |
| W10 | 2026-11-29 | `.app()` stays mandatory: a worker with widgets also has an app page. | Both apps refuse a descriptor without `app.title`; the four first workers all have (or get) a page, and the widget's tap opens it. Supersedes the canvas note "`.app()` becomes optional". |
| W11 | 2026-11-29 | Widgets are catalogue 4 (the `Widget` tag, `List.fit`) plus the protocol feature `widget.v1` (the `surface` field of `mount`, the `surface` and `params` messages). Each widget in the descriptor states its own minimum catalogue; the app's `catalog` stays the pages' minimum. | A worker that adds a widget must not lock its pages away from apps on catalogue 3. |
| W12 | 2026-11-29 | A parameter's `when` is data (`{metrics: 'space'}`), not a function. | The app draws the form from the descriptor, without the VM, so it cannot run a closure. Supersedes the canvas's `when: (p) => …`. |
| W13 | 2026-11-29 | The Chat→Needs you and tmux→Sessions migration (W5) runs in milestone 4, and only for an environment whose harness or tmux worker offers the widget; until then the built-in widgets stay. | An engine with an older harness must not lose its Chat widget. |
| W14 | 2026-11-29 | A widget's update budget is one a second, enforced at the source: workers publish at most 1 Hz (the SOP says so). No host-side throttle in v1, and no test-host warning yet: add one if a widget turns out to update faster. | Compose and SwiftUI redraw from tree state; buffering ops per widget on the host is work no widget needs yet. |
| W15 | 2026-11-29 | The host keeps the last tree of each widget in memory and shows it while the VM comes back. On-disk frames (for a cold start) only if milestone 2 measures a slow first Home. | `NativeUiStill` already draws a tree without a VM; the app has no frame cache to reuse. |
| W16 | 2026-11-29 | Parameter options that come from the worker (`param.from`) are fetched by the host with a plain engine call to a function of the widget's own namespace, when the form opens. | The form exists before any VM, and the namespace rule still holds. |
| W17 | 2026-11-29 | The machine worker is named `system` (functions `system::*`, the app "System"). | No function, worker or registry entry uses the name. |
| W18 | 2026-11-29 | The system worker ships Linux and macOS together; macOS is tested on the Mac mini. | The engine runs on both; the person uses both. |
| W19 | 2026-11-29 | GPUs in the first release: AMD (sysfs) and NVIDIA (NVML through `dlopen`) on Linux, the Apple GPU on macOS. | The common GPUs of the machines the engine runs on. |
| W20 | 2026-11-29 | A parameter can name the widget sizes it is offered at (`sizes`, data like `when`); both must hold. A hidden parameter keeps its value. | A layout choice (tiles or a chart) only means something at L and XL; the form draws without the VM, so it cannot ask the view. |
| W21 | 2026-11-29 | Catalogue 4 carries the chart style of the approved prototype: `Stat.chart` (`backdrop`), `Chart.curve` (`smooth` by default, monotone) and a fading area fill, the same in both themes. See §6. | The Machine widget's tiles need their series behind the value, and the prototype's review found the text sitting on the chart. |

## Design

### 1. Declaring a widget (SDK)

```tsx
import { defineApp, defineWidget, param, useWidget,
         Widget, Row, Stat, For } from '@iii-dev/native-ui'

const machine = defineWidget({
  title: 'Machine',
  icon: 'cpu',
  blurb: 'CPU, memory, temperature, GPU, disk and network',
  sizes: ['S', 'M', 'L', 'XL'],
  size: 'M',                               // added at this size (else the first)
  params: {
    metrics: param.many(METRICS, {
      label: 'Metrics',
      default: ['cpu', 'ram', 'temp', 'net'],
      max: { S: 1, M: 4, L: 6, XL: 6 },
    }),
    window: param.one(WINDOWS, { label: 'History', default: '15m' }),
    volume: param.from('system::volumes', {
      label: 'Volume',
      when: { metrics: 'space' },          // W12
    }),
  },
  view: MachineWidget,
})

function MachineWidget() {
  const w = useWidget<typeof machine>()    // size(), params(), max(key), box()
  const samples = useSamples(w.params)     // the worker's own system::history + on-sample
  return (
    <Widget subtitle={hostName()} open="root">
      <Row gap={10}>
        <For each={samples().slice(0, w.max('metrics'))}>
          {(m) => <Stat label={m.label} value={m.value} series={m.series} />}
        </For>
      </Row>
    </Widget>
  )
}

defineApp({ catalog: 3, pages: { root: Root }, widgets: { machine } })
```

- `defineWidget` returns a declaration; `defineApp` takes them under
  `widgets`, keyed by id (`[a-z][a-z0-9-]{0,31}`, at most 24 per worker).
- `title` up to 40 characters, `blurb` up to 120, `icon` a Lucide name: the
  same rules as `.app()`.
- `sizes` is a non-empty subset of `S`, `M`, `L`, `XL`.
- Parameter kinds:

  | Kind | Value | Options |
  |---|---|---|
  | `param.one(options, o)` | one value | strings or `{value, label, icon?}` |
  | `param.many(options, o)` | an ordered list | same; `min`, `max` (a number or per size) |
  | `param.toggle(o)` | boolean | — |
  | `param.text(o)` | string | `maxChars` (≤ 200), `placeholder` |
  | `param.number(o)` | number | `min`, `max`, `step`, `unit` |
  | `param.from(fn, o)` | one value, or a list with `multi: true` | from `fn`, a function of the worker's own namespace returning `{options: [{value, label, detail?}]}` |

  Every kind takes `label`, `default`, `when` and `sizes`. `when` is
  `{<key>: <value>}`: shown when that parameter is shown and equals the
  value, or contains it for `many` (so a parameter whose `when` names a
  hidden one hides with it). `sizes` (W20) is a non-empty list of the
  widget's sizes, in S M L XL order: shown only while the widget is at one
  of them, or the form is setting one of them. Both must hold. A hidden
  parameter keeps its value, and the view still receives it.
- `useWidget()` works only inside a widget's view and returns `inst` (the
  mount's instance), `widget` (the declaration's id) and the signals
  `size()`, `params()`, `box()` (`{w, h}` in points) and `max(key)` (the
  per-size limit for `key`; a size it doesn't list takes the next smaller
  one's). A change of size or parameters updates them in place; the view
  is not remounted. There is no layout item id: the layout stays on the
  device (W4), and a widget that wants storage per placement keys it on
  its parameters.
- `Widget` (catalogue 4) is a widget view's root, as `Page` is a page's. Its
  props: `title` (default: the declaration's), `subtitle`, `badge` (a short
  text), `tone` (`muted`, `accent`, `attention`, `danger`, `success`),
  `open` (a page name) and `openParams`. The host draws the frame, the
  header and the tap from these props; the children are the body.
- No scrolling in a widget: a `Scroll` inside a `Widget` is drawn as a plain
  column and cut. `List` gets `fit` (catalogue 4): it shows the items that
  fit and ends with "+N more" (the app's D30), drawn by the host.

### 2. The build and the descriptor

- `ready` gains `widgets`: the declarations without the view, as JSON
  (`{id, title, icon, blurb, sizes, size, catalog, params: [...]}`). It is
  absent when the app declares none, so the `ready` of an app without
  widgets is byte for byte what it was.
- `buildNativeUi` already smoke-runs the bundle and gets `ready`. It writes
  `ready.widgets` next to the bundle (`native.widgets.json`) and fails the
  build when a declaration is invalid (bad id, size, kind, a `when` that
  names an unknown key or leads back to its own parameter, or `sizes` that
  are empty, out of order, repeated or not the widget's).
- The crate gets `.widgets(json)`; workers pass
  `include_str!("../native-ui/dist/native.widgets.json")`. The crate checks
  the JSON's shape (a parameter's `sizes` among them) and adds it to the
  descriptor. `v` stays 1: both apps
  ignore the unknown key, so an older app simply shows no widgets.

```json
"native_ui": {
  "v": 1,
  "app": { "title": "System", "icon": "cpu", "blurb": "…" },
  "bundle": { "path": "system/native.js", "hash": "…", "size": 48211 },
  "catalog": 3,
  "widgets": [{
    "id": "machine", "title": "Machine", "icon": "cpu", "blurb": "…",
    "sizes": ["S", "M", "L", "XL"], "size": "M", "catalog": 4,
    "params": [
      { "key": "metrics", "kind": "many", "label": "Metrics",
        "options": [{ "value": "cpu", "label": "CPU" }, "…"],
        "default": ["cpu", "ram", "temp", "net"],
        "max": { "S": 1, "M": 4, "L": 6, "XL": 6 } },
      { "key": "window", "kind": "one", "label": "History", "default": "15m", "options": ["…"] },
      { "key": "volume", "kind": "from", "label": "Volume", "fn": "system::volumes",
        "when": { "metrics": "space" } },
      { "key": "layout", "kind": "one", "label": "Layout", "default": "tiles",
        "options": ["…"], "sizes": ["L", "XL"] }
    ]
  }]
}
```

- The app lists widgets from the descriptor alone: the gallery opens without
  a VM. `ready.widgets` is checked again when the VM starts, as `catalog`
  is today; a widget the bundle no longer declares shows "This widget is no
  longer offered" and keeps its place.

### 3. Protocol (feature `widget.v1`)

All additions are append-only, per `catalog.json`.

| Message | Direction | Shape | Meaning |
|---|---|---|---|
| `mount` | host→VM | `[6, inst, name, params, surface]` | With a fifth field `{kind: "widget", size, w, h}`, `name` is a widget id and `params` its parameters. Without it, a page, as today. |
| `surface` (new) | host→VM | `[code, inst, {size, w, h}]` | The size changed (edit mode, a rotation, a new column count). The tree stays alive. |
| `params` (new) | host→VM | `[code, inst, params]` | The form saved new parameters. The tree stays alive. |
| `init` | host→VM | `features` includes `widget.v1` | The host can mount widgets. The SDK refuses a widget mount from a host without it. |
| `ready` | VM→host | `info.widgets` | The declarations (§2). |

- `env` stays per VM. A widget learns its size from its surface, not from
  `windowClass`.
- Instance ids stay host-allocated and stable across VM restarts; a widget's
  instance is tied to its layout item, not to a deck card.

### 4. The host (app)

The app-side page (`projects/worker-widgets/` in the app) owns the details;
the contract every host follows:

- **Frame.** Header (icon, title, subtitle, badge, tone) and the tap are the
  host's, from the `Widget` props. The body is the bundle's tree in the
  cell's box, minus the header.
- **Layout v2** (W9), per environment on the device:

  ```json
  homeLayout.<envId> = { "v": 2, "items": [
    { "id": "w1", "kind": "chat", "size": "L" },
    { "id": "w2", "kind": "system/machine", "size": "XL",
      "params": { "metrics": ["cpu", "ram", "temp", "gpu", "net", "space"], "window": "15m" } },
    { "id": "w3", "kind": "system/machine", "size": "S", "params": { "metrics": ["gpu"] } },
    { "id": "w4", "kind": "folders", "size": "M" }
  ]}
  ```

  Built-in kinds keep their keys; a worker widget is `<ns>/<widget>`. An
  item whose worker or widget is gone, or whose kind this app does not know,
  stays in the list and is not drawn (the app's D9 and D45). Parameters the
  widget no longer declares are dropped when the form next saves; missing
  ones take their defaults.
- **Gallery and form.** The gallery lists the descriptor's widgets under
  their app, with a live preview. Adding or editing opens the form: size
  first, then the parameters in declaration order, drawn natively (`one` as
  a segmented control or a menu, `many` as a checklist with grips, `toggle`
  as a switch, `from` as a menu loaded on open). The preview is a real mount
  with the draft parameters; Save sends `params` to the widget on Home.
- **Menu.** The long-press sheet (the app's D37) and the Mac's right-click
  menu: Open, Edit widget…, the sizes, Duplicate (W3), Edit Home, Remove.
- **Lifecycle and cost.**
  - A worker's VM starts when one of its widgets is on screen and Home is
    visible. Today it starts only when a page opens.
  - A widget is mounted only while its cell is on screen and Home is
    visible, and unmounted when it leaves.
  - The last tree of each widget is kept in memory and drawn at once when
    the cell comes back, while the VM catches up (W15).
  - A VM whose only views were widgets stops 30 s after the last one leaves.
    A VM with a page open follows today's rules (the memory ladder).
  - A widget counts as a view for `env.visible` and for the memory ladder.
  - If the VM fails, each of its widgets shows "Widget stopped" with Reload;
    widgets of other workers carry on.
- **Calls.** A widget calls only its own worker, as pages do today. When it
  needs another worker's data, its worker gathers it on the server (the
  harness reads approval-gate for Needs you).

### 5. The ADE (milestone 5)

- A Home screen in the ADE with the same grid and the same layout format,
  stored in the browser per engine (W4).
- `NativeUiPreview` gains a `widget` prop (`{id, params, size, w, h}`,
  milestone 1) and mounts that widget in a cell through `widget.v1`: a new
  size or new params go in place, a tap pushes the page it opens;
  `NativeUiStill` draws the cached frame.
- The ADE fetches descriptors the way the app does and draws the same
  gallery and form in React.

### 6. Chart style (catalogue 4)

The prototype on the design canvas drew Machine's tiles with the series
behind the value. Its review found a readability bug: the line and the
strong top of the area's fill ran under the label and the value. The
approved fix, and the rest of the look the review settled, are in
catalogue 4 (W21), unreleased, so changed in place:

- **`Stat.chart`** (tag 26, enum `statChart`: `under`, `backdrop`; default
  `under`, today's sparkline under the value). `backdrop` puts the series
  in the Stat's flow below the text block, edge to edge, down to the
  Stat's bottom edge: the chart is never behind the text, which is the
  fix. The Stat takes the height its parent gives it and the chart what
  the text leaves (32 at the Stat's natural height); under about 24 the
  chart is dropped and the text stays. `seriesKind` still applies.
- **`Chart.curve`** (tag 26, enum `curve`: `smooth`, `straight`; default
  `smooth`). `smooth` is monotone cubic interpolation (Fritsch–Carlson,
  the prototype's code, in the catalogue's doc): it never overshoots, so
  the line never shows a peak above the measured maximum, and flat runs
  stay flat. Bars ignore it; gaps break the curve. A Stat's line or area
  is always smooth.
- **The area fill** fades from the series' hue at about 52 % at its line
  down to 0 at the plot's bottom (about 24 % each with several series),
  with every line drawn over every fill. The same in light and dark: the
  review picked the stronger fill for both themes. Hosts may tune it per
  platform, never per theme.

On a page they need `catalog: 4`, and the SDK warns an app that declares
3 and uses them, unless it declares widgets: a widget's view runs at
catalogue 4, and the SDK cannot tell a view from a page. The conformance
flow `chart-style.json` covers the wire; the web host and the docs site
draw them.

## Data each widget needs

| Widget | Worker | Exists | Missing |
|---|---|---|---|
| Machine | system | nothing measures the machine today | the worker, the System page and the widget ([system-worker.md](system-worker.md)) |
| Needs you | harness | `harness::ask::list`, `harness::on-ask`, `harness::on-ask-settled`, `harness::ask::answer`; `approval::list-pending`, `approval::resolve`; sessions that end on a question are done with reason "awaiting answer" | `harness::inbox::list`, `harness::on-inbox`, `harness::inbox::resolve` (forwards to `approval::resolve`); a harness native app |
| Sessions | tmux | `tmux::sessions::list`, `tmux::on-changed` (agent `working`, `waiting`, `idle` per pane), `tmux::panes::capture` | `tmux::recent::list` (tmux forgets what closes: keep 7 days); a tmux native app |
| Projects | kanban | the native app (catalogue 2), `kanban::project::list`, `kanban::release::list`, `kanban::on-change` | `kanban::project::milestones` (milestones in order, with a short title, description, date, done and total, state); the app moved to catalogue 3 |

## Milestones

Each milestone is one deliverable with its pull request(s). 1 and 3 can run
in parallel; 2 needs 1; the widget part of 3 needs 1 and 2.

| # | Title | What | Where |
|---|---|---|---|
| 1 | SDK widgets | `defineWidget`, `param` (with `when` and `sizes`), `useWidget`, `Widget`, `List.fit`, the chart style (§6) (catalogue 4); `widget.v1` in the protocol; `ready.widgets`; the build writes `native.widgets.json`; the crate's `.widgets()`; the test host mounts surfaces and sends `surface`/`params`; conformance flows; `examples/widgets`; `NativeUiPreview` `widget`; the SOP and the docs site. | workers |
| 2 | Home widgets | Catalogue 4 and `widget.v1` on Android and Apple; layout v2 with its migration; worker widgets in the gallery; the form; surface mounts; the last-frame cache; XL; Edit widget… and Duplicate; `docs/apps.md`, `docs/worker-native-ui.md` and `PARITY.md`. PR with evidence. | app |
| 3 | System worker | The `system` worker on Linux, its System page and the Machine widget; macOS next ([system-worker.md](system-worker.md)). | workers |
| 4 | Agent widgets | Needs you (harness), Sessions (tmux), Projects (kanban) with the functions above; the Chat and tmux migration (W13). | workers, app |
| 5 | ADE widgets | A Home screen in the ADE running the same bundles on `native-ui-web`. | workers |

## Validation

Milestone 1:
- Unit tests for `defineWidget` and every parameter kind, including invalid
  declarations failing the build.
- Conformance flows: a widget mount with a surface, `surface` and `params`
  updating in place (no remount), `List fit` cutting with "+N more", a
  widget mount refused by a host without `widget.v1`, a parameter with
  `sizes` in the declaration, and the chart style (`chart-style.json`:
  backdrop Stats, a straight and a smooth Chart).
- The web host's conformance replay passes with the new flows.
- The crate's descriptor test covers `widgets`, and an older app's parser
  (fixtures from the app) still accepts the descriptor.

Milestone 2 (both platforms):
- Layout v2: v1 migration, unknown items kept across edits, Duplicate,
  removal, a worker that leaves and comes back.
- A widget unmounted off screen and with the app in the background (counted
  from the test host's log of `mount`/`unmount`).
- The last frame drawn before the VM is ready.
- The VM stopped 30 s after its last widget leaves.
- Screenshots of every size on the phone, the tablet and the Mac, the
  gallery, the form and the menu; screen-reader labels on the frame.

Milestone 3: see [system-worker.md](system-worker.md) §Validation.

## Open decisions

None left from the first review: the name, the platforms and the GPUs are
W17–W19.
