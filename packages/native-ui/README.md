# @iii-dev/native-ui

The SDK for a worker's **native app** in the iii app. A worker ships a small
TSX bundle; the iii app runs it in a QuickJS VM on the device (one VM per
worker, its own thread, a heap cap and a CPU deadline, no `eval`, no
network) and draws what it describes with its own Jetpack Compose (Android)
and SwiftUI (Apple) components. The script decides **what** appears; the app
decides **how and when** (layout, virtualized lists, gestures, text editing,
phone/tablet/Mac arrangement).

Design and wire contract: `ide/projects/worker-native-ui/design.md` (§4 the
capability object, §5 the protocol, §6 the catalogue, §10 this package);
the platform as the app builds it (the VM, what the host decides, the
`RemoteScreen`): `ide/docs/worker-native-ui.md`. The machine schema is
[`catalog.json`](catalog.json); the ide repo keeps a byte-identical copy at
`native/catalog/catalog.json`, checked by a unit test there. How a worker
ships an app end to end: [`docs/sops/native-ui.md`](../../docs/sops/native-ui.md).

**Linked by `workspace:*` inside this repository; published to npm as
`@iii-dev/native-ui` for apps outside it.** Publishing is automatic:
[`publish-npm-packages.yml`](../../.github/workflows/publish-npm-packages.yml)
runs on every push to `main` that touches this folder and stages a new
version on npm when the packed files differ from npm's `latest`, versioned
from the conventional commits since the last release (`feat` → minor, `!` or
`BREAKING CHANGE` → major, minor below 1.0.0, anything else → patch). A
maintainer approves the stage with 2FA (`npm stage approve <id>`, the id is in
the run's summary). To pick the version yourself, bump `version` in
`package.json` in your PR.

## What is in the package

| Entry | What |
|---|---|
| `@iii-dev/native-ui` | `defineApp`, the components (`Column` … `RemoteScreen`, `Widget`), `createList`, `List` and `itemHandler`, `defineWidget` (the Dashboard's and the Context's), `param` and `useWidget`, `defineMessage`, `useMessage` and `useSurface`, the `iii` capability object, the hooks, `parseUrl`, `IiiError`, and the Solid primitives an app needs |
| `@iii-dev/native-ui/renderer` | The `solid-js/universal` renderer the JSX compiles against (the build wires it; apps never import it) |
| `@iii-dev/native-ui/build` | `buildNativeUi`: TSX → one IIFE bundle, with size limits, a smoke run and `--watch` |
| `@iii-dev/native-ui/testing` | `createTestHost`: the bundle in `quickjs-emscripten` with the device VM's globals, driven like the app drives it |
| `@iii-dev/native-ui/catalog.json` | The canonical schema |
| `@iii-dev/native-ui/tsconfig.app.json` | The compiler options an app extends (no DOM, no Node, JSX for Solid) |
| `@iii-dev/native-ui/tsconfig.test.json` | The same for the app's tests, which run in Node (ES2023, Node types) |

## An app

```
<worker>/native-ui/
  package.json        dependencies: "@iii-dev/native-ui": "workspace:*"
                      devDependencies: "solid-js": "catalog:" (the JSX types), "@types/node", "typescript", "vitest"
  tsconfig.json       { "extends": "@iii-dev/native-ui/tsconfig.app.json", "include": ["src"] }
  tsconfig.test.json  { "extends": "@iii-dev/native-ui/tsconfig.test.json", "include": ["test", "vitest.config.mjs"] }
  build.mjs           buildNativeUi({ entry: 'src/app.tsx', outfile: 'dist/native.js', ns: '<ns>' })
  src/app.tsx         defineApp({ pages: { root: … } })
```

The full template, and why `solid-js` must be listed under pnpm, is in the
SOP.

```tsx
import { Button, Column, createSignal, defineApp, iii, Page, Text } from '@iii-dev/native-ui'

function Counter() {
  const [count, setCount] = createSignal(0)
  return (
    <Page title="Demo">
      <Column gap={12} padding={16}>
        <Text role="title">Count {count()}</Text>
        <Button kind="primary" onPress={() => setCount(count() + 1)}>
          Add
        </Button>
      </Column>
    </Page>
  )
}

defineApp({ pages: { root: Counter } })
```

That bundle mounts as the §5.7 counter of the design, byte for byte
(`conformance/counter.json`). [`examples/hello`](examples/hello) is a
slightly larger app (a list, a text field, buttons, a menu, storage) and the
known-good bundle to load in a host: `pnpm -F @iii-dev/native-ui build:example`
writes `examples/hello/dist/native.js`. [`examples/catalog2`](examples/catalog2)
does the same for catalogue 2 (`build:catalog2`, `dist/catalog2.js`), one
page per new piece, with the testTags a host's instrumented tests use, and
[`examples/catalog3`](examples/catalog3) for catalogue 3 (`build:catalog3`,
`dist/catalog3.js`: a dashboard-like overview, then a page per piece) and
[`examples/catalog5`](examples/catalog5) for catalogue 5 (`build:catalog5`,
`dist/catalog5.js`) and [`examples/catalog6`](examples/catalog6) for
catalogue 6 (`build:catalog6`, `dist/`, with what its functions answer) and
[`examples/catalog7`](examples/catalog7) for catalogue 7 (`build:catalog7`,
the same) and [`examples/catalog8`](examples/catalog8) for catalogue 8
(`build:catalog8`, the same).

### Pages

`defineApp({ pages, catalog? })` declares every page once; `root` is required. A page
is a component `(props: { page, params }) => JSX` or `{ component, modal?,
fullScreen? }`. The host mounts and unmounts page instances (one per card
of the app's deck); `iii.nav.push(name, params)` stacks a page and resolves
with the result its card leaves with (`usePage().pop(result)`), or `null`
after Back. `usePage()` gives the instance (`inst`, `name`, `params`) with
`pop` and `replace` bound to it.

### The catalogue an app needs

`catalog` (default 1) is the lowest catalogue version the app needs; it goes
in `ready`, and an iii app with an older catalogue shows "Needs a newer iii
app" instead of running it. Declare `catalog: 2` to use what catalogue 2
added (`Markdown`, `Lanes`, `hue`, `List.dragGroup`/`onDrop`,
`ListDetail.listFill`), `catalog: 3` for catalogue 3 (`Checkbox`, `Avatar`,
`Timestamp`, `CodeView`, `Stat`, `Chart`, `Gauge`, `Meter`, `Steps`,
`Waveform`, `Card.tone`, `List.anchor`/`onStartReached`, a toast with an
action), `catalog: 4` for `Stat.chart` and `Chart.curve` on a page,
`catalog: 5` for catalogue 5 (`Slider`, `TimePicker`, `Sentence`,
`DataGrid`, `Countdown`, `Timeline`, `Dial`, `HeatGrid`, `ValueView`,
`Diff`, `Treemap`, `Flow`, and what it added to `Chart`, `Stat`, `ListRow`,
`Divider` and `Meter`), `catalog: 6` for catalogue 6 (`Video`, `HtmlView`,
`Image.file`, `region`, `point`, `zoom` and `anchor`, `Scroll.snap`,
`Markdown.images`, `Text.size`, `TextField.role`, `ListRow.subtitleTone` and
`titleLines`, `CodeView.numbers`, `Timestamp.size`, `DataGrid.checked`,
`Diff kind="words"`, `Chart.ahead` and `zeros`, `Meter.tones`,
`Timeline.nowLabel`, `Waveform.source`, `onHold`, `Button.keys`,
`Page.shortcuts`, `iii.chat` and `iii.mic`), `catalog: 7` for catalogue 7
(`Canvas`, `Compare`, `Blocks`, `Pin`, `HtmlView.page`, `resize`, `fold` and
`cover`, `iii.clipboard.writeFile`, and a `file` in `iii.share` and
`iii.saveFile`), `catalog: 8` for catalogue 8 (`Ring`, `Road`, `Tiles`,
`Spine`, a hue, ids and squares in `Blocks`, `Meter.states`, `spans` and
`months` in a `Timeline`, `ahead` on a line of a `Chart` with `cone`, `marks`,
`endLabels`, `ticks`, `highlight` and `values`, `HeatGrid.cell` and `ink`, a
`Sentence` that counts, `Lanes.marks` and `folded`, `Pin.size`), `catalog: 9`
for catalogue 9 (`RemoteScreen.foot`, `mark` and `onDrag`, `Image.mark`),
`catalog: 10` for catalogue 10 in a page (`Band`; a message says 10 by itself,
or its own `catalog` where the pages need a newer one),
`catalog: 11` for catalogue 11 (`iii.files`), `catalog: 12` for catalogue 12
(`FileFace`, `FileView`, `Mosaic`, `Band.ground`, `Page.titleEnd`), `catalog: 13` for catalogue 13
(`MessageField`, `Text.fontWeight`, `solid` on a `Badge` and an `Avatar`,
`Chip.count`, `Markdown.size` and `names`, `ListRow.compact` and `titleWeight`,
`Card.kind` and `flush`, `ListDetail.listWidth`, `Page.onPress`, `Box.above` and
`hover`, `Band.fill`), and give the worker's descriptor the same
(`NativeUi::catalog(n)`, which the hub reads before it loads anything). The
SDK warns once when an app uses a piece newer than it declared (the
generated `SINCE` table says which version added what). Three fail instead
(`unsupported`): a file given to a request, in an iii app that draws less than
7; a `text` given to `iii.chat.open`, in one that draws less than 9; and
`iii.files.pick`, in one that draws less than 11. They ask nothing of what the
app declared, but for a file in some iii apps for Android of catalogues 7 to 9
([below](#catalogue-7-a-surface-of-boards-before-and-after-a-page-at-its-own-width)).
An app that needs none of it keeps 1, as the browser does, and runs on older
apps too.

**Or keep running on older apps and ask.** `iii.env.catalog` is the catalogue
the iii app draws. An app that has another way where a piece is missing goes on
declaring the lower number, and uses the piece only where it is drawn:

```tsx
const under = () => iii.env.catalog >= 9
<RemoteScreen foot={under() ? 72 : null} … />
<Show when={!under()}><Toolbar /></Show>        {/* no foot to lie on: the bar goes under the screen */}
```

An app that asks isn't warned where the app draws the piece, and is where it
uses one that the app doesn't. A host does what a catalogue added for every
app, whatever it declares, where this README says so: catalogues 9 and 11, all
of them, and, of catalogue 7, a file given to a request.
Read it in a component or a handler: as the bundle loads, the app hasn't said
it yet and it is 1.

**`drawsCatalog(13)` asks the same and hears of one more case.** The number is
cumulative, and the iii app of one system may have a catalogue before all that
came earlier: it says its number as it is, and the others in `iii.env.draws`.
`drawsCatalog(n)` is true for both, so ask it where a piece doesn't lean on
those of the catalogues between. A bundle that declares a number is still held
to `iii.env.catalog`.

Widgets (catalogue 4, below) don't raise it: each declaration carries its
own catalogue, so the pages keep running on older apps, and a widget's view
uses `Stat.chart` and `Chart.curve` without a warning (the SDK can't tell a
widget's view from a page, so in an app with widgets a page that uses them
isn't warned either: an older app draws its sparklines under and its lines
as it always did).

```tsx
defineApp({ catalog: 2, pages: { root: Board, ticket: Ticket } })
```

### Components

One component per catalogue type, with the catalogue's names: `Column`,
`Row`, `Box`, `Scroll`, `Spacer`, `Divider`, `Text`, `Icon`, `Badge`,
`StatusDot`, `Spinner`, `Progress`, `EmptyState`, `Image`, `StatusPanel`,
`Markdown`, `Button`, `IconButton`, `TextField`, `Switch`, `Segmented`,
`Chip`, `List`, `ListRow`, `Card`, `Lanes`, `Page`, `ListDetail`, `Sheet`,
`RemoteScreen`; catalogue 3 adds `Checkbox`, `Avatar`, `Timestamp`,
`CodeView`, `Stat`, `Chart`, `Gauge`, `Meter`, `Steps` and `Waveform`;
catalogue 5 adds `Slider`, `TimePicker`, `Sentence`, `DataGrid`,
`Countdown`, `Timeline`, `Dial`, `HeatGrid`, `ValueView`, `Diff`, `Treemap`
and `Flow`; catalogue 6 adds `Video` and `HtmlView`; catalogue 7 adds
`Canvas`, `Compare`, `Blocks` and `Pin`; catalogue 8 adds `Ring`, `Road`,
`Tiles` and `Spine`; catalogue 13 adds `MessageField`.

- **Props** are typed from the catalogue (`src/generated/props.ts`). Enums
  take their names (`role="title"`, `kind="primary"`); `null`/`undefined`
  means the default. Every component takes the common props `visible`,
  `testTag`, `a11yLabel`, `weight`, `width`, `height` (-1 = fill),
  `padding` (a number, `[v, h]` or `[top, end, bottom, start]`),
  `alignSelf`, `filesTo` (catalogue 12), and `ref` (a `NodeRef`, the anchor of `iii.ui.actionMenu`
  and the target of `iii.ui.focus`).
- **Events** are `on<Event>` props (`onPress`, `onLongPress`, `onChange`,
  `onSubmit`, `onSelect`, `onFocus`, `onDismiss`, `onRefresh`,
  `onEndReached`, `onFrame`, `onError`, `onKeyboard`, `onReady`, `onLink`,
  `onDrop`, `onStartReached`, `onEnd`, `onCommit`, `onEdit`, `onSort`,
  `onFilter`, `onOpen`, `onHold`, `onShortcut`, `onRegion`, `onCheck`,
  `onTime`); a `MessageField` has `onKey` and `onFiles`. A handler
  subscribes the node; the host only sends subscribed events and only arms
  the gestures behind them (no long-press haptic without `onLongPress`).
- **Slots**: `children` is slot 0; the other slots are props named after
  them (`actions`, `top`, `bottom`, `leading`, `trailing`, `list`, `detail`,
  `emptyDetail`, `header`, `empty`, `footer`, `control`). Where slot 0 has another name
  (`EmptyState.actions`, `StatusPanel.action`, `Page.body`,
  `Sheet.content`, `Lanes.lanes`, `Canvas.bar`), that prop works too.
- **Text**: the JSX children of `Text`, `Button`, `Badge`, `Chip`,
  `Markdown`, `Checkbox` and `CodeView` become their `text`
  (`<Text>Count {n()}</Text>`). Text anywhere else is not shown (a warning
  in the log).
- **Icons**: an `icon` prop takes a Lucide name; `ICONS` (and the type
  `KnownIcon`, which the editor offers) is the list the hosts of this
  catalogue bundle (`catalog.json` › `icons`). Another name draws a neutral
  square. Ten of them came with catalogue 6, and the build doesn't tell an
  app that declares less: `arrow-down-to-line`, `audio-lines`, `book-open`,
  `chart-no-axes-column-increasing`, `folder-x`,
  `message-circle-question-mark`, `message-square-plus`, `mic`, `pen-line`
  and `wrench`.
- `Switch`, `Checkbox`, `Segmented` and `Lanes` show the person's change at once; if the
  app does not take it (the `checked`/`selected` prop stays), the SDK sends
  the app's value back.
- `RemoteScreen` is only configured from the script (`session`, `wire`,
  `enabled`, `mode`, `mobile`, `keyboard`, `placeholder`, `maxScale`):
  frames and gestures go between the worker and the native view and never
  through the VM. Its `wire` names functions: `frames` is `{ fn, args }`,
  the function the host observes for frames
  (`{ fn: 'browser::on-frame-event', args: { session_id: '$session' } }`),
  and the other keys name the functions it calls. Every one must be in the
  app's namespace, or the view stays empty (the host logs why). Its
  events: `onReady()`, `onFrame(width, height, modeChanged)` (reload the
  page once when `modeChanged`), `onLongPress(x, y)` in page coordinates,
  `onKeyboard(false)` when the person closes the keyboard, `onError(message)`
  when the stream fails. The wire of the browser and the placeholders:
  design §6.7 and §6.8, `catalog.json` › `remoteScreen`.
  Two more keys, for an iii app that knows them (one that doesn't ignores
  them and observes `frames`, so keep that key too):
  - `stream`: the screen as video over WebRTC. `start` (`{ fn, args,
    renewMs }`) returns the offer, `answer`, `renew` and `stop` are
    `{ fn, args }`, all in the app's namespace. The app starts it as soon as
    the view is on screen, and shows the pictures while no video arrives.
    What the person does then goes back on the video's own data channel, not
    through `input`. Placeholders of its own: `$sdp` (the answer), `$sw` and
    `$sh` (the largest size the view can take, in dp).
  - `pull`: `{ fn, args, window }`, the pictures without a queue. The app
    keeps `window` calls (1 to 4, default 2) waiting and does not observe
    `frames`: an observer's calls queue in the engine when the network is
    slow, and the picture falls behind. The function answers a call as soon
    as it has a picture this viewer was not given, or without `frame` when
    none comes in time, `{ frame?, width, height, frame_seq, timestamp,
    active }`; `active: false` starts the lease again.

  Both, message by message: `projects/browser-redesign/live-view.md` in
  iii-hq/app; a worker that serves them: `browser`.
  From the iii app that draws catalogue 6 on, what the person does reaches the
  functions of `input` in the order it was done: keys and text once everything
  before them was answered, a press, a long press or a scroll once the keys
  and the text before it were. So answer
  as soon as the act is done: a press that is answered when its page has
  loaded holds back what is typed after it. **Answer with an error only when
  the act didn't happen**: an error throws away what already waits behind it,
  or what was typed after a press on a field would land in another one. An
  act that never left does the same: nothing goes out more than 15 s after
  the person did it (`onLongPress` isn't called then either). The app says it
  once, and what the person does from then on goes as ever. The error is one
  that the function itself answers, its own `timeout` too. A call that got no
  answer in 15 s, lost its connection once it had left or was ended by the
  engine may have happened: the app says that once, and it counts as answered
  and drops nothing.

### Catalogue 2: Markdown, Lanes, drag and drop, hues, listFill

All of these need `defineApp({ catalog: 2, … })`.

**`Markdown`** draws CommonMark (GFM tables, strikethrough, autolinks) with
the app's chat renderer; `dense` is the small type of a comment or a card,
`selectable` lets the person select text. Images show as their alt text and
raw HTML as text; past `limits.maxMarkdownChars` (200 000) the host draws
the start and a note. The host **never opens a link**: a tap is
`onLink(href)`, with the destination as written, and the script decides.

```tsx
<Markdown dense onLink={(href) => (href.startsWith('kan:') ? openTicket(href.slice(4)) : iii.openUrl(href))}>
  {ticket().description}
</Markdown>
```

**`Lanes`** shows its children, one per title, as columns side by side when
at least two fit the host's width (`laneWidth`, default 300 dp), or one per
page under a tab strip. `counts` puts a short text after each title.
`selected` is the lane in view (a page) or the one scrolled into view
(columns); `onSelect(index)` comes when the person settles on another page,
optimistic like `Segmented`'s. Each lane keeps its own scroll.

```tsx
<Lanes titles={['Todo', 'Doing', 'Done']} counts={lanes.map((l) => String(l.items().length))}
  selected={lane()} onSelect={setLane}>
  {lanes.map((source) => <List source={source} templates={[card]} />)}
</Lanes>
```

**Drag and drop**: a `List` with `dragGroup` lets a long press lift an item;
released without moving it is the item's `onLongPress`, moved it is a drag
to any `List` of the same group (itself included: a reorder). Releasing it
over a List fires that List's `onDrop(key, index, source)`: `key` is the
item's key, `index` its position among the target's items once it is out of
its old place, and `source` the List it came from as a `NodeRef`, the same
object that List's `ref` gave (null if it is gone), so compare it with your
refs:

```tsx
const refs: (NodeRef | undefined)[] = []
const drop = (to: number) => (key: string | number, index: number, source: NodeRef | null) => {
  const from = source ? refs.indexOf(source) : -1
  const item = from < 0 ? undefined : lanes[from].get(key)
  if (!item) return
  batch(() => {
    lanes[from].remove(key)
    lanes[to].splice(index, 0, { ...item, status: STATUSES[to] })
  })
  iii.call('kanban::ticket::move', { id: key, status: STATUSES[to] }).catch(() => {
    // put it back, and say so
  })
}
{lanes.map((source, i) => (
  <List ref={(n) => (refs[i] = n)} source={source} dragGroup="cards" onDrop={drop(i)} templates={[card]} />
))}
```

**Hues**: `hue` on `Icon`, `Badge`, `StatusDot` and `Chip` (`none`, `blue`,
`purple`, `teal`, `green`, `amber`, `rose`: the app's agent and project
colours) replaces the tone, or the Badge's variant, when it is not `none`.
In a List template, bind it to an item field holding the name
(`hue={row.hue}` with `{ hue: 'teal' }`): see Lists below.

**`ListDetail.listFill`**: on a wide window, while `showDetail` is false the
list takes the whole width (no detail column, no `emptyDetail`, no hide
button), so a board of `Lanes` fills the screen; with `showDetail` the list
goes back to its usual width beside the detail. No effect on a compact
window. Open a card by setting the lane and `showDetail` in one batch, so
the narrowed board shows the card's lane:

```tsx
const open = (lane: number) => (item: Ticket) => batch(() => { setLane(lane); setOpen(item.id) })
```

### Catalogue 3: dashboards, people, code and progress

All of these need `defineApp({ catalog: 3, … })`. The host draws each one
whole (no node per point, per line or per bar), formats and redraws what
changes with time, and sends one event when the person picks something.
How each host draws them: the ide repo's
`projects/native-ui-catalog-3/design.md`.

**`Checkbox`** is a box and its label (`text` or the children), optimistic
like `Switch`: `onChange(checked)`; `indeterminate` draws a dash (and a tap
sends `true`); `strike` crosses a checked label out (a to-do).

```tsx
<Checkbox checked={done()} strike onChange={setDone}>Write the tests</Checkbox>
```

**`Avatar`** shows the initials of `name`, an `image` (a data URI) or an
`icon`, in a circle or a rounded square, with an optional `status` dot. With
`hue` none its colour comes from the name, the same on every host.

**`Timestamp`** shows a moment (`at`, epoch ms) in the person's locale:
`relative` (5 min ago), `short` (5m), `elapsed` (a running 4:05), `date`,
`time`, `dateTime`. The host keeps it current; the script sends `at` once.

```tsx
<Timestamp at={run.started_at} style="elapsed" role="code" />
```

With `elapsed`, `size` (catalogue 6) makes it a clock: the size of its
digits, 16 to 120, shrunk to fit, as `Countdown`'s.

**`CodeView`** shows code (the children or `text`) in the app's code theme:
`language` colours what the host knows, `diff` colours added and removed
lines; `lineNumbers` from `startLine`, `highlight` marks lines or ranges
(`[12, [20, 24]]`), `wrap` or a sideways scroll; `onSelect(line)` gets a tap
on a line. Past `limits.maxCodeChars` the host draws the start and a note.
`numbers` (catalogue 6) are the ones to show instead, one per line, null for
none: the file's own in a pull request's patch. `onSelect` and `highlight`
still count from `startLine`, so look the line up in your list:

```tsx
<CodeView language="diff" lineNumbers numbers={own} onSelect={(line) => comment(own[line - 1])}>
  {patch}
</CodeView>
```

**`Stat`** is a dashboard tile: `label`, `value` (formatted by the script)
with a `unit`, an `icon` in a `hue`, a `delta` in a `deltaTone`, a `detail`
line and a chart of `series` (`seriesKind`), always smooth. `chart`
(catalogue 4) says where that chart goes: `under` the text (the default, a
32 dp sparkline) or as the `backdrop`, edge to edge across the bottom of
the Stat, from just below the text to its bottom edge. The text never sits
on the line or the strong part of the gradient: the chart is below it in
the layout, not behind it. A backdrop Stat takes the height its parent
gives it (`weight`, `height={-1}`, a Row with `align="stretch"`) and the
chart takes what the text leaves (about 32 dp at the Stat's own height;
under about 24 dp the host drops it and keeps the text):

```tsx
<Row gap={8} height={120} align="stretch">
  <Stat weight={1} label="CPU" value="24" unit="%" hue="blue" series={cpu} chart="backdrop" />
  <Stat weight={1} label="Memory" value="18.4" unit="GB" hue="purple" series={ram} chart="backdrop" />
</Row>
```

**`Chart`** draws a `line`, `area` or `bar` chart of one series (`number[]`)
or several (`number[][]`, with `hues` and `legend`); `null` is a gap.
`labels` name the points, `axes` adds the range and x labels, `thresholds`
dashed lines (`[{ value, tone?, label? }]`), `min`/`max` and `unit` the
scale. A press or a scrub shows a readout on the host; `onSelect(index)` is
the point let go on. `curve` (catalogue 4) joins a line's or an area's
points `smooth`ly (the default: a monotone curve, which never overshoots a
point, so it never shows a peak or a dip the data doesn't have, and keeps a
flat run flat) or `straight`. An area fills under its line with a gradient
of its hue that fades to nothing at the bottom (lighter with several
series), the same in both themes.

```tsx
<Chart kind="area" height={160} series={[api, db]} legend={['api', 'db']} labels={hours}
  thresholds={[{ value: 250, tone: 'danger', label: 'SLO' }]} axes unit="ms" />
<Chart kind="line" height={120} series={steps} curve="straight" />
```

**`Gauge`** fills a ring (or a `half` ring) to `value` (0..1), with the
percent or `text` inside and a `label`; past `thresholds` (`[warn, danger]`)
it turns warning, then danger. **`Meter`** is one bar split into `values`
(out of `max`, or their sum), with `hues`, `labels` and a `legend`.

**`Steps`** lists steps or milestones (`items: [{ title, detail?, state?,
progress? }]`, state `pending`, `active`, `done`, `blocked`, `failed` or
`skipped`), down a rail or across (`axis="horizontal"`), `compact` for
titles only; `onSelect(index)` gets a tap.

**`Waveform`** draws a recording's loudness (`peaks`, 0..1), the played part
(`progress`), `markers`, and `onSelect(fraction)` for a seek.

**`Card.tone`** gives a card the border and a faint fill of a tone
(`attention` for a question waiting, `danger` for a failure).

**`List.anchor="bottom"`** opens a List at its end and follows new items
while the person is at the end (a chat log); `onStartReached()` asks for
older items when the first ones come into view, and items spliced in at
index 0 keep the screen where it was.

**A toast with an action**: `iii.ui.toast(text, { action: 'Undo', kind? })`
resolves `true` when the person tapped the action, `false` when the toast
went away (at once on an older host). A toast sits above the `Page`'s
`bottom` (or a Sheet's fixed end) and above the keyboard, never on them.

```tsx
const undo = await iii.ui.toast('Message deleted', { action: 'Undo' })
if (undo) restore(message)
```

### Catalogue 5: time and data

All of these need `defineApp({ catalog: 5, … })`. As in catalogue 3, the
host draws each piece whole from its props and sends one event when the
person picks something; new here, it also moves what follows the clock (a
countdown, a now line, a run in progress, a live chart) without a message.
The exact rules, which every host follows, are the docs of `catalog.json`:
the shared ones in `timeAndData` (instants, zones, marks, taps, limits,
paths, how a value is written), then each type's and prop's.
[`examples/catalog5`](examples/catalog5) has a page per piece.

Three rules go for all of them:

- **The script sends instants, the host writes times.** `at`, `until`,
  `from` and `to` are epoch ms; the host writes them in the person's locale
  and in `zone` (an IANA name; none = the device's). The VM has no `Intl`,
  so don't work out a time of day or a day's start in the script: ask the
  worker for them, with `iii.env.timeZone` (the device's zone, new here) or
  the zone of the schedule.
- **Send what doesn't change with the clock.** `until` once, not a text a
  second.
- **Ids and indexes come back as they went**, and past a limit
  (`LIMITS.max…`) the host draws the first ones and says how many more.

What else is new on the wire: the events `end` (Countdown), `commit`
(Slider, Dial), `edit` (ValueView), `sort` and `filter` (DataGrid) and
`open` (Treemap), each an `on…` prop; the value type `value`, a JSON value
that travels boxed (`[v]`), so that `undefined` (not set) and `null` (the
JSON null) stay apart in `ValueView.value`/`base` and `Diff.before`/`after`;
and in `iii.env`, `timeZone`, `width` and `height` (the box the pages are
drawn in, in dp, sent again when it changes, for a layout the 720 dp cut
doesn't settle). In a widget nothing of catalogue 5 scrolls: a Timeline's
lanes, a DataGrid's rows, a HeatGrid and Flow's narrow form are cut at the
body's edge.

An iii app of an older catalogue shows "Needs a newer iii app" instead of an
app that declares 5, so declare it only when a page uses one of these; a
widget declares its own catalogue, and the app's other widgets keep running.
The docs site's web preview draws little of catalogues 5 and 6 (HtmlView, a
picture's `file`, a Text's `size`, `snap`, a Button's `keys`, a held button):
of the rest it shows an example's source, and the iii app draws it.

**`Countdown`** counts down to `until`: `digits` (3:12, 1:02:33), `ring`
(the digits in a ring that empties from `from` to `until`), `text` (in 3
minutes) or `bar` (only the bar). It stops at zero; `onEnd` comes once for
an `until` that passes while it is shown, never for one that had already
passed.

```tsx
<Countdown kind="ring" from={job.last_run} until={job.next_run} hue="blue" size={160} role="display"
  onEnd={refetch} />
```

**`Timeline`** is lanes over the hours or the days from `from` to `to`, with
their marks, a `now` line and `highlights` (a span across the lanes). A mark
`{ id?, at, for?, state? }` is solid once it is past and hollow before, and
turns by itself; `state` says `failed`, `running` or `missed`. A lane too
frequent to draw takes a `band: { every }` with only its exceptions as
marks. `onSelect(track, mark)`; `mark` is null off a mark. `labelWidth` is
the width of the names, so a Chart can line up under the hours. A track that
is silenced or switched off is `muted` (catalogue 6), in grey whatever its
`hue`: say it in its `detail` too.

```tsx
<Timeline from={day.start} to={day.end} now zone={zone()} selected={job()} onSelect={setJob}
  tracks={[
    { id: 'backup', label: 'Back up Postgres', hue: 'green', marks: [{ at: day.start + 54_000_000, for: 1_260_000 }] },
    { id: 'sync', label: 'Sync inventory', hue: 'blue', band: { every: 300_000 }, marks: failures() },
  ]} />
```

**`Dial`** is a day on a 24-hour face: `marks` at a `minute` (0 to 1439), and
a hand at `value` (none = the hand follows the clock when `now`). With
`onChange` or `onCommit` the person turns it, in steps of 5 minutes.
`onSelect(id)` is a tap on a mark.

**`HeatGrid`** is named `rows` by `columns` with a colour per cell: a `level`
(0..1), a few `dots` of hues, a `tone`; a cell not in `cells` is empty.
`label` is what its readout says. `onSelect(row, column)`.

**`Sentence`** is a schedule or a rule in words, with gaps to fill:
`parts` are texts and `{ id, text, label? }`; `onSelect(id)` opens your
editor under it (chips, a TimePicker), and `active` marks the gap being
edited.

```tsx
<Sentence parts={['Every', { id: 'days', text: 'weekday' }, 'at', { id: 'time', text: time() }]}
  active={open()} onSelect={setOpen} />
<Show when={open() === 'time'}>
  <TimePicker value={time()} step={5} onChange={setTime} />
</Show>
```

**`TimePicker`** picks a wall-clock time in place, with no zone in it:
`value` is `HH:mm` (`kind="time"`), `YYYY-MM-DD` (`date`) or
`YYYY-MM-DDTHH:mm` (`datetime`), and `onChange` gives the same. The worker
turns it into an instant, with a zone.

**`Slider`** picks a number from `min` to `max`, by `step`, with `marks` (the
versions of a value) and a `label` the script writes. `onChange` follows the
finger (a slow script gets the latest value, not a backlog); `onCommit`
comes once, when it lets go: save there.

**`ValueView`** shows any JSON `value` as a form, its objects and lists
opening in place (`expanded`: the paths open at first). With `editable`,
each field is edited in its own type and `onEdit(path, value)` gives the
change; `withValueAt` applies it and `valueAt` reads a place. Against a
`base`, what changed is marked. `hints` say what JSON can't: a field with
`options`, a number that is a `time`, its `decimals`, a `note`; null in a
path is every item of a list.

```tsx
<ValueView value={draft()} base={saved()} editable
  hints={[
    { path: ['status'], options: [{ value: 'paid', hue: 'green' }, 'pending'] },
    { path: ['paid_at'], kind: 'time' },
    { path: ['items', null, 'price'], decimals: 2 },
  ]}
  onEdit={(path, v) => setDraft((d) => withValueAt(d, path, v))} />
<Diff before={saved()} after={draft()} />
```

**`Diff`** says what changed between `before` and `after`: a line per field
(`inline`, at most `max`, 3, then how many more; 0 = all) or a `block` of
removed and added lines. In both, `undefined` is "not set" (a key created
or deleted) and `null` is the JSON null.

**`DataGrid`** is a table: its rows are a `createList` (as a List's, so only
what changed travels), its `columns` an `{ id, title, value? }` each, where
`value(row)` gives the cell (default: the field `id` of the row). The host
draws the cell by its JSON type, or by the column's `type`, `options` and
`decimals`. The header stays put, sorts (`onSort(column)`) and can show a
column's `summary`, whose parts filter (`onFilter(column, value)`); your
script does both, on the worker when there are more rows than you hold. In
a compact window there is no header, and each row is a card with the first
three columns, so put those first, and the sort and the filters above the
grid (a menu, a `Meter`) when `iii.env.windowClass === 'compact'`.

```tsx
const orders = createList<Order>({ key: 'key' })

<DataGrid source={orders} weight={1} sort={sort()} onSort={sortBy} onFilter={filterBy} onSelect={openOrder}
  onEndReached={more}
  columns={[
    { id: 'key', title: 'Key', width: 140 },
    { id: 'status', title: 'status', type: 'choice', options: statuses, summary: { kind: 'split', parts } },
    { id: 'total', title: 'total', decimals: 2 },
    { id: 'city', title: 'customer.city', value: (o) => o.customer.city },
  ]} />
```

**`Treemap`** fills an area with tiles by `value`, stronger by `heat` (0..1).
`onSelect(id)` is a tap; `onOpen(id)` is a second tap on the selected tile
(or a double click): go inside. **`Flow`** is two or three columns of nodes
joined by ribbons as wide as their `value`: who writes, where, who listens.
A `selected` node lights its own links.

What catalogue 5 adds to older pieces:

- **`Chart`** (bars): `tones`, one per bar or per series; `selected`, the bar
  in view; `stack="opposed"`, the first series up and the others down;
  `live={{ at, every }}`, counts per stretch of `every` ms, the last one
  begun at `at`: the host moves the window along with zeros until you send
  a new `series` and `at`. `onSelect` gives the index in the `series` you
  sent; a bar the host added comes after its end.
- **`Stat`**: the slots `control` (a Switch at its end) and `footer` (a
  Slider, a Meter).
- **`ListRow`**: `time` (epoch ms, in a column of its own, with `zone` and
  `timeTone`), `hue` (a dot before the title), `depth`, `expandable` and
  `expanded` (a tree; the script keeps what is open).
- **`Divider`**: `now`, the moment's line between what ran and what will.
- **`Meter`**: `selected` and `onSelect(index)`, for a tap that filters.

### Catalogue 6: media, gestures, the Chat and the microphone

All of these need `defineApp({ catalog: 6, … })`. The rules every host
follows are in `catalog.json`, `media`, then in each type's and prop's docs.
[`examples/catalog6`](examples/catalog6) has a page per piece.

**Files.** A picture, a recording or a page the worker has goes to the
person without passing through the script: the prop is a `HostFile`,
`{ fn, payload?, key? }`, and the app itself calls `fn` (a function of your
namespace) for the bytes, part by part, in any order:

```tsx
<Image
  file={{ fn: 'github::artifact::file', payload: { id: 482, path: 'after.png' }, key: 'sha256:9f2c1ab…' }}
  aspect={390 / 844}
/>
```

```
github::artifact::file  { id, path, offset, length }  →  { data, size, mime }
```

`data` is the base64 of at most `length` bytes from `offset` (fewer is fine,
none before the end is a failure), `size` the whole file's, the same every
time, `mime` its type. With a `key` the app keeps the bytes on the device
and doesn't ask again: `fn`, `payload` and `key` together name them, so the
same three must be the same bytes for ever (as `key`, a hash or a commit).
They go after 7 days (`limits.fileKeepDays`), or with the worker or the
environment. **Give no `key` to a picture that shows private things**
(somebody's screen, a document): without one nothing is kept. In a test,
`host.readFile('shot')` reads it as the app does and throws at an answer the
app could not use.

**`Image`** takes `file` besides `src` (with both, `src` is drawn until the
file is there: a small one first, then the sharp one) and `aspect`, the
whole picture's, the room it takes meanwhile. When `file` changes, the
picture it has stays until the new one is there: for something else's
picture (another order's) draw a new Image, inside a `<Show keyed>`. `region`
shows a part of it, `[x, y, w, h]` in fractions of the whole;
`regionAround(x, y, w, h?)` makes one around a point, kept inside the
picture. Without `zoom` the Image then takes the part's own shape. `point`
draws a pointer on it
(`{ x, y, tone?, hue? }`), and `zoom` lets the person enlarge and move it:
`onRegion(x, y, w, h)` says what is in view. `onPress(x, y)` is where in the
picture it was pressed; in a List template the place comes after the item:
wrap the handler in `itemHandler`. **`RemoteScreen`** has the same `region`,
`point` and `zoom`; with `mode="view"` and no `zoom`, in an app of catalogue
6 on, it takes no touch unless it has `onLongPress`, so a Card around it gets
the tap. When the worker refuses a gesture, the app shows its words: the same
ones at most once in 5 s, other ones at once, in the place of the last.

```tsx
<Image
  file={shot().file}
  region={regionAround(click.x, click.y, 0.4, 0.3)}
  point={click}
  zoom
  onPress={(x, y) => setClick({ x, y })}
/>
```

**Going back to a place.** The person moves the picture and presses "The
button" again: the region is the one it had, and it has to go out again. Two
things make that work: `onRegion`, so that the SDK hears that the picture
moved, and a signal of your own that holds the region and says so each time
it is set (`equals: false`):

```tsx
const [region, setRegion] = createSignal<PictureRegion | null>(null, { equals: false })

<Image file={shot().file} region={region()} zoom onRegion={() => {}} />
<Button onPress={() => setRegion(regionAround(click.x, click.y, 0.24))}>The button</Button>
```

A region that is computed (in the JSX, in a memo, out of what a poll
brought) goes out only when it changes: a render never pulls the picture
back while the person moves it. `Video`'s `at` is the same, with `onTime`.

**`Video`** plays a recording in the page: `src` (a `HostFile`), `poster` (a
data URI), `label`, `seconds` and `marks`, the moments worth going to.
Nothing is fetched before the person taps it, or before `at` asks for a
moment: then it loads and stays at that frame, also when it is there from
the start. Give `at` the mark that was picked, never what
`onTime(seconds, playing)` says, or the bar pulls against the person.
**`HtmlView`** shows a page somebody published (a report with a slider), from
`html` or from a file, at most 2,000,000 characters either way
(`limits.maxHtmlChars`), in a sealed box: its own script runs, but it opens no
connection, keeps nothing and sees nothing of the app. The box is the host's
work, not only a policy in the page's header (`media.sealed` in
`catalog.json`). On Android a page can still have a name looked up, which says
a few words to whoever answers for it; so there it takes no text from the
person. Never count on typing in it, on any device: a filter by taps is fine,
and what the person writes goes in a `TextField`. Nothing should live only in
the page either: six are alive at once in view, in the whole app (one more
shows its `label` and Show), and up to two more out of view, the last two
seen, which a device may let go of after a minute; one let go of opens again
as new. Out of sight a page is silent, whatever its script starts, and what
sounded goes on when it is back. No page has `speechSynthesis`; on an iPhone
or an iPad a frame inside it has no Web Audio either. A page with tabs may
move along its own history (`pushState` and `replaceState` with a query or a
place as the address, `?tab=2` or `#costs`, back and forward); on an iPhone
or an iPad `location` stays `about:blank`, so it reads where it is from
`history.state`. `onLink(href)` is a link the person pressed; it goes
nowhere by itself, and any other way the page tries to leave says nothing.
`onError` may also say `stopped` (the page doesn't answer) or `crashed`. With
neither `height` nor `weight` it is 400 dp high.

**`Markdown`** draws the pictures you give it in `images`, by the address
written in the text; the others keep their alt text. `onOpen(address)` makes
each a button.

```tsx
<Markdown text={body} images={{ 'shots/after.png': { file, w: 780, h: 1688 } }} onOpen={openPicture} />
```

What catalogue 6 adds to older pieces:

- **`Scroll`**: `snap="start"` or `"center"`, so that a drag comes to rest at
  a child, and `onSelect(index)` says which. `at` moves it there from the
  script; the index `onSelect` gave can go straight back into it.
- **`Text`**: `size`, in dp (16 to 120), for a figure larger than `display`.
  It grows with the person's text size as the roles do, wraps and is cut by
  `maxLines`, and never shrinks to fit: leave it room.
- **`Image`**: `anchor="top"` with `fit="cover"` keeps the top of a phone's
  screen in a small frame.
- **`ListRow`**: `subtitleTone`, for the reason under a name ("1 check
  failed" in `danger`). The words say it too, never the colour alone.
  `titleLines` lets a title that is a sentence take two lines, or three.
- **`TextField`**: `role`, for a name written in place (a title, the text of a
  note): the text in that role over a line, with no box.
- **A tone, for the one that is wrong**: `tone` in a hint of `ValueView`; a
  `DataGrid` column's `tone(row)`, from the row alone as `value` is (one that
  depends on more needs a new function when that changes; where one throws the
  cell is empty, or has no tone, and the error is reported);
  `Meter`'s `tones`, over a segment's hue; `detailTone` on a `Timeline`'s
  track. The words around it say what is wrong, never the colour alone.
- **`CodeView`**: `numbers`, the lines' own instead of counted ones (above).
- **`Timestamp`**: `size`, a large clock that counts up. **`Timeline`**:
  `muted` on a track, for one that is silenced or switched off, and
  `nowLabel`, the words in now's chip in place of the time.
- **`Steps`**: `end` in an item, a few words at the end of its title's line
  (`14:22`), in the vertical form that isn't `compact`.
- **`DataGrid`**: `checked`, the keys of the rows marked (an array; without
  it there are no boxes), and `onCheck(keys)` with all of them, those of rows
  a filter hides too. Marking shows at once; set `checked` to what you keep.
- **`Diff`**: `kind="words"` for texts people wrote, with `role` for their
  size: what stayed, what went and what came, word by word.
- **`Chart`** (bars): `ahead`, the points still to come, drawn hollow after a
  line at now. `onSelect` counts them after the ones of `series`; with
  `live`, one turns solid when its time comes. `zeros` draws a point of 0 as
  a small tick, so that "none" and "not read" (null) don't look the same, and
  no bar that isn't 0 smaller than 3 dp, so that one among sixty still shows.
  The empty points that `live` adds have no tick until you send a 0 there.
- **The icon `circle`** is a ring, the choice not taken beside `circle-dot`.
  In an app that declares an older catalogue it stays the full disc it was.
- **`Waveform`**: `source="mic"` draws the recording that runs, with nothing
  from the script.
- **`Button`** and **`IconButton`**: `onHold(phase)`, for a button that works
  while it is held: `start`, `out` (the finger slid away: letting go
  cancels), `back`, and at the end `release` or `cancel`. Every `start` has
  its end: when the button leaves the page or hides (`visible`), or its row
  leaves the List or goes to another template, the SDK itself calls the
  handler with `cancel`. A short press is still `onPress`.
  The app's question about the microphone ends the hold with `cancel` too:
  the first time, the person holds it again to talk.
- **`Page`**: `shortcuts={[{ id, keys, label }]}` and `onShortcut(id)`; keys
  as `j`, `shift+j`, `mod+enter` (`mod` is Cmd on Apple's, Ctrl elsewhere),
  each the character it writes in the person's layout. A press counts once:
  a key held down doesn't repeat it, but for the bare arrows (`arrowdown`),
  which move. Put a ListDetail
  inside the Page, never a Page in its `list`: side by side the shortcuts of
  the Page around it and of the detail's Page both work, the detail's first.
  A phone shows nothing of them: never the only way to do something. `keys`
  on a `Button` writes the key small at its end, on the desktop only; it is
  a hint, and the shortcut does the work.
- **`iii.nav.push` from a widget** opens the app with the page on top, within
  5 s of a touch on a widget of the app (letting go of a held button counts
  too: talk, then open the Chat with what was said); else `forbidden`, as
  `iii.chat.start` and `iii.chat.open` from one. In an app that declares an
  older catalogue it doesn't open the app: there a widget goes to a page with
  its own `open`.

**The Chat.** `iii.chat.start(text)` opens the app's Chat with `text` in a new
conversation's field (the person sends it), `iii.chat.open(session)` one that
exists. Both resolve false when there is none to open, or when the person left
the page before the engine answered; `open` also when the engine answers with
an error, or not within 10 s, and then nothing moves later either. Asked for
by a page that isn't on screen (a call answered after the person left), they
wait until it is; from a widget they go at once. What the person had written
there and not sent stays: `text` goes after it, a blank line between, and the
app says so. The Chat comes at once, over a Sheet or a menu of the app's own
too, and the promise resolves as soon as it is there.
The Sheet leaves the screen with its page and is there again when the person
comes back: close it in the script if it shouldn't be. Only a question of the
app's own (`confirm`, `prompt`, `openUrl`, `saveFile` on a computer, the
microphone's) is answered first. A stranger's text can go in it, for the app
keeps these forms, which its composers, the engine or Claude Code read as
more, as words: a `#file(…)`, an `@fn(…)`, an `@database(id="…")` and a
`/skill:…` get a character nobody sees after their sign; a `/`, `!` or `&`
that starts the text, and an `@` before a path that leaves the folder or is
hidden (`@../notes`, `@src/.env`), an MCP server's resource
(`@demo:doc://notes`) or an agent (`@agent-okapi`), a backslash before it,
which the person sees and the agent reads. Control characters go, and so does
U+FFFC, which the composers keep for the place of a pill; a text of nothing
else is `invalid`, as an empty one. What stays as it is: `@src/a.ts`, a file
of the folder, which an agent may attach (it works there already), and the
words that Claude Code obeys without a sign: `ultracode` anywhere sets more
agents to work, and `exit`, `quit`, `:q` or `:wq` (these two with a `!` too)
as the whole text closes it. Put words of your own around a stranger's, so
that a text is never only such a word.

**The microphone.** The app records and sends the sound to a function of
the worker; the script never has it:

```tsx
let recording: Promise<MicRecording> | undefined

<IconButton
  icon="mic"
  label="Hold to talk"
  onHold={(phase) => {
    if (phase === 'start') {
      recording = iii.mic.start({
        to: { fn: 'voice::dictation::audio', args: { id, seq: '$seq', pcm16: '$pcm', last: '$last' } },
      })
      recording.then((r) => r.done).then(({ reason, seconds }) => …, explain)
    }
    if (phase === 'release' || phase === 'cancel') recording?.then((r) => r.stop(), () => {})
  }}
/>
```

It is 16-bit mono PCM at 16,000 samples a second, a call each `chunkMs` (200
by default); in `args`, `$seq` is the call's number, `$pcm` its base64,
`$last` true in the last one. `start` works only within 5 s of a touch of the
person: a press, a hold, a long press, a choice, a link pressed (`Markdown`,
`HtmlView`) or a Page's shortcut that the script got as an event. A choice is
what they leave chosen, told once at the end: a Slider let go, a time taken,
something dropped. A yes to `confirm`, an item taken from `actionMenu` and the
button of a `toast` are touches too, from when they are given. Typing in a
field, its submit, a `prompt`'s answer, a `ValueView`'s edit, a scroll and a
focus are none, nor is the end of a hold: `release` and `cancel` take back the
start's, so a quick tap starts no recording that nobody holds. One touch
starts one recording: a script that starts again when one ends gets
`forbidden`, and so it does after the app's own Stop, or on another page than
the one that was touched, `iii.nav.push` included. The recording uses the
touch up for a widget's `iii.nav.push` and `iii.chat` too; so does a no
(`denied`), and only `busy` leaves it. The app asks them once per environment
and worker, before the first recording, with no default button (Return doesn't
answer it): `start` rejects with `denied` when they or the system say no (the
next press may ask again), and with `busy` when a recording runs already.
Without `to`, the app keeps up to 10 s until `sendTo` says where it goes,
which covers a worker that has to open a session first. `done` always
resolves, with `reason`: `stopped`, `limit`, `left`, `interrupted` or
`failed`. The app shows the person that the microphone is on, with a Stop of
its own.

### Catalogue 7: a surface of boards, before and after, a page at its own width

All of these need `defineApp({ catalog: 7, … })`, but for a file given to a
request (`iii.clipboard.writeFile`, below). The rules every host follows are in
`catalog.json`, `surface`, then in each type's and prop's docs.
[`examples/catalog7`](examples/catalog7) has a page per piece.

**`Canvas`**: pictures at their places on a surface the person moves and
enlarges. The script gives the boards and hears what was tapped; the camera,
the gestures, and which file of a picture is fetched and when are the app's,
so nothing runs in the script while a finger moves.

```tsx
<Canvas
  label="Checkout, 8 screens"
  weight={1}
  boards={screens().map((s) => ({
    id: s.id,
    x: s.x,
    y: s.y,
    w: s.w,
    h: s.h,
    title: s.title,
    playable: true,
    state: s.drawn ? 'ready' : 'drawing',
    files: [320, 640, 1280].map((w) => ({
      w,
      fn: 'canvas::screen::picture',
      payload: { id: s.id, w },
      key: `${s.hash}:${w}`,
    })),
  }))}
  labels={[{ id: 'phones', x: 0, y: 0, text: 'Phones', detail: '6 screens' }]}
  pins={[{ id: 'n1', board: 'cart', x: 0.5, y: 0.8, n: 1, state: 'waiting' }]}
  selected={selected()}
  onPress={(board) => setSelected(board)}
  onSelect={setSelected}
  onOpen={openNote}
  onPlay={play}
/>
```

- **Places** are in units, which are dp at zoom 1; `x` grows to the right in
  every language. The boards are told apart by `id`: one that is there with
  another `x`, `y`, `w` or `h` slides to it, a new one fades in. So to show
  another drawing use another `Canvas` (`<Show keyed>`), or its boards walk
  from one to the other.
- **`title`** stands over a board, after an arrow when it is `playable`. Neither
  is drawn while the board is under 64 dp wide.
- **`state`**: `planned` is a dashed outline; `drawing` lays thin, faint lines
  that move over what the board had, its edge in the ink (a block's `doing` has
  them strong: it is small).
- **`files`** is one picture at several widths, each a `HostFile` (above) with
  `w`, its own width in px. The app takes the narrowest that is wide enough
  for the size on the screen, so give three or four, twice as wide each time;
  one alone works, and is heavy in a surface with many. Give each a `key`.
- **`onPress(board, x, y)`**: a tap, with the place on the board in fractions
  of it; on no board, `null` and the place in the world. A tap selects nothing
  by itself. `onSelect(id)`: a board's title, an arrow key, or a label;
  `onOpen(pin)`: a pin; `onPlay(board)`: the arrow in the title of a
  `playable` board, for you to set `playing`; without it the arrow is part of
  the title. `onLongPress` has `onPress`'s arguments. A double tap goes to the
  board, or to all, and says its first tap as `onPress`.
- **`view`** asks for a place: `{ all: true }`, `{ boards: ['cart'] }`,
  `{ x, y, w, h }`, each with `pad` in dp (24), or `{ by: 1.35 }`, a step
  larger. It asks each time its signal is set, with the same place too, so a
  button "All" is `setView({ all: true })` and needs nothing else. Make the
  object anew: a signal set to the very same one says nothing. A place made in
  the JSX goes out when it changes. A view holds: until the person moves the
  surface, "all" stays all as boards come and the window changes. One of
  `boards` that made room for the bar keeps that room when the selection
  goes, so nothing moves under the finger. With none, a new Canvas shows all.
- **`onRegion(x, y, w, h, zoom)`** says where it came to rest, whoever moved
  it. `{ x, y, w, h, pad: 0 }` with what it said goes back there: that is how
  to open a drawing where the person left it.
- **`inset`** is the room that something you draw over the surface takes (a
  strip at the bottom, a panel): what is placed goes in what is left.
- **`bar`**: buttons for the selected board, which the app keeps by it:

  ```tsx
  bar={
    <>
      <IconButton icon="play" label="Play" onPress={play} />
      <IconButton icon="copy" label="Copy as a picture" onPress={copy} />
    </>
  }
  ```

- **`mode="point"`** while the person is to say where: a crosshair, and every
  tap at once; Escape is `onDismiss`, for the script to go back to browse.
  **`mode="still"`** for a few boards inside a page that scrolls.
- **`playing={{ board, src }}`** puts the live page of a board in its place,
  sealed as an `HtmlView`'s, with `onReady`, `onError` and `onLink`. A tap
  beside it is `onPress`, and Escape `onDismiss`: the script stops it, with
  `null`. No `view` is needed with it: a board that starts to play out of view,
  or too small to read (its page under half its size), is gone to.
- **`cursor={{ board, x, y, label: 'Mira' }}`**: who works on it, and where.
- **`labels`** are words at a place, at their own size whatever the zoom: a
  section's name over its boards, or (`place="below"`, with `hue` and
  `detail`) a drawing's under them. `minZoom` hides one where names would run
  into each other.
- A pin that is `done` is smaller than the others, and as easy to tap.
- At most 1,000 boards, 200 labels and 500 pins. `selected` takes an array
  too: one outline around them all, their titles inside.

**`Compare`**: before and after of one picture. `wipe` cuts one over the
other at a line the person drags, `side` puts them side by side, `hold` shows
the before while it is pressed.

```tsx
<Compare
  label="Payment, before and after round 4"
  before={{ fn: 'canvas::screen::picture', payload: { id: 'pay', round: 3 }, key: 'r3:pay' }}
  after={{ fn: 'canvas::screen::picture', payload: { id: 'pay', round: 4 }, key: 'r4:pay' }}
  beforeLabel="Round 3"
  afterLabel="Now"
  aspect={390 / 844}
  fold
/>
```

With `fold`, on a foldable held as a book the hinge is the line: the before
on one page, the after on the other. `at` (0 to 1) puts the line somewhere
from the script; no event says where the person left it. `pins` are the notes
that asked for the change, on either side.

`region={[x, y, w, h]}` shows a part of both, in fractions of a picture: a
computer's screen says nothing on a phone at a quarter of its size, so begin
at the place that changed, with a button that sets it to null for all of it.
The frame takes the part's shape, and the pictures move there; the line stays
where the person put it. Each picture shows the same fractions of itself, so
two sizes of one screen show the same place.

**`Blocks`**: one block per thing: done, being done, to come. Its `label`
says it in words. It draws no more than it has room for, then `+N`.

```tsx
<Blocks
  label="2 of 4 screens are drawn"
  items={[{ state: 'done' }, { state: 'done' }, { state: 'doing' }, { state: 'todo', w: 2 }]}
/>
```

`size="tile"` draws them tall, a screen each; `w` (1 to 4) is how wide one is
beside the others, a computer's screen beside a phone's. `past` is one done
before this time.

**`Pin`**: a note's number as the Canvas draws it, in the list of the notes.

```tsx
<ListRow title="Say when the order arrives" leading={<Pin n={2} state="doing" />} onPress={() => goTo(2)} />
```

**`HtmlView` at a page's width.** `page` lays the page out at a size of its
own, whatever the box's, and scales it to fit, so that a phone can show a
computer's screen, and a computer a phone's. With `resize` the person changes
that width with a handle at each side:

```tsx
const [page, setPage] = createSignal<PageSize>({ w: 390, h: 844, radius: 24 })

<HtmlView
  label="Checkout, playing"
  src={{ fn: 'canvas::screen::page', payload: { id: 'cart' }, key: 'r4:cart' }}
  page={page()}
  resize={{
    min: 320,
    max: 1440,
    stops: [
      { w: 390, h: 844, label: 'Phone' },
      { w: 820, h: 1180, label: 'Tablet' },
      { w: 1440, h: 900, label: 'Computer' },
    ],
  }}
  cover={{ fn: 'canvas::screen::picture', payload: { id: 'cart' }, key: 'r4:cart:640' }}
  onFrame={(w, _h, scale) => setSize(`${w} dp, at ${Math.round(scale * 100)} %`)}
/>
```

`onFrame(w, h, scale)` says the size as it is, also while a handle moves (at
most 10 times a second); `onEnd(w, h)` once, where it was let go. `page` asks
as `view` does: set the signal again and a page the person made wider goes
back. `cover` is drawn until the page's first frame. `fold` draws the shadow
of a foldable's middle.

**A file to the clipboard, to another app, to Downloads.** What the worker
has goes there without passing through the script:

```tsx
await iii.clipboard.writeFile({ fn: 'canvas::screen::picture', payload: { id, w: 1280 }, key }, 'image')
iii.ui.toast('Copied')

await iii.share({ file: { fn: 'canvas::screen::picture', payload: { id, w: 1280 }, key }, filename: 'cart.png' })
const { path } = await iii.saveFile({ file: { fn: 'canvas::file', payload: { id } }, filename: 'checkout.html' })
```

`writeFile` takes a picture `as` `'image'` or UTF-8 `as` `'text'` (a page's
HTML, to paste in an editor), within 60 s of a touch of the person on a page
of the app, else `forbidden`: long enough to ask the worker to draw the
picture first. It resolves when the file is there: say "Copied" then. A newer
copy takes the place of one on its way (`cancelled`). `share` resolves when the
system's sheet is shown, whatever the person does there: never say "Sent", and
take `cancelled` as nothing happened. `share` and `saveFile`
take up to 100 MiB this way, within the same 60 s, and show the person that
they are on their way past 1 s, with Cancel (`cancelled`); bytes the script has
already (`data`) and text need no touch. Another page doesn't end the 60 s, as
it does the 5 s of `iii.mic.start`. An iii app that draws an older catalogue
can't take a file, so there all three are `unsupported` at once, before
anything is sent: offer the person something else (`clipboard.writeText` of a
link). What `defineApp` declares doesn't matter: an app that declares less, to
be seen in older iii apps too, asks `iii.env.catalog >= 7` first. Some iii apps
for Android of catalogues 7 to 9 still answer `unsupported` to one that
declares less than 7, so say what the person can do then too.

**`iii.env.hinge`**: `{ at, size }`, where the screen bends, in dp of the
page's box: from its start side when `posture` is `book`, from its top when it
is `tabletop`; `null` when nothing bends there. So a page can put one thing on
each side:

```tsx
<Show when={iii.env.posture === 'book' && iii.env.hinge} fallback={<Phone />}>
  {(hinge) => (
    <Row>
      <Box width={hinge().at}><Notes /></Box>
      <Spacer size={hinge().size} />
      <Box weight={1}><Surface /></Box>
    </Row>
  )}
</Show>
```

### Catalogue 8: what is made of parts, and when it lands

All of these need `defineApp({ catalog: 8, … })`. They are for things made of
other things, each done, in review, in progress or to do: a project of its
milestones, a milestone of its tickets. The rules every host follows are in
`catalog.json`, `parts`, then in each type's and prop's docs.
[`examples/catalog8`](examples/catalog8) has five of a kanban's pages, then a
page per piece.

**Four states, one hue.** `done` is full, `review` lighter, `doing` has
diagonal lines, `todo` is the empty track; whatever a thing's colour, each
state looks the same in every piece below. Give one thing one hue everywhere.
A thing with no colour has the hue `none`, which is the muted tone here; in a
Chart and a Meter, where an entry `none` is a hue like a missing one, give it
`tones={['muted']}`. Where a piece takes `parts` they are
`[{ state, value }]`, in any order: the app draws them in the order above, and
nothing that is there is ever too small to be seen.

**`Ring`**: how far it is. Inside, the whole; outside, an arc for each of its
pieces, as long as its share and with parts of its own.

```tsx
<Ring
  label="Webhooks v2, 24 of 44 done, 4 days late"
  size={184}
  hue="blue"
  parts={[
    { state: 'done', value: 24 },
    { state: 'review', value: 3 },
    { state: 'doing', value: 4 },
    { state: 'todo', value: 13 },
  ]}
  arcs={milestones().map((m) => ({ id: m.id, label: `${m.name}, ${m.says}`, n: m.n, parts: m.parts }))}
  numbers
  text="55"
  unit="%"
  detail="24 of 44 done"
  selected={picked()}
  onSelect={setPicked}
/>
```

- `arcs={[]}` is a dotted circle: there could be some, there is none yet. With
  no `arcs` there is no outside, and the inside takes the room.
- `value` is how long an arc is beside the others; for the steps of a plan,
  which are all as long, give each 1. `tone` draws one solid: the step that
  waits for the person.
- `onSelect(id)` is a tap on an arc, `onSelect(null)` one in the middle. What
  the middle says of the arc picked is yours to set, in `text` and `detail`.
- In a small Ring `detail` goes first, then the number: `label` has to say it
  all.
- `numbers` puts each arc's `n` on it, from 160 dp on.

**`Road`**: where one thing is between its start and its end: a line up to
now, the diamond on the day it is due, the disc on the day it lands.

```tsx
<Road
  label="Due Dec 20, lands Dec 22, 2 days late"
  hue="blue"
  from={m.startedAt}
  due={m.dueAt}
  lands={m.landsAt}
  words={{ now: 'Today', due: 'Due Dec 20', lands: 'Lands Dec 22' }}
/>
```

The dates are yours to write, as the words on screen are. Landing on a later
day than it is due is late, on an earlier one early, each in its tone; on the
same day the diamond stands for both.

**`Tiles`**: a page of a few things of different sizes, which arranges itself
by its own width.

```tsx
<Tiles
  weight={1}
  ids={['you', ...projects().map((p) => p.id), 'news', 'week']}
  layouts={[
    // On a phone: one under another, the projects two by two.
    { rows: [{ cells: [{ tiles: ['you'] }] }, { each: projects().map((p) => p.id), min: 150 }, { each: ['news', 'week'], min: 280 }] },
    // From 1000 dp on.
    {
      from: 1000,
      rows: [
        { cells: [{ w: 2, tiles: ['you'] }, { tiles: ['news', 'week'], grow: 'news' }] },
        { each: projects().map((p) => p.id), min: 190, grow: true },
      ],
    },
  ]}
>
  <Card>…</Card>
  <For each={projects()}>{(p) => <ProjectTile project={p} />}</For>
  <Card>…</Card>
  <Card>…</Card>
</Tiles>
```

- `ids` are one per child, in the order of the children; the layouts call them
  by these. A child that a layout leaves out isn't drawn, and keeps its state.
- `layouts` go from the narrowest up: the last whose `from` fits holds. It is
  the Tiles' own width that counts, not the window's, so nothing here asks for
  `iii.env.windowClass`, and it is the same under a sidebar.
- A row is `cells`, side by side, each with one tile or several, stacked; or
  `each`, as many in a line as fit. `w` shares the width, `width` fixes it.
- With a height (`weight`, `height`) the rows with `grow` share what is left,
  and it scrolls when there is nothing left. With none it is as tall as its
  tiles.
- A tile that another layout moves is the same tile: what is typed in it
  stays.

**`Spine`**: what comes next, down the page: a date and a mark at the start,
and beside them whatever the child is. It is the Timeline of a phone.

```tsx
<Scroll weight={1}>
  <Spine
    items={[
      { mark: 'now', label: 'Today', detail: 'Tuesday' },
      { mark: 'ask', label: 'For you', detail: '1 of 4', tone: 'attention' },
      { mark: 'due', label: 'Dec 20', detail: '5 days' },
    ]}
  >
    <Button small onPress={openWork}>7 working</Button>
    <Question />
    <MilestoneCard id="signed" />
  </Spine>
</Scroll>
```

**`Blocks` in a hue** is a block per ticket. Each may have an `id`, which
`onSelect` sends, and a `label`; `ask` draws a line around the one that waits
for the person, `live` a dot in the one somebody is on.

```tsx
<Blocks
  label="Signed payloads, 7 of 12 done"
  size="square"
  side={22}
  hue="blue"
  items={tickets().map((t) => ({ id: t.key, state: t.state, label: t.title, ask: t.asks, live: t.live }))}
  selected={ticket()}
  onSelect={setTicket}
/>
```

`size="square"` wraps to as many rows as it needs; `line` shares one row and
ends in `+N`. A square of one block is a project's colour beside its name.
Without `hue` a Blocks is catalogue 7's, in the ink.

**A `Meter` with `states`** says the same in one bar; `total` is its `max`.

```tsx
<Meter values={[24, 3, 4]} max={44} states={['done', 'review', 'doing']} hues={['blue', 'blue', 'blue']} />
```

**`Timeline` with `spans`**: a track per project, a span per milestone, as a
capsule with its parts or, with `items`, a block for each ticket.

```tsx
<Timeline
  weight={1}
  from={dayOf(-37)}
  to={dayOf(54)}
  zone="America/Sao_Paulo"
  now
  nowLabel="Today"
  months
  tracks={projects().map((p) => ({
    id: p.id,
    label: p.name,
    hue: p.hue,
    end: '55%',
    parts: p.parts,
    detail: '4 days late',
    detailTone: 'attention',
    detailIcon: 'triangle-alert',
    asks: 3,
    spans: p.milestones.map((m) => ({
      id: m.id,
      from: m.startedAt,
      to: m.dueAt,
      due: m.dueAt,
      lands: m.landsAt,
      label: m.name,
      detail: '7/12',
      parts: m.parts,
      who: [{ name: 'Backend Engineer', icon: 'bot', hue: 'blue' }],
    })),
  }))}
  selected={project()}
  onSelect={(track, span, item) => open(track, span, item)}
/>
```

- Spans that overlap go on lines of their own, as few as hold them (`line` says
  which, when it matters), and the lane is as tall as it needs. Give the Timeline no height in a Scroll, or a
  `weight`, and it scrolls under its axis.
- `lands` after `due` is a dashed tail in the late tone, up to its disc; `note`
  says it in words at the end of it. `open: true` is for one with no end yet.
- In a track with spans `onSelect` has three arguments: the track, the span or
  the mark, and the block; `null` for what the tap wasn't on.
- `items` are as a Blocks', with a `who` each. An `id` that `ask`s in two lanes
  is joined by a line: two milestones that wait for one answer.
- `months` names the months over the days. Steps of days are counted from the
  first midnight that isn't before `from`: begin on a Monday and the axis says
  Mondays.

**`Chart`: the way ahead.** `ahead` now takes a line too, dashed from its last
point on, and `cone` says how sure it is.

```tsx
<Chart
  kind="line"
  height={200}
  series={[done(), done().map(() => 44)]}
  hues={['blue', 'none']}
  tones={[null, 'secondary']}
  ahead={[pace().ahead, pace().ahead.map(() => 44)]}
  cone={{ series: 0, low: pace().low, high: pace().high }}
  marks={[
    { x: dueAt(), series: 1, kind: 'due', label: 'Due Jan 5' },
    { x: landsAt(), series: 1, kind: 'lands', tone: 'attention', label: 'Lands Jan 9' },
  ]}
  endLabels={['24 done', '44 in all']}
  ticks={[{ x: 0, label: 'Nov' }, { x: 8, label: 'Dec' }, { x: 16, label: 'Jan' }]}
  axes
  yLabels={false}
  min={0}
/>
```

`x` of a mark and of a tick counts points, through `series` and on into
`ahead`, and may lie between two. Bars have `highlight`, the first point that
is in full (the ones before it are paler: last week beside this one), and
`values`, each bar's number over it.

**`HeatGrid` small**: `cell` draws squares with no words, as many weeks as
fit; `ink` is for a count of things that have a colour each. `ahead` in a cell
is a day that hasn't come.

```tsx
<HeatGrid
  a11yLabel="Tickets done each day, 16 weeks"
  rows={WEEKDAYS}
  columns={weeks().map((w) => `week of ${w.name}`)}
  cells={days().map((d) => ({ r: d.weekday, c: d.week, level: d.n / 6, label: `${d.n} done`, ahead: d.ahead }))}
  cell={14}
  ink
/>
```

**A `Sentence` that counts**: `step` puts a minus and a plus around a slot,
and words may have a `tone`. The number is yours: `onChange(id, by)` says
which way.

```tsx
<Sentence
  parts={[
    'With',
    { id: 'agents', text: `${agents()} agents`, step: true, min: agents() <= 1, max: agents() >= 6 },
    'it lands on',
    { text: 'Jan 9' },
    ',',
    { text: '4 days late', tone: 'attention' },
    '.',
  ]}
  onChange={(id, by) => setAgents((n) => n + by)}
/>
```

**`Lanes`** has a mark before each title and folds a lane to a strip, which
still takes a card that is dropped on it. A tap on the strip is `onSelect`, as
moving to a lane on a phone is; what folds one is yours, and opening it too.

```tsx
<Lanes
  weight={1}
  titles={['To do', 'In progress', 'Done']}
  counts={['12', '4', '26']}
  marks={[{ state: 'todo', hue: 'blue' }, { state: 'doing', hue: 'blue' }, { icon: 'circle-check', tone: 'success' }]}
  folded={folded()}
  selected={lane()}
  onSelect={(i) => {
    setLane(i)
    setFolded((all) => all.map((v, at) => v && at !== i))
  }}
>
  …
</Lanes>
```

**`Pin`** has a `size`, 16 to 40: a milestone's number beside its name.

**The arithmetic**, `@iii-dev/native-ui/parts`: where every stretch, tile, span
and mark goes, in plain JS. An app needs it only to know what a piece will do
at a width (`placeTiles`), or how many lines a track takes (`linesOf`).

### Catalogue 9: a live screen under a bar, in a grid and beside a conversation

For an app of any catalogue: ask `iii.env.catalog >= 9` (above) and keep
another way for the rest. The rules every host follows are in `catalog.json`:
`remoteScreen`, `media.mark` and `chatOpen`.

- **`RemoteScreen foot`**, in dp: the lowest part of the node isn't the page's,
  so a bar can lie there (a `Box align="bottom"` around both). The page is laid
  out that much shorter, and under it the app goes on with the colours of the
  picture's lowest row. At most half the node.
- **`RemoteScreen onDrag(way)`**: a finger scrolls the page, `up` (one reads on)
  or `down`: once for each gesture, and again when it turns. For a bar that
  makes room. Not for a mouse, nor for a finger that moves the enlarged picture;
  a map of the site's own can't be told from its page. It is no touch for
  `iii.mic`.
- **`mark`** on a `RemoteScreen` and an `Image`: `[x, y, w, h]` in fractions of
  the whole picture, as `region`: an outline there, the rest dimmed. It brings
  nothing into view (`region` does) and has no words: say beside it what it is.
  It doesn't follow a page that moves: take it away then.
- **`iii.chat.open(session, { text })`**: the conversation with `text` in its
  field, never sent, after what the person has there already. False, and
  nothing moves, where nobody can write (a sub-agent's, an archived one). In an
  iii app of an older catalogue it is `unsupported` and nothing is sent: offer
  "Copy" there.
- **A `RemoteScreen` out of sight stops by itself**, once it is more than 120 dp
  from what its scrollers show, and starts again as it comes near, with its last
  picture there meanwhile. A grid of live pages runs the rows in view and one
  more. Nothing to do for it; `onReady` comes again.

```tsx
const ask = async (step: number) => {
  const text = `About step ${step}: `
  if (iii.env.catalog >= 9 && (await iii.chat.open(session, { text }))) return
  await iii.clipboard.writeText(text)
  iii.ui.toast('Copied for the chat')
}
```

### Messages of the Chat (catalogue 10)

A worker can draw what the Chat shows where one of its functions ran, in place
of the row of the call. It hangs on the call, not on the agent: it is there
with every harness, also when an agent runs `iii call <fn>` in its shell, and
no agent has to learn it.

```tsx
import { Band, Button, Column, defineApp, defineMessage, Icon, iii, Image, Row, Text, useMessage } from '@iii-dev/native-ui'

const report = defineMessage({
  id: 'report',                                    // ^[a-z][a-z0-9-]{0,31}$
  of: ['reports::render'],                         // 1–32 functions of this worker, each in one message only
  reads: ['reports::cover'],                       // what the view calls or shows before anybody touches it
  when: 'done',                                    // the default; 'started' draws it from a call's first moment
  catalog: 10,                                     // what this view needs, when the pages need a newer one
  params: ({ input, output }) => {                 // a call → what the view needs of it; null leaves it out
    const made = output as { id?: string; pages?: number } | null
    return made?.id ? { id: made.id, name: String(input.name), pages: made.pages ?? 0 } : null
  },
  text: (all) => (all.length === 1 ? `Made ${all[0].name}` : `Made ${all.length} reports`),
  view: () => {
    const m = useMessage<typeof report>()
    const first = () => m.items()[0]
    return (
      <Column gap={0}>
        <Image file={{ fn: 'reports::cover', payload: { id: first().id } }} aspect={1.6} fit="cover" />
        <Band padding={16}>
          <Row gap={12} align="center">
            <Icon name="file-text" />
            <Text role="strong" weight={1}>{first().name}</Text>
            <Button kind="primary" onPress={() => iii.openUrl(`iii://reports/${first().id}`)}>Open</Button>
          </Row>
        </Band>
      </Column>
    )
  },
})

defineApp({ messages: [report], pages: { root: Root } })
```

- **One answer, one message.** All the calls of its functions that the agent
  made in one answer are one message, where the first of them was. `params`
  runs on each, in order, and `items()` has what it made of them: the ones that
  came out the same are there once, and what stays keeps its object, so a
  `For` draws only what is new. To keep the last of each thing, use
  `lastPerKey(items, (i) => i.id)`. A call that failed is never given, and one
  that `params` left out isn't in the message: their rows stay beside it.
- **`params({ fn, input, output, state })`** runs in the worker's VM. A string
  longer than `limits.maxMessageValueChars` (8,192) is cut there, so the bytes
  of a file never come; `output` is null while the call runs, and when the app
  has no whole answer. Answer plain JSON, and expect any field to be missing:
  an agent asks what it likes, and an old conversation has old answers.
- **`text(items)`** is the message in words, at most
  `limits.maxMessageTextChars` (500): what is found, copied and read aloud, and
  what is shown when the view can't be: it threw, the worker left the engine.
  Without words the plain rows of the calls come back, as when `params` makes
  nothing of any of them.
- **`view`** gives what is inside the frame. The host draws the frame, 16 dp
  corners that cut the body and the card's colour under it, and nothing else:
  the padding is yours. A message is 300 to 660 dp wide and as tall as its
  body, up to `limits.maxMessageHeight` (480), where it is cut: end a longer
  one in a button that opens the rest. On Android the limit grows with the
  person's letters, up to twice (960). Nothing in it scrolls. It takes another
  height at once when it is given other calls, else at most once a second, and
  never under a finger, so animate nothing that moves the conversation.
- **`useMessage()`** gives `inst`, `message` (the id), `session`, `items()` and
  `width()`. For a view that a widget has too, `useSurface()` gives `{ place,
  width(), session? }`, with `place` `'message'`, `'context'` or `'dashboard'`.
- **`catalog`** is the lowest catalogue the view needs, 10 or more; without it, the one `defineApp` says. Give it when
  the pages need a newer one than the message does: an app that can't draw the pages then still has the message. Such an
  app may have no page to open: ask `iii.env.catalog` before `iii.nav.push`, and use `iii.openUrl` else.
- **`Band`** is a Column in the worker's own colour, with that colour's ink on it: text, icons and buttons need nothing
  said. The colour is the bright one the worker has in the dark theme, and its ink black, in the light theme too; only
  a worker whose mark has no colour gets the theme's own ink. A `primary` Button in it is filled with the ink, its
  words white on black, never the worker's colour; the others are a wash of the ink. `tone="muted"` is read on every
  colour, `faint` isn't: keep it for signs. One Band in another is a shade deeper. Give the reader one, at the foot.
- **`Head`** is the first line of a message that is about a thing with a name: the worker's glyph on its tile, a title
  (the worker's name without one), the `code` the thing has there (`ACME-23`), a link with `onPress`, and room for one
  small control. It brings its own height and padding.
- **`Places`** is one thing in the place it is in, out of a few, as a ticket in its column: `titles`, `at`, and as
  children what stands there, on a sheet of the worker's colour. `onSelect(index)` makes the other places buttons;
  move `at` when the worker's answer came, and the sheet goes there.
- **`Crew`** is an i for each thing, done, going on or to come: the checks of a pull request with their names
  (`items`), or the runs of a day over a line with its hours (`axis`).
- **A `Video` plays in a message**, and one without a `poster` shows its key frame nearest to 1 s: once the message
  has been on screen for a moment, the app reads the file up to there and its index, `limits.maxCoverBytes` (6 MiB) at
  most, and keeps the frame. When none comes there is a dark box with the file's type, `MP4`. Give `seconds` and `poster` when the
  worker has them: then nothing is read before the play button. A file larger than `limits.maxFileBytes` (100 MiB) can't
  play here: show its name and a way to open it.
- **It shows what the call said, and nothing more.** A conversation may be read by more people than the worker's own
  page, so what a message draws, says and copies comes from the input and the output that `params` was given. `reads`
  is for that same object as it is now (the checks of the pull request that was made), not for more about it, its
  neighbours or its owner. What a call was told to keep out of a conversation isn't in its answer either: never go and
  fetch it.
- **By itself it changes nothing.** A message starts because somebody reads a
  conversation, maybe an old one, so nobody has pressed anything. What the view
  calls and shows by itself is named in `reads`; the rest waits for a touch, and
  one counts for 5 s:

  ```tsx
  reads: ['reports::get', 'reports::cover'],       // what it calls and shows by itself; these only read
  ```

  Name only functions that change nothing, and start no work: the app takes your
  word for it. The function of an `Image`'s or a `FileFace`'s `file`, a
  `Compare`'s two, a `Markdown`'s pictures or a `Video`'s `src` is one of them, since the app calls
  it as it draws: left out, the picture fails with `forbidden` (the test host
  reports a violation). The play button is a touch.
  - **A file is judged by its message.** The app knows which message a piece is
    in: it counts what that message declares, and a touch on it, whatever else of
    the worker's is open.
  - **A call is judged by the worker.** There is one script for all the views of a
    worker, and a request doesn't say which of them asked. So `iii.call` has the
    `reads` of all its messages, a touch on one of them lets it call the rest, and
    while a page or a widget of the worker's is open nothing waits. Don't count
    on that: a view that calls what it doesn't name in `reads` fails as soon as it is
    alone.
  - **A page saves as somebody writes, not only as it closes.** Once a message of the
    worker's was drawn, what a page calls in `onCleanup` goes out only if somebody
    touched it, or wrote in it, in the 5 s before it closed.
  - `iii.clipboard.writeText` waits for a touch as a call does.
  - A `RemoteScreen` isn't drawn in a message.
- **What it may ask** is what a widget may (below), and one thing more: a link.
  Within 5 s of a touch on it `iii.openUrl` asks and opens the web, as in a
  page, and `iii.openUrl('iii://<ns>/…')`, an address of the worker's own, opens
  where the iii app shows it, without a question (from a widget too). It answers
  false where there is no place for it. `iii.nav.push` opens a page of the
  worker's.
- **It lives while it is seen.** At most four are live in a conversation; the
  others are their last picture, and the VM stops 30 s after the last one left
  the screen. Keep nothing in it that isn't in the calls or in `iii.storage`.
  The picture stays in the conversation: a text that a person asked to see for a
  moment, an e-mail address behind a button, has other words for it there,
  `<Text text={address} still="Hidden" />`.
- **The declarations** go in `ready.messages`, and the build writes them next
  to the bundle (`dist/native.messages.json`) for the worker's descriptor
  (`NativeUi::messages`). A worker may have messages and no page anybody opens:
  leave `.app(…)` out there. An iii app of an older catalogue shows the rows of
  the calls as ever.
- **A worker whose UI takes the place of something built in** (Storage's, one
  day) says so in its descriptor: `v: 2` and `replaces: 'storage'`. An iii app
  that can't draw that UI yet has its messages and keeps what it has built in,
  without a second Storage beside it; one from before catalogue 10 refuses
  `v: 2` whole and stays as it was.

### Catalogue 11: the person's own photos and files

10 is the messages a worker draws in the Chat (above). An iii app says a number
only when it draws everything up to it, on that platform: 11 is these files and
those messages.

For an app of any catalogue too: ask `iii.env.catalog >= 11`. The person
chooses in the system's own way, the script hears names, types and sizes, and
each file goes to a function of the worker in pieces. **The script never gets
the bytes**, nor a path. The rules every host follows are in `catalog.json`:
`media.files`, `media.pieces`, `filesPick`, `filesSend` and `filesDrop`.

```tsx
const attach = async () => {
  const { files, refused } = await iii.files.pick({
    accept: ['image/*', '.pdf'],                 // types, kinds and endings; missing: any file
    max: 10,                                     // 1 by default, at most 20
    maxBytes: 25 * 1024 * 1024,                  // each; 100 MiB by default and at most
    preview: true,                               // a small picture of each picture, for an Image's src
  })
  if (refused.length) iii.ui.toast(refused.map(({ name, why }) => `${name}: ${WHY[why]}`).join('\n'), 'error')
  setChosen((all) => [...all, ...files])         // { id, name, mime, size, width?, height?, preview? }
}

const send = (file: PickedFile) =>
  file.sendTo<{ path: string }>(
    {
      fn: 'notes::file::add',
      args: { upload, name: '$name', mime: '$mime', size: '$size', data: '$data', offset: '$offset', more: '$more' },
    },
    { onProgress: (part) => setPart(file.id, part) },   // 0 to 1, about once a second
  )                                                     // what the function answered to the last piece

<Show when={iii.env.catalog >= 11}>
  <IconButton icon="paperclip" label="Attach" onPress={() => void attach().catch(explain)} />
</Show>
```

- **`pick`** opens the app's own sheet on a phone or a tablet (Photos, Camera and
  Files, as they fit `accept`) and the system's dialog on a computer. It needs a
  touch of the last 5 s on a page, by the rule of `iii.mic.start`, and uses it
  up: call it in the handler of the press. Nothing chosen is no error: both
  lists are empty. It fails with `forbidden` (no touch, or a widget), `busy` (the
  person is choosing already), `quota` (the app keeps 40 files or 1 GiB of this
  worker: send or drop some), `invalid` (an `accept` it can't read) and, in an
  older iii app, `unsupported`, at once and with nothing asked.
- **`refused`** says of each file that was chosen and can't be taken why:
  `too_many`, `type`, `too_big` or `unreadable` (a folder too). Tell the person.
- **In `args`**, a string equal to one of these becomes its value, typed, at any
  depth: `$data` (the piece, base64 of at most 768 KiB; once, or `sendTo` is
  `invalid`), `$offset` (where it begins), `$more` (pieces follow), `$last`,
  `$name`, `$mime`, `$size`, and a picture's `$width` and `$height`, which drop
  their key for another file.
- **`sendTo`** waits up to 15 s for a connection that is away, and goes on by
  itself after `connection_lost`, `timeout` or `not_connected`: 1, 2 and 4 s
  later, three times in a row at most. Then it
  rejects with why, and the next `sendTo` goes on from the last piece known to
  be there, so "Try again" is the same call; with another `fn` or other `args`
  it begins again. Any other error, the function's own
  too, comes at once. It goes on when the person leaves the page. After it ended
  well, and after `drop`, it is `invalid`.
- **A piece may come twice** (Pitfalls, below): the function looks at `$offset`
  and takes once what it has.
- **`drop()`** each file you won't send, also while it is being sent (`sendTo`
  is then `cancelled`): the app keeps them until then.
- An iPhone's HEIC photo comes as a JPEG; what is taken from Files is never
  changed. A photo without a name gets one: `Photo 2026-12-30 at 14.05.09.jpg`,
  the next one of the same moment `… (2).jpg`. Names from the device may repeat:
  don't keep files by name.
- A name is a stranger's text for whoever reads it later: draw it in a `Text`,
  and never build a path or a command of it.

The code for this is in a bundle only when the app writes `files` and `pick`
somewhere (Build, below).

### Catalogue 12: what files look like, one of them whole, and a wall of them

- **`FileFace`** is what a file looks like, small: its picture, the first page of a PDF, the bars of a table, the
  strips of a palette, the wave of a sound, its first words. The app reads the file (`file`, as in an `Image`) and
  draws it, in colours that are the same in both themes; the script gives the `name`, the `mime` and the `size` it
  knows. It never spins: until something is read, and when nothing can be, the ending and the name stand there. It
  fills the box it is in, so that has a height. One node a file, and no byte of it in the script. A file whose name
  says that it may hold keys (`.env`, `id_rsa`, `credentials.json`: `face.secretNames`) is never read, whatever the
  script calls it.
  `pictures` are lighter copies of a picture or a frame of a film, `over` the words over one that stands for more.
- **`FileView`** is one file, whole, in the app's own viewer: the pages of a PDF, a text with its colours, a table,
  JSON, Markdown, the names in a ZIP, each with its find. For a file; a text that your script made is a `CodeView` or
  a `Markdown`, a picture an `Image`, a recording a `Video`.

  ```tsx
  <FileView weight={1} name={f.name} mime={f.type} size={f.size}
    file={{ fn: 'reports::read', payload: { path: f.path, etag: f.etag }, key: f.etag }}
    more={{ before: i > 0, after: i < files.length - 1 }} onStep={(by) => go(i + by)}
    none={<EmptyState title="No preview" />}
  />
  ```

  **Say which version of the file it is.** `key` is its etag, or its size and the time it was last written together:
  the app keeps what it read by it, and a name alone would show yesterday's file. Give the version to the function in
  `payload` too where it takes one, so that a file somebody writes meanwhile isn't mixed with it. Without a `key` it
  is read each time it is opened.
  One reads on a page: a second one is the file's icon and name. `rest` is for one beside a list, where the arrow
  keys pass over many files: it reads nothing until they stop. What is in the file never reaches your script, nor
  what the person looked for in it: it hears of a step and of a failure (`onError`, the codes of an `Image`).
- **`Mosaic`** is pieces of different sizes that touch, as many as a List holds. The items are a `createList`'s, and
  a rule says how large the first pieces are and the rows after them; the app places them, moves them and finds the
  next one an arrow takes. One file more is one item sent, and another width sends nothing.

  ```tsx
  <Mosaic source={files} wide={WIDE} narrow={NARROW} lead={lead()}
    arrived={{ one: '1 new file', many: '{n} new files' }}
    onSelect={(key) => setLead(key)} onOpen={(key) => open(key)}
    piece={(row) => <FileFace name={row.name} size={row.size} file={row.file} />}
    label={(row) => <Band ground="black" alignSelf="start" padding={[10, 14, 10, 14]}><Text text={row.name} /></Band>}
  />
  ```

  A press on a piece that isn't the first is `onSelect`: set `lead` to its key and it goes to the first place. Without
  `onSelect` every press is `onOpen`. `label` stands on the first piece always, on another under the pointer or with
  the focus; `actions` are the first one's buttons, on a wide Mosaic. What comes while the person is further down
  waits behind a small button that says how many (`arrived`): nothing moves away under them.
- **`Band ground="black"`** is near-black with light ink in both themes, for words over a picture; with
  `alignSelf="start"` it is as wide as its words.
- **`Page.titleEnd`** is a place right after the title, for what chooses between two ways to see the page. The title
  stays the page's own, for a screen reader, the tab and the way back.
- **`filesTo`**, on any node, is where files dropped on it go: an address of the worker's own that the app itself can
  send files to. Today that is a folder of Storage's (`iii://storage/<bucket>/<folder>/`), a bucket, or `iii://storage/`,
  where the app asks which bucket. The app outlines the place, says where the files go, asks what has to be asked, sends
  them and goes on when the page closes. The script hears nothing of it: it says where a place leads when it draws it.

  ```tsx
  const to = `iii://storage/${bucket}/${folder}`
  <List filesTo={to} … templates={[(row) => <ListRow title={row.name} filesTo={row.to} />]} />
  <Button visible={iii.env.sendsFiles} onPress={() => iii.openUrl(`${to}?upload=files`)}>Bring a file</Button>
  ```

  `iii.env.sendsFiles` is true where the app can do that, which is on a computer. `?upload=files` and `?upload=folder`
  let the person choose instead of dropping.

  **Why only Storage's addresses.** What takes the files is the upload that the iii app has for Storage: whole folders,
  files over 100 MB, a question for each name that is there, and it goes on after the page is closed. A request of a
  script's does none of the four, so the node only says where. An address of any other worker's takes nothing, and
  `iii.env.sendsFiles` is `false` for that worker, so its button isn't shown. **Any other worker has `iii.files`**
  (catalogue 11, above): the person chooses, and `sendTo` sends each file to a function of the worker's. To have
  `filesTo` too, a worker would have to tell the app which of its functions say whether a name is there and take a
  folder's files in pieces; there is no declaration for that yet.

### Catalogue 13: where a message is written

`MessageField` is a text that grows with its words, and in which a mark, a name
or a piece of code looks as it will once it is sent. It is the words alone: no
box, no ground, no line under it. What one sees around it is a `Card`. The rules
every host follows are `field` in `catalog.json`.

```tsx
const [text, setText] = createSignal<string | MessageText>('')
const [caret, setCaret] = createSignal<TextRange>([0, 0])
const words = () => { const now = text(); return typeof now === 'string' ? now : now.text }
const write = (next: Required<MessageText>) => { setText(next); setCaret(next.caret) }
const take = (name: string) => write(replaceRange(words(), asked()!.range, `@${name} `))

<Card kind="raised">
  <MessageField
    a11yLabel="Message to General"
    placeholder="Write a message"
    padding={[14, 18, 8, 18]}
    value={text()}
    look={lookOf(words())}                       // [{ from: 0, to: 4, as: 'name' }, …]
    keys={asked() ? ['arrowup', 'arrowdown', 'enter', 'tab', 'escape'] : null}
    takesFiles={{ max: 10, preview: true }}
    onChange={(next, at) => { setText(next); setCaret(at) }}
    onKey={(key) => walk(key)}
    onSubmit={(sent) => { send(sent); write({ text: '', caret: [0, 0] }) }}
    onFiles={(files, refused) => attach(files, refused)}
  />
  <Row padding={[2, 10, 10, 10]}>…<IconButton icon="arrow-up" label="Send" onPress={() => send(words())} /></Row>
</Card>
```

- **The text and the caret belong to the host**, as a `TextField`'s text does.
  `onChange(text, [from, to])` tells each edit, and a caret that moved alone,
  with the text it had. A place is counted as `text.length` counts.
- **`value` is a write**: a string, which leaves the caret at its end, or
  `{ text, caret }`. The host puts in only what is new in it, so one undo takes
  it back. `replaceRange(text, range, by)` makes one with the caret after `by`:
  that is how `@bi` in the middle of a sentence becomes `@Bia `. **A write is
  never told back**, so keep its caret yourself, as `write` does above. One that
  has the text the field has already moves nothing.
- **`look`** says how stretches of the text you know look: `mark` (the signs, as
  `**`), `strong`, `em`, `strike`, `code`, `link`, `name`, `quote`. They may lie
  over each other; at most 500. No host reads the text to find them. Until the
  next ones come it moves the ones it has with what is typed, and one that comes
  for an older text is dropped: work them out from the text, in the same tick.
- **`keys`** are the script's while it names them, each as `onKey(key)`; the rest
  of the time they are the field's. Give them only while a list is open, or
  `['arrowup']` while the field is empty.
- **Enter submits, Shift and Enter is a new line** on a keyboard with keys. On
  one drawn on the screen Return is always a new line, so have a button too.
  `onSubmit(text)` comes for an empty text as well (there may be files), and
  empties nothing. Where nothing hears it, Enter is a new line.
- **`takesFiles`**, `true` or what `iii.files.pick` takes, has files that are
  pasted, or dropped on the field or on its `Card`, come as
  `onFiles(files, refused)`: the same files, the same limits (but `max` is 20
  when it is missing), the same `sendTo` and `drop()`. No touch is asked for. A
  clipboard with words and a picture is its words.
- It is one line of 24 at rest and grows to `maxLines` (8, at most 40), then
  scrolls. A `height` or a `weight` wins.
- A press on a button of the page leaves it its focus and what is selected in it,
  so a button can put `**` around the words. `iii.ui.focus` and `autofocus` work
  as on a `TextField`. Nothing it says is a touch for `iii.mic` or `iii.files`.

An app that runs on older ones asks `drawsCatalog(13)` and has a `TextField`
there: a `MessageField` would be a neutral box. What the catalogue gave older
pieces needs no asking where it only looks better:

- **`Text.fontWeight`** `regular`, `medium` or `semibold` in place of the role's
  (`weight` is a share of the room, as on every piece), and `Text.size` from 10.
- **`Badge.solid`** and **`Avatar.solid`**: filled with the whole hue, under what
  is written in #0A0A0A in both themes. A Badge needs a `hue` for it.
- **`Chip.count`**: a number after the text, as a reaction has.
- **`Markdown.size`** (12 to 20): the running text's, with headings, code and
  tables in its measure. **`Markdown.names`**: links whose address begins so are
  drawn as a field's `name`: `names="person:"` for `[@Bia](person:42)`.
- **`ListRow.compact`**: 36 tall on a wide window (48 with a subtitle), 8 from the
  sides with round corners; in a narrow one it is as ever, a finger needs it.
  **`ListRow.titleWeight`**: `semibold` for what is new.
- **`Card.kind`**: `quiet` (no edge, a soft fill: something quoted), `raised`
  (over the page, with a shadow and no padding of its own: around a field, or a
  list over one) and `plain` (nothing to see but a ground under the pointer: a
  message that is held for its menu, a row of your own that is pressed).
  **`Card.flush`**: no padding, and a picture in it is cut by its corners.
- **`List.anchor="bottom"`**: a few items stand at its bottom, over the field of a
  conversation that has just begun, in every iii app (Android's always did so).
- **`ListDetail.listWidth`**: how wide the list is beside the detail, 200 to 480.
- **`divider`** on an action of `iii.ui.actionMenu`: a line before it, between two
  groups, where the menu has lines. Without an anchor the menu of a computer opens
  where the pointer is.
- **`Page.onPress`**: the title and its subtitle are a button.
- **`Box.above`**: what lies over the page on top of the Box, and moves nothing: the
  names that complete a word over the field, a panel over its button. It is as wide
  as the Box, or as its child says; never taller than the room over the Box, so
  have a `Scroll` in a long one. It has no ground of its own: put a raised `Card`
  in it. `onDismiss` is a press outside, Escape or Back: take it out then.
- **`Box.hover`**: buttons at the Box's end while a pointer is over it. A finger has
  none, so the same things are in a long press. In a List's template too.

  ```tsx
  <Box above={<Card kind="raised" width={392} visible={open()}>…</Card>} onDismiss={() => setOpen(false)}>
    <IconButton icon="plus" label="Add" onPress={() => setOpen(true)} />
  </Box>
  // In a row of a List:
  <Card kind="plain" onLongPress={(m) => menu(m)}>
    <Box hover={<Card kind="raised"><IconButton icon="reply" label="Reply" onPress={(m) => reply(m)} /></Card>}>…</Box>
  </Card>
  ```

- **`Band.fill`**: `#RRGGBB`, a colour of your own, the same in both themes. What is
  in it is black or white, whichever is read better: text, icons and buttons need
  no tone. For corners put it in a `Card flush`.
- Five icons, which the build doesn't tell an app that declares less:
  `folder-search`, `message-square-quote`, `message-square-text`, `smile`,
  `square-pen`.

The rules themselves, in plain JS: `@iii-dev/native-ui/field` (where a run goes
when the text changes, what a key does, how tall it is) and
`@iii-dev/native-ui/layer` (where what a Box has over the page lies, the ink on
a colour). An app needs none of them.

### Home widgets (catalogue 4)

A widget is a small view of the worker on the iii app's Home, next to its
pages, in a cell of one of four sizes: S (1 × 1), M (2 × 1), L (2 × 2) and
XL (4 × 2, only where Home has four columns or more; elsewhere the host
draws it as L). Declare each one with `defineWidget` and list them in
`defineApp({ widgets })` (at most `limits.maxWidgetsPerApp`, 24; the id is
the key, `^[a-z][a-z0-9-]{0,31}$`). Its view renders one `Widget`, as a
page renders one `Page`:

```tsx
import { defineApp, defineWidget, For, param, Stat, useWidget, Widget } from '@iii-dev/native-ui'

const machine = defineWidget({
  title: 'Machine',            // 1–40, the gallery's and the header's
  icon: 'cpu',                 // one of catalog.json icons
  blurb: 'CPU, memory and temperature',
  sizes: ['S', 'M', 'L', 'XL'],
  size: 'M',                   // the one it is added at (default M, or its first size)
  params: {
    metrics: param.many(['cpu', 'ram', 'temp'], { label: 'Metrics', default: ['cpu', 'ram'], min: 1, max: { S: 1, M: 2, L: 3 } }),
    window: param.one(['1m', '15m', '1h'], { label: 'History', default: '15m' }),
    host: param.from('system::hosts', { label: 'Machine' }),
  },
  view: () => {
    const w = useWidget<typeof machine>()
    return (
      <Widget subtitle={w.params().window} badge="24%" tone="default" open="root">
        <For each={w.params().metrics.slice(0, w.max('metrics'))}>{(m) => <Stat label={m} value="24" unit="%" />}</For>
      </Widget>
    )
  },
})

defineApp({ catalog: 3, pages: { root: Root }, widgets: { machine } })
```

- **`Widget`** (tag 42) is the root: the host draws the frame, the header
  (the declaration's icon, then `title`, by default the declaration's,
  `subtitle` and `badge`) and the tap, which opens `open` (default `root`)
  with `openParams` on the worker's app. `tone` colours the badge, and the
  frame too when it is `attention` or `danger`. The children are the body:
  it fills the rest of the cell and never scrolls (a `Scroll` there is a
  plain column, cut). A view whose root is not a `Widget` gets a warning.
- **`List` with `fit`** (prop 24) is for that body: the host draws the
  rows that fit in the List's box, then one "+N more" line. Outside a
  Widget it is ignored.
- **`useWidget()`** gives `inst`, `widget` (the id), `size()`, `box()` (the
  body's box under the header, `{ w, h }` in dp), `params()` and `max(key)` (a `many`
  parameter's limit at the current size; a size it doesn't list takes the
  next smaller one's). A new cell (`surface`) or new parameters (`params`)
  come in place: the signals change, nothing remounts.
- **Parameters** are the widget's form on Home, drawn by the host from the
  declaration (at most `limits.maxWidgetParams`, 12):
  `param.one(options, …)`, `param.many(options, { min, max })` (ordered;
  `max` a number or one per size), `param.toggle`, `param.text({
  maxChars, placeholder })`, `param.number({ min, max, step, unit })` and
  `param.from(fn, { multi })`, whose options the host fetches, when the
  form opens, from `fn` (a function of the app's own namespace) answering
  `{ options: [{ value, label, detail? }] }`. Options are strings or `{
  value, label, icon? }` (at most `limits.maxWidgetParamOptions`, 64).
  Every kind takes `label`, `default`, `when: { key: value }` (shown
  only while that parameter is shown and is the value, or a `many` holds
  it) and `sizes` (shown only while the widget is, or is being set, at one
  of them: some of the widget's `sizes`, in S M L XL order; the build
  refuses any other list). Both must hold. A hidden parameter keeps its
  value, and `params()` still has it:

  ```tsx
  layout: param.one(['tiles', 'chart'], { label: 'Layout', sizes: ['L', 'XL'] }),
  focus: param.one(['cpu', 'gpu'], { label: 'Chart of', when: { layout: 'chart' } }), // hides at S and M too
  ```

  `params()` always has every key, filled in from the defaults; values the
  declaration doesn't allow are dropped.
- **A widget asks nothing.** Home draws no dialog, so `iii.ui.confirm`,
  `actionMenu` and `prompt`, `iii.openUrl`, `iii.share` and `iii.saveFile`
  from a widget are `forbidden` at once, in every catalogue: a question that
  waited would come up later, over the app's page. The request doesn't say
  what asked, so it is a widget's when no page of the app is open; with one
  left open behind Home the question waits for it. Open a page that asks
  (the Widget's `open`, or `iii.nav.push` in an app of catalogue 6), or ask
  on the button itself: the first press turns its text into the question, the
  second says yes, and it goes back by itself after a few seconds. Only
  `iii.mic.start` may lead to a question from a widget: the app's own about
  the microphone, a dialog over whatever is on screen.
- **Several of one.** Home can hold the same widget more than once with
  other parameters: each is its own mount, with its own instance.
- **The declarations** go in `ready.widgets` (absent when there are none),
  and the build writes them next to the bundle
  (`dist/native.widgets.json` beside `dist/native.js`) for the worker's
  descriptor (`NativeUi::widgets`), so Home lists them before the app
  runs. The smoke run mounts every widget at its default size; an invalid
  declaration fails the build.
- A widget needs a catalogue 4 host (`init.features` has `widget.v1`); a
  host of catalogue 3 shows the app's pages and no widgets.

The example with every parameter kind and testTags for a host's tests:
`examples/widgets` (`pnpm -F @iii-dev/native-ui build:widgets`).

### Widgets of the Context (catalogue 10)

The Context is the pane beside a conversation. A widget there shows what a
worker knows about that conversation: the project it works on, the order it is
packing. The worker is asked for each conversation, and one that knows nothing
isn't there. No agent has to learn anything for it.

```tsx
import { Band, Blocks, defineApp, defineWidget, iii, Text, useWidget, Widget } from '@iii-dev/native-ui'

interface Order {
  id: string
  name: string
  packed: number
  all: number
}

const order = defineWidget({
  title: 'The order',
  icon: 'box',
  places: ['context'],                             // the default is ['dashboard']; ['dashboard', 'context'] is both
  context: {
    of: 'shop::sessions::order',                   // { session_id } → null, or { params, line, quiet?, pip? }
    on: 'shop::sessions::on-order-changed',        // optional: its event { session_id } asks `of` again
    pip: true,                                     // optional: `of` may answer a pip
    reads: ['shop::orders::get'],                  // optional: what the view calls by itself; these only read
  },
  text: (o: Order) => `${o.name}, ${o.packed} of ${o.all} packed`,
  view: () => {
    const w = useWidget<typeof order>()
    const o = w.known                              // the `params` of the answer, a signal
    return (
      <Widget>
        <Band padding={16} gap={12}>
          <Text role="strong">{o().name}</Text>
          <Band padding={12} onPress={() => iii.openUrl(`iii://shop/${o().id}`)}>
            <Text>Open the order</Text>
          </Band>
        </Band>
      </Widget>
    )
  },
})

defineApp({ pages: { root: Root }, widgets: { order } })
```

- **`context.of`** is a function of the worker, called with `{ session_id }`
  when somebody opens the Context, and again after an event of `context.on`, at
  most once in 2 s for a conversation. It answers `null` when the worker knows
  nothing of it, and else:

  ```ts
  {
    params: { … },             // all that the view draws from; at most limits.maxContextBytes (32 KiB)
    line: 'Mugs, 13 of 22',    // the widget in one line, at most 120 characters
    quiet: true,               // optional: nothing new. Only the line shows, after the worker's name:
                               // "Shop has nothing new since 14:02", so write "has nothing new since 14:02"
    pip: { done: 13, all: 22, text: '13 of 22 packed' },  // optional: the squares in the header of the
                               // conversation while the Context is closed, for the first widget that has one;
                               // `text` has the room of `line`
  }
  ```

  Answer in 2 s and from what is at hand: later, or with an error, the worker is
  left out as if it knew nothing. Give the view all it needs, so that it is
  there at once and calls nothing.
- **`context.on`** is a function that others observe, whose event
  `{ session_id }` says which conversation may have another answer; without one
  it says it of all. Emit it only while somebody observes it.
- **`text(known)`** is the widget in words, for a screen reader and where the
  view can't be drawn: it threw, or the worker left.
- **`Widget`** is the root here too, but the frame says whose it is: the
  worker's tile and name, the `badge`, and a button to open, fold, move or take
  out the widget. `title`, `subtitle` and `tone` aren't drawn. The body begins
  under that header with no padding of its own, and a body that is one `Band`
  takes the header into its colour.
- **Its size** is the pane's width, 280 to 480 dp (`w.box().w`), and its body's
  height up to `w.box().h`: `limits.maxContextHeight` (420), and on Android that
  times the size of the person's letters, up to twice (840). Nothing in it
  scrolls or is typed in, and another height is taken at most once a second.
- **Three of a worker at most** (`limits.maxContextWidgets`); the build refuses a
  fourth. Until the person opens or folds them, only the first with something to
  tell stands open, and the others are their one line.
- **`places: ['context']` alone** has no `sizes`, `size` or `params`: those are
  the Dashboard's. An iii app of an older catalogue leaves such a widget out.
  With both places write `sizes` as ever: `useWidget()` has `place`, and
  `known()` is `{}` on the Dashboard, where nobody asked about a conversation.
- **By itself it changes nothing**, as a message, and by the same rule (above):
  what it calls and shows by itself is in its `context.reads`, the rest waits for
  a touch, and a `RemoteScreen` isn't drawn. After a touch it may do what a
  message may.
  - **A file is judged by the widget.** Its own `reads` and a touch on it count,
    not those of a message in the same conversation, also when the two have one
    id.
  - **A call is judged by the worker.** The script doesn't say which view asked,
    so a touch on a message of the worker's lets the widget call for those 5 s as
    well, and a touch on the widget lets the message.
- **In a test**, `h.mountContext('order', known, { w, session })` mounts it with
  the `params` of an answer; `h.setKnown(inst, known)` is another answer,
  `h.resizeContext(inst, w)` another width, and `h.contextShows(inst)` says
  whether its view or its words are there.
- **Two things made for it.** `<Blocks size="stack" columns={3} items={…} />`
  is a pile of squares filled from the bottom, where one that gets done falls
  into its place. A `Band` with `onPress` is one button, a strip at the foot
  that opens something.

### TextField: the text belongs to the host

`TextField` is uncontrolled (design §5.6): each edit of the person reaches
`onChange(text)`; `value` is only a write, sent with the count of edits the
field has seen, and the host drops it when the person typed again
meanwhile (and never writes during IME composition). Keep `value` in a
signal that `onChange` updates; writing back the text the host already has
sends nothing (it would move the cursor).

```tsx
const [url, setUrl] = createSignal('')
<TextField value={url()} keyboard="url" imeAction="go" onChange={setUrl} onSubmit={(text) => go(text)} />
```

### Lists: templates and data on the host

A `List` has no node per item. Its items live on the host
(`listSplice`), and up to four templates describe a row, with props bound
to item fields:

```tsx
interface Tab { key: string; kind: 0 | 1; title: string; url?: string }
const tabs = createList<Tab>({ key: 'key', kind: 'kind' })

<List
  source={tabs}
  templates={[
    (row) => (
      <ListRow title={row.title} subtitle={row.url} subtitleMono
        onPress={(item: Tab) => select(item.key)}
        trailing={<IconButton icon="x" label="Close tab" onPress={(item: Tab) => close(item.key)} />} />
    ),
    (row) => <Text role="micro" text={row.title} />,
  ]}
  empty={<EmptyState title="No tabs" />}
/>
```

- A template runs **once**; `row.title` is `{"$item": "title"}` on the wire
  (nested paths work: `row.meta.host`). The host does not format anything:
  compute the strings a row shows into the item. A bound field holds what
  the prop takes (a string for `text`, a boolean for `visible`); the harness
  fails an item whose bound field has the wrong type.
- An enum prop bound to a field (`hue={row.hue}`, `tone={row.tone}`) takes
  the enum's name in the item, as a plain prop does: the host reads an
  index, so the SDK sends the index (an unknown name as null, the default,
  with a warning). Your items keep the names; the harness's `items()` shows
  what the host got. Don't bind the same field to a text prop too.
- Handlers inside a template get the item first (found by the key of the
  host's `itemEvent`). Argument-less handlers are typed `(item?: any)`;
  inside a template, annotate the item (`(item: Tab) => …`). A handler
  whose event has arguments (a Markdown's `onLink`, a Switch's `onChange`)
  is typed for those arguments only; wrap it in `itemHandler` to take the
  item first, typed:
  `<Markdown dense text={row.body} onLink={itemHandler((c: Comment, href: string) => open(c, href))} />`.
  The harness fires it with `itemEmit(list, key, node, 'link', [href])`.
- `createList({ key, kind?, items? })`: `items()` (reactive), `set(all)`
  (only what changed travels: the changed positions when keys keep their
  order, else one splice between the common head and tail; an item that is
  the same object as before is skipped without a comparison, so keep the
  unchanged ones when you can), `splice`,
  `update(key, patch)`, `remove(key)`, `get(key)`. Treat items as immutable
  JSON; change them through the source.
- Keys must be unique: the host logs a duplicate (and suffixes it), the
  harness fails on it, and `set` warns once. When worker data may repeat a
  key, `lastPerKey(items, 'key')` keeps the last entry of each key, where it
  last appears.
- `TextField`, `MessageField`, `List`, `RemoteScreen` and `Sheet` cannot sit in a template:
  the host draws a neutral placeholder there. Neither the SDK nor the
  harness checks it.

### The capability object

Everything outside the tree goes through `iii` (design §4.2), as a request
the host checks:

| | |
|---|---|
| `iii.app` | `{ key: 'worker:<ns>', ns }` |
| `iii.call(fn, payload?, { timeoutMs? })` | A function of the app's own namespace (`<ns>::…`; never `iii::…` or `engine::…`). Any other is refused here, before it reaches the host, with `IiiError` `forbidden`; the host checks again. `timeoutMs` defaults to 30 000, at most 120 000. |
| `iii.on(functionId, { args?, filters? }, handler)` | Observes a function of the app's namespace (`<ns>::…`, `kanban::on-change`) and runs `handler` with each event, the function's output; another throws `forbidden` at once (never `iii::…` or `engine::…`). `args` go to a function that takes them (its worker's README lists them); `filters` select calls (`{ 'input.session_id': { $eq: id } }`). Returns an unsubscribe function with a `ready` promise that resolves when the observer is active: observe first, read initial state after `ready`. |
| `iii.nav` | `push`, `pop`, `replace`, `popToRoot` over the pages of `defineApp`. A page keeps its place (Pitfalls, below). From a widget, `push` opens the app with the page on top (catalogue 6), within 5 s of a touch on a widget; else `forbidden`. |
| `iii.env`, `iii.onEnv` | `windowClass` (`compact`/`wide`, the 720 dp cut), `posture`, `platform`, `visible`, `theme` (`dark` on every host for now: the colours follow the app's look by themselves), `locale`, `online`, `timeZone` (catalogue 5: the device's IANA name; `UTC` on an older host), `width` and `height` (catalogue 5: the box the app's pages are drawn in, in dp, for a layout the 720 dp cut doesn't settle; 0 on an older host), `hinge` (catalogue 7: where the screen bends; `null` on an older host), `sendsFiles` (catalogue 12: the app sends files itself, `filesTo`; `false` on a phone and an older host); `catalog` (the catalogue the iii app draws, sent by every one; 1 as the bundle loads; it never changes, so `onEnv` doesn't tell of it), `draws` (catalogue 13: those after it that the app draws already, while one between is missing; `drawsCatalog(n)` looks at both); reactive in Solid scopes. Use `visible` to stop work nobody sees. |
| `iii.ui` | `toast`, `actionMenu` (an action sheet on the phone, an NSMenu on the Mac; resolves with the index, or -1 when it was dismissed or, from the iii app that draws catalogue 6 on, went with its page), `confirm`, `prompt`, `focus`. The three questions, `openUrl`, `share` and `saveFile` take no press and no key until half a second has gone by with none (Pitfalls, below). From a widget the three questions are `forbidden` (Home widgets, above). |
| `iii.clipboard`, `iii.openUrl`, `iii.share`, `iii.saveFile` | `clipboard.writeText(text)`, and `writeFile(file, 'image' \| 'text')` (catalogue 7) for one the worker has, within 60 s of a touch. `openUrl` always asks the person, with the address in view, and takes only http, https and mailto (another scheme rejects here with `forbidden`); `share` and `saveFile` take up to 25 MiB, or a `file` of the worker's up to 100 MiB (catalogue 7), within 60 s of a touch too; with nothing to share or save, `invalid`. From a widget the three are `forbidden`, and `writeFile` too (Home widgets, above). |
| `iii.chat` | Catalogue 6. `start(text)`: a new conversation with `text` in its field, 1 to 32 000 characters, in which the forms named above stay words; `open(session, { text? })`: one that exists, with `text` in its field (catalogue 9; `unsupported` in an older app). Resolve true when the Chat opened, which a Sheet of the app's never holds. From a widget: as `iii.nav.push`. |
| `iii.mic` | Catalogue 6. `start({ seconds?, chunkMs?, to? })` → `{ rate, sendTo(to), stop(), done }`: a recording whose sound goes to a function of the app's namespace (above). One touch of the person starts one. The app asks them the first time. |
| `iii.files` | Catalogue 11. `pick({ accept?, max?, maxBytes?, preview? })` → `{ files, refused }`: what the person chose, each `{ id, name, mime, size, width?, height?, preview?, sendTo(to, { onProgress? }), drop() }` (above). `sendTo` has the app send it in pieces to a function of the app's namespace. One touch of the person opens one; `unsupported` in an older app, `forbidden` from a widget. |
| `iii.storage` | `get`, `set`, `remove`, `keys`: key/value on the device per (environment, worker); keys up to 128 characters, values up to 64 KiB of JSON, 256 KiB in all (`quota`). |
| `iii.reportError(err, { fatal? })` | Not fatal: the log. Fatal: the app's failure screen with Restart. |

A failed request rejects with `IiiError` (`code` is one of the catalogue's
`errorCodes` or the engine's own code).

### Hooks

- `useCall(fn, payload?, { enabled?, timeoutMs? })`: returns
  `[resource, { refetch, mutate }]`, a Solid resource that calls again when
  `payload()` changes; `payload()` returning `undefined` means "do not call
  now"; without `payload` it calls once.
- `useObserve(functionId, source, handler, { enabled? })`: observes while
  the scope lives and `enabled()` holds; `source()` returns
  `{ args?, filters? }`, and `null` disposes the observer.
- `useEnv()`, `useNav()`, `usePage()`.

The usual Solid primitives (`createSignal`, `createMemo`, `createEffect`,
`createSelector`, `Show`, `For`, `Index`, `Match`, `onMount`, `onCleanup`,
…), its types (`Accessor`, `Setter`, `Signal`, `Component`,
`ParentComponent`, `ParentProps`, `Resource`, `JSX`, …) and the store
(`createStore`, `produce`, `reconcile`) are re-exported from the bundle's one
copy of solid-js. `Switch` is the toggle component; Solid's control-flow
`Switch` comes from `solid-js`.

JSX is typed for the VM: the package declares the `Node` that Solid's
`JSX.Element` refers to (without the DOM it would be `any`), so a plain
object is not an element and `<Show when={tab()}>{(t) => …}</Show>` gets a
typed `t`.

### What the VM has

ECMAScript itself, `console`, `setTimeout`/`setInterval`/`clear*`,
`queueMicrotask` and `performance.now()`. No DOM, `fetch`, `URL`,
`TextEncoder`, `atob`/`btoa`, `Intl`, `eval` or `new Function`.
`parseUrl(url)` stands in for `URL`. The package's types declare exactly
these globals (with `tsconfig.app.json`, which loads no DOM).

### Pitfalls

What has broken apps on a device, and passes a quick test unless you look
for it:

- **No regex from user text in the VM.** A pattern a person typed (a log
  filter) can backtrack catastrophically; the script then passes the
  250 ms step deadline and the whole app stops with "stopped responding".
  Filter in the script with a plain substring (`text.toLowerCase().includes(q)`),
  and send a regex only to the worker, which runs it outside the VM.
- **Check worker data entry by entry.** A list from the worker can hold one
  bad entry (a missing field, a number where a string was due): skip that
  entry, don't throw and lose the whole list. Read fields with type checks,
  never trust the shape.
- **Every call can fail or hang.** Pass `timeoutMs` (or rely on the 30 s
  default; the host enforces it, and so does the test harness), and make
  the UI state behind a call recover when it rejects: a "loading" flag, a
  disabled button, a spinner must clear in a `finally`, or the screen stays
  stuck after one hung call.
- **Gate what reaches navigation-like calls.** Anything the person types or
  the worker sends that ends up opening something (a URL to navigate, a
  path, a command) passes one gate function first; the browser's `webUrl`
  (`browser/native-ui/src/address.ts`) lets only well-formed http(s) URLs
  through, so `javascript:`, `data:`, `file:` and the like never reach the
  worker. `iii.openUrl` already allows only http, https and mailto.
- **Markdown never opens a link itself.** A tap is `onLink(href)` and
  nothing else; without `onLink`, links do nothing. The href is whatever
  the text wrote (worker data, so `javascript:` too): route your own scheme
  (`kan:KAN-12`) to `iii.nav.push`, and hand the rest to `iii.openUrl`,
  which takes only http, https and mailto and asks the person first.
- **A drop is optimistic; the script must splice.** The host keeps showing
  the item where it was dropped only until the next batch that changes
  either List, or for 1 s; then the lists show what the script left. Splice
  both lists in `onDrop` itself (one `batch`), then call the worker, and on
  a failure put the item back and toast. A handler that only calls the
  worker makes the card jump back and forth.
- **Lanes leaves the layout to the host.** Don't pick columns or pages from
  `iii.env.windowClass`, and don't build your own tab strip: the host
  decides from its own width (a ListDetail's list column is narrower than
  the window) and `laneWidth`. In columns `onSelect` does not come; keep
  `selected` for the lane you want in view (the card you opened).

- **Give bytes to the app, not to the script.** A screenshot read with
  `iii.call` and put in `src` passes through the VM as text and is capped at
  512 KiB; `file` is fetched by the app, up to 8 MiB, and kept for some
  days when it has a `key`.
- **The same `region` or `at` again needs its event and its own signal.**
  Without `onRegion` (`onTime`) the SDK doesn't know that the person moved
  it, and a plain signal set to what it holds says nothing: use
  `createSignal(null, { equals: false })` (above).
- **A finger can let go before `iii.mic.start` answers.** Keep the promise,
  and stop when it resolves (above); a flag set after `await` misses it.
- **Start a recording in the handler of the press, never later.** One touch
  starts one recording, typing is no touch, and the app's Stop, or a change of
  page, takes the touch back. A `start` in an effect, after a submit, when
  another recording ends or as a pushed page opens is `forbidden`: push the
  page first and have the person press there, or start and then push. The
  harness refuses them as a device does (Test harness, below).
- **A piece of a file may come twice.** When the engine goes away as a piece is on
  its way, nobody knows whether it arrived, and `sendTo` begins again from the
  last one it is sure of: pieces that came may all come again. The function of
  the worker writes a piece at its `$offset`, or passes over one that ends
  within what it has, and answers the same to both. One that only
  adds what comes to the end makes a file that is too long. The harness does it
  too: `host.files.fail('connection_lost', { arrives: true })`.
- **A question doesn't take the tap that is on its way.** `confirm`, `prompt`,
  `actionMenu`, `openUrl`, `share`, `saveFile` (which asks on a computer only)
  and the microphone's question listen once 500 ms have gone by with no press
  and no key, and are dimmed until then. This begins with the iii app that
  draws catalogue 6, for a worker's app of any catalogue; one before it takes
  the tap. One asked with the app's own Sheet open comes over the Sheet, which
  is as it was once it is answered: don't close the Sheet to ask. Nothing to
  do for it in the script; but don't put one question right after another for
  the same finger, and give no time limit to an answer.
- **A page keeps its place: don't move it yourself.** Left for another tab or
  under a page it pushed, it comes back with every `Scroll`, `List` and
  `DataGrid` where it was, with what the script changed meanwhile. A script
  that goes to the top when `iii.env.visible` turns true, or keeps scroll
  positions of its own, works against it. What the script closed while the
  page stayed (a detail, a Sheet) opens at its start. It is so from the iii
  app that draws catalogue 6 on, for a worker's app of any catalogue.
- **Never write a time of day in the script.** `new Date(at).getHours()`
  is the zone of whatever runs the VM (on the iPhone, not the phone), and
  there is no `Intl`. Send the instant (`Timestamp.at`, `ListRow.time`,
  `Countdown.until`, `Timeline`'s marks) and let the host write it; for a
  day's start or a schedule in words, ask the worker, with
  `iii.env.timeZone`.
- **A `weight` needs an end.** In a Column inside a vertical `Scroll` (or a
  Row inside a sideways one) there is no space left to share: a weight
  there is no weight, and the child keeps its own size. Give the stack a
  height, or let the child be its own size.
- **A Row with `align="stretch"` needs a height.** With none of its own (a
  `height`, a `weight` in a Column, a stretching Row around it) it takes all
  the height there is on a phone, and what comes after it has none left; on a
  desktop and in the browser preview it is as tall as its tallest child (the
  preview says so in its log). Give it one, or leave `align` out. A Column
  does the same with the width, and stretches unless told otherwise: in a Row
  give it a `width` or a `weight`, or another `align`.
- **Two texts side by side: weight the one that may give way.** The host
  has no rule of its own for which text is cut.
- **Pass `Chart.unit` bare** (`s`, `ms`, `%`): the host puts the space
  before a unit that starts with a letter (5.86 s) and none before `%`.

## Build

```js
import { buildNativeUi } from '@iii-dev/native-ui/build'

await buildNativeUi({ entry: 'src/app.tsx', outfile: 'dist/native.js', ns: 'browser', watch: process.argv.includes('--watch') })
```

Options: `entry`, `outfile`, `ns` (required; it must match
`^[a-z0-9][a-z0-9_-]{0,63}$`, exported as `NS_PATTERN`), `minify` (default
`true`), `smoke` (default `true`), `failBytes` (the size the build fails
above; default `limits.bundleFailBytes`), `dropTestTags`, `shortChildren`,
`dropUnusedTypes`, `shareStrings` and `dropFiles` (default `false`), `watch`
(default `false`), `log` (default `console`).
esbuild bundles to one IIFE (ES2020, platform neutral, `browser` and
`production` conditions); `.tsx`/`.jsx` go through `babel-preset-solid`
in universal mode against `@iii-dev/native-ui/renderer` and
`@babel/preset-typescript`. `ns` is compiled in, so `iii.call` knows the
namespace before the host's `init`. Then:

- **size**: a warning above 128 KiB, an error above 256 KiB
  (`limits.bundleWarnBytes`, `limits.bundleFailBytes`). An app that is
  really bigger passes its own `failBytes`, at most the 1 MiB the iii app
  takes (`limits.maxBundleBytes`), and each build says how far over the
  usual limit it is. A bigger bundle takes longer to evaluate on a phone
  each time the app opens: first look for what is there twice.
  `dropTestTags: true` leaves out the `testTag` of what only shows something
  (a Text, a Row; never of what has an `on…`, scrolls or is typed in): build
  the bundle your tests run on without it. `dropTestTags: ['Small']` also
  takes it off your own `Small`, which only hands it on to a Text. `shortChildren: true` writes
  what JSX hands a component in fewer bytes, about 14 for its children and 7
  for each other prop read by a getter. They are the same getters, defined
  as the component is made: drawing takes a few percent longer, and
  `Object.keys(props)` gives the plain ones first. Beside a spread they stay
  as they are, since the order says which one wins. A choice between two
  values written out (`wide() ? 16 : 8`) loses the memo Solid puts around its
  condition, and letters outside ASCII are written as themselves: the bundle
  is UTF-8 then, and its `size` and `hash` are of its bytes, as always.
  With either, the bundle doesn't carry the catalogue's icon names (3.5 KiB
  in an app with widgets): the smoke run looks at each widget's icon, and
  the build fails on a name that isn't there, where the app would only log
  a warning as it starts. `dropUnusedTypes: true` leaves out the
  catalogue's tables of the components that aren't in the bundle, 3 KiB in
  an app with most of them and 11 in one with four: what the app's code can come to is in it (JSX, a map of
  components, `import * as Ui`), and a component that is made by its name
  alone (`createElement('Video')`, `<video>`) fails the build with that name,
  since its page would. `shareStrings: true` writes a string that is there
  many times (`"center"`) once and reads it by a short name, where that
  saves 100 bytes or more in all: 15 KiB of an app of 640, which compiles 2
  to 3 % slower the first time a version is opened, and evaluates and draws
  as before. Keys, directives, templates and regular expressions stay. The
  build fails if the bundle doesn't read the same, node by node, with its
  strings back, and where it has a direct `eval` or a `with`. Code that reads
  a function's own text (`f.toString()`) finds other text there, and the
  build can't see that: don't use the option with it. By itself, with no
  option, the build leaves the code of `iii.files` (0.9 KiB) out of an app that
  has neither both words, `files` and `pick`, nor `takesFiles` in its code or in
  a package it uses.
  One that puts those names together as it runs would find no `iii.files`.
  An app that has both words for something else says so with
  `dropFiles: true`, and the build fails if it has `iii.files`,
  `files.pick` or `takesFiles` in it all the same;
- **smoke run** in the test harness: the bundle evaluates without a DOM,
  sends `ready` with a `root` page within the load budget, and mounts
  `root` without an error;
- the file is written only then, atomically, so the worker's hot-reload
  poller never serves a broken or half-written bundle.

When the app declares widgets, the declarations are written next to the
bundle (`<outfile without .js>.widgets.json`: `dist/native.widgets.json`),
and the file is removed when it declares none.

It resolves with `{ outfile, bytes, sha256, warnings, ready, widgets,
widgetsFile }`. With
`watch: true` it resolves with `{ stop() }` instead, rebuilds on every
change and logs each result; a failed rebuild leaves the last good bundle in
place. The same module exports `checkBundle(source, { ns, smoke, failBytes })` (the
size and smoke checks on a bundle you already have) and `nativeUiPlugin()`
(the esbuild plugin, for a build of your own; all of `iii` is in it).

## Test harness

```ts
import { createTestHost } from '@iii-dev/native-ui/testing'

const host = await createTestHost({
  bundle: readFileSync('dist/native.js', 'utf8'),
  ns: 'browser',
  calls: { 'browser::sessions::list': () => ({ sessions: [] }) },
})
await host.mount('root')
await host.press('new-tab')            // a testTag, a node id or { type, ...props }
await host.type('address', 'example.com')
await host.itemPress('tabs', 's1')
await host.emitObserved('browser::on-session-started', { session_id: 's1' })
await host.tick(150)                   // the fake clock: timers and microtasks
expect(host.tree()).toMatchInlineSnapshot()
```

Options, with their defaults: `bundle` (required), `ns` (`demo`), `appKey`
(`worker:<ns>`), `catalog` (the catalogue the host renders, `init.catalog`:
the SDK's, 6; a bundle whose `ready` needs more fails to load with
`VmFailure` kind `catalog`, as the app shows "Needs a newer iii app"),
`host` and `engine` (what `init` says: `android 0.1.0`,
`quickjs-emscripten 0.31.0`), `env` (merged over `DEFAULT_ENV`; `width` and
`height` only when given, else the app reads 0), `calls`,
`ui` (the dialogs' answers; without one, `actionMenu` −1, `confirm` false,
`prompt` null, `openUrl` true, `chat` true, `mic` true), `storage`, `now` (the fake clock's start,
0; given, `Date` in the VM tells the fake clock too, so `Date.now()`, a
`Countdown` and `tick` agree; not given, `Date` is the machine's),
`rawRequests`, `ids` (seeds the SDK's node, request and subscription
counters), `strict` (true), `autoInit` (send `init` with the first action,
true), `memoryLimit` (64 MiB), `stackSize` (1 MiB), `stepBudgetMs` (250),
`loadBudgetMs` (2000), `maxMessageBytes` (8 MiB), `log` (every console line).
The two deadlines are wall time, like the device's; without the options, the
catalogue's values are multiplied by `III_NATIVE_UI_BUDGET_SCALE` (1 when unset;
CI sets 4, since a shared runner is several times slower and noisier).
A `call` whose function is not in `calls` answers `function_not_found`; a
`calls` handler that throws answers its `code` (throw a `HostError(code,
message)`), or `invocation_failed`. Like the device host, a call that has
not answered when the fake clock passes its `timeoutMs` (default
`limits.callTimeoutMsDefault`, 30 000; at most 120 000) fails with
`{code: "timeout", message: "The engine didn't answer in time"}`, and a
later answer is dropped: a handler returning a promise that never settles
plus `tick(30_000)` is how a test shows the UI recovering from a hung call.

The bundle runs in `quickjs-emscripten` with the device VM's globals (timers
on a fake clock, `console`, `performance.now`, no `eval`), its heap cap and
per-step deadline, turn by turn like the app's loop (deliver, timers,
microtasks). The fake host keeps the tree, answers requests (`calls`, `ui`
answers, `storage`), keeps the observers and the deck, and checks the
protocol on every message: creates before use, inserts of detached nodes,
indexes in range, no node left detached at the end of a batch, bindings only
in templates, prop values of their catalogue type (and bound item fields
too), messages within `limits.maxMessageBytes`. Its policy is the host's:
calls and observers of `<ns>::…` functions. Any violation or uncaught VM error fails the
action (`strict: false` to only record them). Like the device, a step
that passes its deadline fails with `watchdog` even when the interrupt
landed in a promise job (QuickJS turns it into a rejection there), and
running out of memory in a timer or a microtask fails with `memory`. `rawRequests: true` exposes a
test-only `__iiiui_request(method, args)` in the VM that skips the SDK's own
checks, to show what the host answers to a request the SDK would refuse.

API: `mount` (resolves with the page instance), `unmount`, `back`, `tick`,
`settle`, `deliver`, `respond`, `fail`, `env`, `emitObserved` (a call of
the function with that output: resolves with how many of its observers got
it; their args and filters are recorded, not evaluated), `press`,
`longPress`, `emit`, `type`,
`typeWhileBusy`, `submit`, `toggle`, `select`, `link`, `drop`,
`slide`, `pick`, `edit`, `sort`, `filter`, `open`, `hold`, `shortcut`,
`region`, `check`, `checkAll`, `time`, `speak`, `endRecording`, `readFile`,
`itemPress`, `itemLongPress`, `itemEmit`, `find`, `findAll`, `prop`,
`items`, `keys`, `lanes`, `tree`, `memory`, `dispose`; for widgets,
`mountWidget(id, params?, surface?)` (resolves with the instance; the
surface defaults to `{ size: 'M', w: 358, h: 120 }`), `resizeWidget(inst,
surface)`, `setWidgetParams(inst, params)`, `unmountWidget(inst)` and
`widgetForm(id, size, params?)` (the keys of the parameters the host's form
shows at that size with those values, by `sizes` and `when`); and
the records `messages`, `ops`, `toVm`, `transcript`,
`requests`, `pending`, `logs`, `errors`, `exceptions`, `violations`,
`toasts`, `menus`, `dialogs`, `clipboard`, `shared`, `saved`, `opened`,
`focusRequests`, `chats`, `recordings`, `subscriptions`, `storage`, `deck`, `droppedWrites`; the
state `ready` (the bundle's `ready` info), `roots`, `failed` (a `VmFailure`'s
kind and message once the VM stopped: `watchdog`, `memory`, `reported`,
`load`, `protocol`, `catalog`), `envState`, `clock`, `initInfo()`.

The catalogue 2 and 3 events, as the device host sends them:

```ts
await host.link('description', 'kan:KAN-12')      // a Markdown: link [href]; the href must be in its text
await host.select('board', 2)                      // a Lanes (or a Segmented): shown at once, then select [index]
await host.drop('lane-doing', 'KAN-3', 0, 'lane-todo') // drop [key, index, source] on the target List
await host.drop('lane-todo', 'KAN-1', 2)           // a reorder: the source defaults to the target
await host.itemLongPress('lane-todo', 'KAN-1')     // a lifted card released without moving
host.keys('lane-doing')                            // ['KAN-3', …]: the List's keys, in order
host.items('lane-doing')                           // its items as the host holds them (enum fields as indexes)
host.lanes('board')                                // { titles, counts, selected, lanes: NodeView[] }
await host.toggle('todo')                          // a Switch or a Checkbox (indeterminate turns checked)
await host.select('chart', 3)                      // a Chart's or a Stat's point, a Steps' step: select [index]
await host.select('code', 42)                      // a CodeView's line, numbered from startLine
await host.select('voice', 0.5)                    // a Waveform's fraction
await host.emit('log', 'startReached')             // a List anchored at the bottom asks for older items
```

The catalogue 5 events:

```ts
await host.select('day', 'backup', 'backup-0')     // a Timeline: select [track, mark]; no mark = null
await host.select('week', 2, 8)                    // a HeatGrid's cell: select [row, column]
await host.select('today', 'backup@900')           // the id of a Dial's mark, a Sentence's gap, a Treemap's tile, a Flow's node, a DataGrid's row
await host.slide('share', [40, 55])                // a Slider or a Dial moved through these: change each, commit at the end
await host.pick('time', '10:30')                   // a TimePicker: change [value]
await host.edit('draft', ['items', 0, 'qty'], 4)   // an editable ValueView: shown at once, then edit [path, value]
await host.sort('orders', 'total')                 // a DataGrid's header; needs env.windowClass 'wide'
await host.filter('orders', 'status', 'paid')      // a part of a column's summary; wide too
await host.open('space', 'orders')                 // a Treemap's tile: open [id]
await host.tick(60_000)                            // a Countdown that passes zero sends end, once
```

Each one fails when the person could not do it (a disabled Slider, a time
out of `min`..`max`, a gap that isn't there). A DataGrid's `items()` are its
rows as the host has them, `{ key, cells }`. In `prop()` and `tree()`, the
values of ValueView and Diff come in a list of one (`[null]` is the JSON
null, `undefined` is not set), as they travel.

The catalogue 6 ones:

```ts
await host.press('shot', 0.25, 0.8)                // an Image: press [x, y]; its middle when not said. It needs a picture
await host.region('shot', [0.25, 0.25, 0.5, 0.5])  // the person enlarged it: region [x, y, w, h]
await host.select('pictures', 2)                   // a Scroll with snap came to rest at a child
await host.open('body', 'shots/after.png')         // a picture of a Markdown's images: open [address]
await host.link('report', 'https://acme.test/482') // a link of an HtmlView's page; it must be in its html
await host.time('recording', 2.5)                  // a Video got there, playing (false: still)
await host.check('letters', 'm3', { shift: true }) // a DataGrid's box: shown at once, then check [keys]
await host.checkAll('letters')                     // the header's; needs env.windowClass 'wide'
await host.hold('talk', ['start', 'out', 'cancel'])  // a held button, in an order a finger can make
await host.shortcut('mod+enter')                   // on the Page on screen that has the keys
const { bytes, mime } = await host.readFile('shot') // its file through calls, each answer checked
```

In an app of catalogue 6 the harness throws where a host would send nothing:
a press of a control that is off (`enabled`, `loading`), hidden (`visible`, its
own or of what holds it) or held, of an Image without a picture, a shortcut under a Sheet, a hold that ends twice. For what
was on its way when the control went off there is `host.emit(target,
'press')`. A held button that goes gets its `cancel` from the SDK, which takes
back the touch of its start as any `cancel` does, and
`host.env({ visible: false })` cancels a hold as leaving the app does. In a
List's row `host.itemEmit('jobs', 'j1', 'talk', 'hold', ['start'])` throws at
the same things, a phase a call.

The catalogue 7 ones:

```ts
await host.press('canvas', 'cart', 0.25, 0.8)      // a Canvas: a board and where on it (its middle when not said)
await host.press('canvas', null, 1200, -40)        // beside the boards: a place in the world
await host.longPress('canvas', 'cart')             // the same three
await host.select('canvas', 'cart')                // a board's title, or a label
await host.arrow('canvas', 'right')                // an arrow key: the board it took, or null
await host.open('canvas', 'n1')                    // a pin
await host.play('canvas', 'cart')                  // the arrow in a playable board's title: play [board]
await host.region('canvas', [900, 300, 480, 360, 1.5]) // it came to rest there: region [x, y, w, h, zoom]
await host.pageSays('canvas', 'ready')             // the page that plays, or an HtmlView's: ready, or error and why
await host.link('canvas', 'pay.html')              // a link in it
await host.escape('canvas')                        // dismiss, of a page that plays or of mode point: the script stops it
await host.resize('page', 820)                     // an HtmlView's handle let go: frame, then end; the size it took
await host.pageSays('page', 'frame', 390, 844, 0.86) // the size its page is drawn at
```

They throw where a host would send nothing: at a board that has no place or
that another one covers there, where a page plays (a tap on it is the
page's), at a pin of a board that is gone, on a Canvas in a widget or a
List's row. The harness draws nothing and has no sizes, so it moves no camera
and says no `region` and no `frame` by itself; what a screen that works with
the camera needs to know, `@iii-dev/native-ui/surface` works out (`goTo`,
`regionOf`).

A file that goes out is fetched through `calls`, each answer checked as
`readFile` does, and the request fails with the code a device gives:
`too_big`, `unsupported`, `bad_answer`, or the function's own. What got there
is in `clipboardFiles` (`{ file, as, mime, size, bytes }`; a text is in
`clipboard` too), `shared` and `saved`. All three need a touch on a page in the
last 60 s, and catalogue 7 in the host and in the app (`unsupported`). A newer
copy makes the older one `cancelled`; a page that goes while its `share` waits
for the file does that too.

The catalogue 8 ones:

```ts
await host.select('ring', 'signed')                // a Ring's arc, or null: its middle
await host.select('tickets', 'KAN-58')             // a block of a Blocks that has an id
await host.select('time', 'wh', 'signed', 'KAN-58') // a track with spans: the span or the mark, then the block: select [track, span, item]
await host.step('pace', 'agents', 1)               // the plus of a Sentence's slot (-1: the minus): change [slot, by]
host.tiles('pulse', 390)                           // a Tiles in 390 dp: the tiles drawn there, in order, each { id, x, y, w, h, node }
host.tiles('pulse', 1320, { heights: { you: 220 }, height: 900 })
```

A step throws at the slot's `min` and `max`. `tiles` says which layout holds
and what is in view at a width, which is what a test of a page wants to know;
heights are 0 but where you say them, since the harness has no sizes. What the
Tab key goes through is that order too. `lanes()` says which are `folded`.

The catalogue 9 one:

```ts
await host.drag('live', 'up')                      // a finger scrolls the page of a RemoteScreen: drag [way]
```

The catalogue 12 ones, a Mosaic's and a FileView's:

```ts
await host.select('wall', 'kyoto.png')             // a press on a piece that isn't the first: select [key]
await host.emit('wall', 'open', ['kyoto.png'])     // on the first, or Enter on any: open [key]
await host.itemPress('wall', 'kyoto.png', 'open')  // a button of `actions`, which only the first piece has
await host.emit('report', 'step', [1])             // the right arrow, or a swipe: step [by]
```

`@iii-dev/native-ui/mosaic` works out where a rule puts the pieces (`placesOf`, `wrongRule`), and
`@iii-dev/native-ui/face` what a FileFace makes of a file (`kindOf`, `faceOf`).

The catalogue 10 ones, for messages of the Chat:

```ts
const m = await host.mountMessage('report', [      // the calls of one answer; { w: 300 } for a narrow one
  { fn: 'reports::render', input: { name: 'May' }, output: { id: 'r1', pages: 4 } },
])
host.messageShows(m)                               // { shows: 'view' | 'text' | 'rows', text, left: [2] }
await host.setMessageCalls(m, [ … ])               // the answer went on
await host.resizeMessage(m, 300)
await host.unmountMessage(m)
```

An app that asks `iii.env.catalog` is tested on both sides of it:
`createTestHost({ bundle, catalog: 8 })` is an older iii app.

The catalogue 11 ones, for `iii.files`:

```ts
host.files.next([                                  // what the next pick chooses, held to the same rules as on a device
  { name: 'beach.jpg', size: 2_000_000, width: 4032, height: 3024, preview },   // its size alone, or
  { name: 'notes.txt', bytes: 'hello' },                                        // what is in it
  { name: 'old.pdf', unreadable: true },           // refused: unreadable
])
await host.press('attach')                         // a pick needs a touch, as a recording
host.files.kept                                    // what the app keeps: { id, name, mime, size, sent, … }
host.files.pace = 400                              // each piece takes 400 ms of the fake clock (0: all of it goes at once)
await host.press('send')
await host.tick(1200)                              // three pieces went to calls['notes::file::add'], onProgress ran once
host.files.fail('connection_lost', { arrives: true })   // the next piece gets there and its answer is lost: it comes twice
host.files.fail('timeout', { offset: 786_432, times: 4 })   // the one at an offset, until sendTo gives up
host.files.change(1)                               // file 1 changed since: unreadable
```

A pick that no `next` was said for chooses nothing. `next` takes a Promise too:
the person is choosing until it resolves, another pick is `busy`, and when the
page goes before, nothing was chosen.

`iii.chat` answers what `ui.chat(args)` says and is recorded in `chats`.
From a widget it, `iii.nav.push` and `iii.mic.start` are `forbidden` until a
touch of the last 5 s; what asks the person something (`confirm`,
`actionMenu`, `prompt`, `openUrl`, `share`, `saveFile`, `iii.files.pick`) always
is while no page is open, as on Home. The harness knows which pages are open, not which
are on screen: with a page open, `iii.nav.push` and `iii.chat` pass there
without a touch, and a device whose page was left behind Home refuses them.
Test a widget with no page open.

The harness counts touches as the app does (`iii.mic`, above): with
`iii.mic.start` after a submit, in a page just pushed, twice from one press or
more than 5 s after it, a test sees the `forbidden` a device gives, and in a
widget the same goes for `iii.chat` and `iii.nav.push`, which the release of a
hold lets through as well. `host.press`, `hold`, `toggle` and the like are the
person's touch, and so are a `ui.confirm` that says yes, a `ui.actionMenu`
that takes an item and a `ui.toast` that says true. `host.type`, `submit`,
`edit`, a `select` of `Lanes` or a `Scroll`, a `region`, `escape` and a timer
aren't; a handle let go (`resize`, its `end`) is.
`host.endRecording()` is the app's own Stop: no touch before it starts another
recording.

`iii.mic.start` asks `ui.mic(args)` until it says yes, which the host
remembers (false: `denied`; throw `new HostError('unsupported', …)` for no
microphone). As on a device, the question ends a hold with `cancel`: the first
hold only asks, the second records. A test about something else starts with
the yes given, `createTestHost({ micAllowed: true })`. The recording runs on
the fake clock:

```ts
await host.hold('talk', 'start')                   // the question: the handler gets start, then cancel
await host.hold('talk', 'start')
await host.speak(1200)                             // sound for 1.2 s; tick records silence
await host.hold('talk', 'release')
host.recordings.at(-1).chunks                      // [{ seq, ms, last, args }], as calls got them
await host.endRecording('interrupted')             // it ends from outside: a call, the app's own Stop
```

A toast with an action waits for `ui.toast(args)` (default: `false`, the
toast went away); `host.toasts` records it with its `action`.

`drop` checks what the host guarantees: both Lists share a `dragGroup`, the
key is in the source, the index is in range (`0..count`, one less for a
reorder), and the target subscribed `onDrop`. Like the device, the lists
then show what the script left. The module also
exports `HostError`, `VmFailure`, `DEFAULT_ENV`, `createDecoder`,
`decodeMessage` (a json-v0 message of either direction as named entries, for assertions) and `HostTree`.
Types: `src/testing/index.d.mts`.

The catalogue 13 ones, for a `MessageField`:

```ts
const field = host.field('write')                  // what a person does in it, by the rules of the hosts
await field.type('hi @bi')                         // at the caret, over what is selected
await field.edit('hi @bi there', [6, 6])           // or the whole text, and where the caret is then
await field.select(3)                              // the caret, or a stretch: select(0, 2)
await field.key('arrowdown')                       // 'key': the script had it; 'send', 'line', 'none' or 'system'
await field.key('enter', { shift: true })          // 'line'; { screen: true } is Return on a phone's own keyboard
await field.compose('に')                          // a word that is being composed: writes are dropped
await field.composed('日')                         // what it came to
await field.paste({ files: [{ name: 'plan.pdf', size: 2000 }] })   // 'files', 'text' or 'none'
await field.drop({ files: [{ name: 'film.mp4', size: 3e8 }] })
field.text; field.caret; field.look                // what the host has: [{ from, to, as }]
field.size(3)                                      // { height, scrolls } for so many lines, without the padding
host.droppedLooks                                  // looks for an older text, as droppedWrites
```

`host.type`, `typeWhileBusy` and `submit` work on it too. `field.key('enter')`
gives `'key'` while `keys` has it, which is how a test shows that a list takes
Enter and nothing is sent.

## Conformance files

`conformance/*.json` are flows the harness produced from
`conformance/apps/*.tsx`, for the hosts to replay in their own unit tests.
A flow has `name`, `description`, `catalog` (the catalogue its bundle
declares), `encoding` (`json-v0`), `app`,
`ns`; `toVm` and `fromVm` hold the exact json-v0 messages of each
direction, `order` interleaves them, `tree` is the host's tree of every card
at the end, `host` what else the host did (`droppedWrites`, `droppedLooks`, `toasts`,
`menus`, `errors`), and `designExamples` the design strings it produced.
Every string of design §5.7 comes out of a flow byte for byte;
`conformance/design-examples.json` lists them (`id`, `dir`, `message`,
`decoded`, `flow`). Those flows run on a catalogue 1 host (their `init`
says `"catalog":1`, as the design writes it); the later flows run on the
SDK's (their `init` says its version, 13, and the `timeZone`). `widget` replays a
widget's mount with a surface, a `surface` and a `params`.

The ide repo copies these files into
`android/app/src/test/resources/workerui/conformance/`, replays each flow
through the Android host, and turns every `fromVm` into the binary form the
device's VM writes (`bin/*.bin`, written by `native/iiiui/test`'s
`iiiui_test --convert`): a change here is a change there, in the same
piece of work (`ide/native/README.md` › Conformance fixtures).

| File | Flow |
|---|---|
| `counter.json` | §5.7: the counter, init + mount, a press |
| `list.json` | §5.7: a List with a bound ListRow template, an item press, a removal |
| `list-splice.json` | Two templates by `kind`, header/empty/footer slots, four `set` diffs, item presses |
| `text.json` | §5.7: two edits in one turn, the script's normalized write |
| `text-handshake.json` | A write with an old edit count dropped by the host, the person's text winning |
| `requests.json` | §5.7: a call and an observer, their answers, an observed event, a call outside the namespace refused by the host |
| `nav-back.json` | §5.7: push, mount, Back with `{result: null}` |
| `nav-result.json` | A page popping itself with a result |
| `env.json` | §5.7: the window passing 720 dp |
| `action-menu.json` | An anchored action menu and the host's answer |
| `markdown.json` | Catalogue 2: a dense, selectable Markdown; two link taps (an app link, a web link) |
| `lanes-select.json` | Catalogue 2: a board (ListDetail `listFill` > Lanes > three Lists with `dragGroup`, cards with a bound `hue`); select on two lanes |
| `list-drop.json` | Catalogue 2: a reorder, a drop across lanes, a drop into an empty lane, each spliced by the script |
| `list-fill.json` | Catalogue 2: a card opened (`selected` and `showDetail` in one message), then dismissed |
| `hue.json` | Catalogue 2: Icon, Badge and StatusDot in every hue, a Chip whose hue changes |
| `catalog3.json` | Catalogue 3: every new display and data type; a Checkbox checked, then a step, a chart point, a code line and a waveform seek |
| `toast-action.json` | Catalogue 3: a toast with Undo as a request, answered `{action: true}` |
| `list-anchor.json` | Catalogue 3: a List anchored at the bottom; startReached brings older items in at index 0 |
| `widget.json` | Catalogue 4: a widget declared with a parameter shown only at M and L (`sizes`), mounted in an M cell, resized to S and given new parameters in place |
| `chart-style.json` | Catalogue 4: Stats with `chart` backdrop (area, line, bars) and under, Charts with `curve` straight and smooth; a press swaps them |
| `catalog5-time.json` | Catalogue 5: Countdown, Timeline, Dial, HeatGrid, Sentence, TimePicker and Slider, each used once; a Countdown ends |
| `catalog5-values.json` | Catalogue 5: ValueView read and edited against its base, its Diff, null and not set, a value 40 levels deep |
| `catalog5-grid.json` | Catalogue 5: a DataGrid sorted, filtered, selected, a row changed and one added |
| `catalog5-maps.json` | Catalogue 5: a Treemap selected then opened, a Flow's node selected |
| `catalog5-variants.json` | Catalogue 5: what it added to Chart, Stat, ListRow, Divider and Meter |
| `catalog5-feed.json` | Catalogue 5: Diff, ValueView and Countdown in a List template, with bound values |
| `catalog6-pictures.json` | Catalogue 6: an Image and a RemoteScreen with a region, a pointer and zoom, a Markdown's pictures, an Image in a List template; presses with their place, a file that fails |
| `catalog6-rows.json` | Catalogue 6: a Diff by words, a DataGrid's marks kept through a filter and refused by a script, a Chart's bar ahead picked |
| `catalog6-gestures.json` | Catalogue 6: buttons held, a page's shortcuts, a Scroll that stops at a child |
| `catalog6-media.json` | Catalogue 6: a Video that plays, goes to a moment and stops; an HtmlView's link, ready and error |
| `catalog6-voice.json` | Catalogue 6: a recording denied, then one allowed, sent and stopped; the Chat started and opened |
| `catalog7-surface.json` | Catalogue 7: a Canvas with everything it takes: a tap on a board and beside it, a label, a pin, where it came to rest, the same step asked twice, a page that plays, sends a link and stops, the arrow in a title, a board whose picture arrives |
| `catalog7-pieces.json` | Catalogue 7: Compare in its three modes, once with a part of both, Blocks and Pin; the same bound to the rows of a List; a widget with a Compare and a Blocks |
| `catalog7-page.json` | Catalogue 7: an HtmlView at a width of its own, its handle dragged to a stop, page set and taken away; the hinge of a Fold that opens |
| `catalog7-out.json` | Catalogue 7: files copied (as a picture, as words, one that isn't there, two at once), shared and saved |
| `catalog8-parts.json` | Catalogue 8: a Ring whose arcs are picked, changed and taken away, a Road, a Blocks whose blocks are picked, Meter, HeatGrid and Pin; the same bound to the rows of a List, and in a widget |
| `catalog8-tiles.json` | Catalogue 8: a Tiles with a layout per width and a child that comes later, a Spine, Lanes with marks and a folded one that opens, a Sentence that counts up to its end |
| `catalog8-time.json` | Catalogue 8: a Timeline with spans, one of them of blocks, picked with three arguments; a Chart with its way ahead, a cone, marks and labels, one of its points ahead picked |
| `catalog9-screen.json` | Catalogue 9, in an app that declares 1 and asks: a RemoteScreen with a foot and a mark, a finger that goes up and down, an Image with the mark, a conversation opened with a text |
| `catalog11-files.json` | Catalogue 11, in an app that declares 1 and asks: files chosen and refused, a photo sent in one request and a film in two, a document dropped as it goes, nothing chosen, two picks at once, a file that changed since |
| `catalog13-pieces.json` | Catalogue 13: what the older pieces were given, bound to the items of two Lists: rooms in compact rows, a message in a plain Card held for a menu with a line in it, then in a quiet one, with a button in its Box's `hover` and a Band in a colour of its own; the list's width set and taken away; a panel `above` a Box that comes and is dismissed |
| `catalog13-field.json` | Catalogue 13: a MessageField written in, a name taken from a list with the arrow keys and Tab, a look that came too late, files pasted, sent with Enter; the other pieces with what it gave them |

A `text` entry of a MessageField has the caret, and is replayed by its count: the
one the host has moves the caret, a higher one is an edit to its text. A look the
flow has in `host.droppedLooks` crossed the edit that comes after it, as a write
in `droppedWrites` does: make that edit first.

Eight more files are vectors, for a host's own tests of rules it writes itself:
`vectors/words.json` (`[{ name, before, after, segments, spaceBefore? }]`,
the words of a Diff, `media.words`; `spaceBefore`, which a host may ignore,
says before which segments it draws a space of its own), `vectors/region.json` (`[{ name, box, picture,
region, scale, x, y, view }]`, where a region puts a picture,
`media.region`; compare within 1e-6), `vectors/chat.json` (`[{ name, text,
literal }]`, what goes in the Chat's composer for a stranger's words,
`chatStart`), `vectors/surface.json` (the arithmetic of `surface`: a list
of cases for each of the free area, what is drawn where, `view`, the
person's moves, the box that changes, a view that holds, taps and what they
meet first, the arrows, pictures, the bar, an HtmlView's page and handles, and
a Compare's pictures; compare within 1e-6), `vectors/parts.json` (that of
`parts`: a stretch shared by its parts, Rings from 72 to 290 dp with their
arcs, chips and middle, Roads, the lines and the height of a lane, where a span
and what it is made of go, Tiles at a width; compare within 1e-6 too),
`vectors/screen.json` (a RemoteScreen's catalogue 9, `remoteScreen` and
`media.mark`: a finger's path and the ways it says, how high the foot is, the
row it goes on from, its eight colours and when they are read, a mark's part
and outline, and when one that is scrolled starts and stops),
`vectors/message.json` (that of `message`: which commands of the agent's shell
are a call of this engine, which calls of an answer are one message, when it may
take another height, what waits for a touch, and which words are one line in the
Context) and
`vectors/files.json` (the person's files, `media.files` and `media.pieces`:
what is left of a name, the type, what `accept` takes, the ways a phone offers,
what a pick says of the files chosen, the placeholders filled, where the pieces
of a file begin and how many go in one request), `vectors/layer.json` (`layer`: where what a Box has above it and
at its end lies, and the ink on a colour) and `vectors/field.json` (a
MessageField, `field`: places in a text and between the halves of a pair, what
changed between two texts, where the runs go, which looks are taken, how tall it
is, what a key does, what a clipboard is, a text that is too long, and whole
stories with what is said to the script after each step).
`scripts/gen-vectors.mjs` writes them from its own implementation of the
rules, and its first comment says what each key of them means. Surface's is
[`src/surface.mjs`](src/surface.mjs), plain JS with no dependency, which a
host's author may read or import (`@iii-dev/native-ui/surface`): it answers
what a case that isn't in the file would. Parts' is
[`src/parts.mjs`](src/parts.mjs) (`@iii-dev/native-ui/parts`), in the same way,
message's [`src/messages.mjs`](src/messages.mjs), the files' [`src/files.mjs`](src/files.mjs) and the field's
[`src/field.mjs`](src/field.mjs), whose `Field` is the text, the count, the caret
and the runs in one: the test host and the browser's run it.

## The wire, as this SDK writes it

- VM → host: the SDK hands `__host_send` the **array** of entries (D16): the
  device's VM encodes it as `bin-v1`, the harness as json-v0. A batch the
  host refuses as too large (`RangeError`) is sent in halves; one entry that
  cannot fit is a fatal error.
- One batch per VM turn: the first op of a turn starts a short chain of
  microtasks, so promise continuations of the same turn (a response, then
  the app's `await`) land in the same message.
- Nodes reach the host lazily: a subtree goes out when it is attached to a
  node the host has (or becomes a page root), in one canonical walk
  (`create`, the type's props by tag, the common props by tag, then each
  slot's children, each then `insert`ed). Props at their default are not
  sent. A remove and re-insert in the same slot (how Solid moves some
  nodes) goes out as one `move`.
- At the end of a batch, every node the host has that ended detached gets
  `destroy`, after every other op. A node the app keeps and attaches again
  later goes out again under a new id.
- Host → VM stays json-v0 text into `__vm_receive`.

## Working on the package

```bash
pnpm -F @iii-dev/native-ui test          # vitest: units, catalog, harness, runtime, build, conformance, example
pnpm -F @iii-dev/native-ui typecheck     # the VM code (no DOM, no Node) and the Node code
pnpm -F @iii-dev/native-ui gen           # scripts/gen-catalog.mjs: src/generated/ after a catalog.json change
node packages/native-ui/scripts/gen-conformance.mjs   # after a change that moves bytes on the wire
node packages/native-ui/scripts/gen-vectors.mjs       # after a change of media.words, media.region, media.files, media.pieces, chatStart, surface, parts or field
pnpm -F @iii-dev/native-ui build:example # examples/hello/dist/native.js (also takes --watch)
pnpm -F @iii-dev/native-ui build:catalog2 # examples/catalog2/dist/catalog2.js (build:catalog3, 5, 6, 7 and 8 too)
```

The generators take `--check` (exit 1 when their output is stale), and a
test (`test/catalog.test.ts`, `test/conformance.test.ts`,
`test/vectors.test.ts`) fails when `src/generated/`, `conformance/` or
`vectors/` is stale. The apps of `examples/`
are tested by `test/example.test.ts`. A `catalog.json`
change is orchestrated with the ide copy (`native/catalog/catalog.json`)
and its generated Kotlin. A new catalogue version also lists what it added
in `ADDED` of `scripts/gen-catalog.mjs` (catalog.json keeps no history),
which the generator checks against catalog.json and turns into `SINCE`.

In CI, the `native-ui` job (`.github/workflows/ci.yml`) runs biome, this
package's typecheck and tests, the generators' `--check`, and every
`<worker>/native-ui` app's `typecheck` and `test`, whenever the SDK, an app,
`crates/native-ui/`, the root lockfile or the workspace file changes; and a
change here puts every worker whose app depends on `@iii-dev/native-ui` in
the `rust` matrix (`discover_changed_workers.py`, `BUNDLED_PACKAGES`), so
its embedded bundle is rebuilt and tested. The SOP's §6 has the local
equivalents.
