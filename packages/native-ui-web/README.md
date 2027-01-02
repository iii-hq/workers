# @iii-dev/native-ui-web

A browser host for [native-ui](../native-ui) bundles, and React components for the catalogue's types. It runs the
exact output of `buildNativeUi` in a Web Worker, speaks the host's side of the json-v0 protocol, and draws the tree
in the iii app's look (dark and light). The docs site at `iii.dev/components` uses it for its live examples.

Private to this repository (not published).

## Use

```tsx
import { NativeUiPreview } from '@iii-dev/native-ui-web'
import '@iii-dev/native-ui-web/styles.css'

<NativeUiPreview
  src="/bundles/counter.js"          // or bundle={text}: the output of buildNativeUi
  ns="docs"                           // the namespace it was built with
  calls={{ 'docs::echo': (payload) => payload }}
  observers={{ 'docs::ticks': (emit) => { const t = setInterval(() => emit({ at: Date.now() }), 1000); return () => clearInterval(t) } }}
  style={{ height: 480 }}
/>
```

Without React on the page:

```ts
import { mountNativeUi } from '@iii-dev/native-ui-web'

const app = mountNativeUi(document.getElementById('preview')!, { bundle, ns: 'docs', theme: 'light' })
app.update({ theme: 'dark' })
app.unmount()
```

### `NativeUiPreview` props

| Prop | What it does |
|---|---|
| `bundle` / `src` | The bundle's text, or a URL to fetch it from. |
| `ns` | The namespace the bundle was built with: `iii.call` and `iii.on` reach `<ns>::…` only. |
| `page`, `params` | The first card's page (default `root`) and its params. |
| `env` | Env over the defaults: `platform: 'web'`, the browser's locale, `posture: 'flat'`. `width` and `height` are those of the preview's box, said again as it is resized, unless given here. |
| `theme` | `dark` or `light`. By default the page's: `<html data-theme>`, `class="dark"`, else the system's. |
| `windowClass` | Forces `compact` or `wide`. By default it follows the preview's width (`wide` from 720 px). |
| `calls` | Fake engine functions by id. Return a value or a promise; throw `new HostError(code, message)` to fail. |
| `observers` | Fake observed functions by id: `(emit, { args, filters }) => cleanup`. |
| `storage` | The storage's initial content (kept in memory). |
| `onLog`, `onHost` | The VM's console and the host's notes (a Row that a phone would give all the height, for one); the running `WebHost` (a wire log, a restart). |
| `hostOptions` | Anything else of `WebHostOptions` (a custom `vm`, `watchdogMs`, `openUrl`), and `ownPages`: the HTML pages the app shows are your own ([Files, and the surface](#files-and-the-surface-catalogue-7)). |

The preview fills its box: give it a height. A change of `bundle`, `ns`, `page`, `params` or `storage` restarts the
app; `env`, `theme`, `windowClass`, `calls` and `observers` go to the running one. `hostOptions` is read when the app
starts.

## How it runs a bundle

- **The VM** is a dedicated Web Worker made from blob URLs (no file to serve, any `basePath`). Its bootstrap installs
  the globals a native-ui VM has (`console`, `performance.now`, timers, `queueMicrotask`, `__host_send`), denies
  `eval` and every function constructor, `importScripts` the bundle, then removes what a VM lacks (`fetch`,
  `XMLHttpRequest`, `WebSocket`, `URL`, `TextEncoder`, `atob`, `Intl`, …). A ping that goes unanswered for 4 s
  stops it (the watchdog), unless the tab is hidden.
- **The host** (`WebHost`, `src/host/host.ts`) waits for `ready`, sends `init` (`HOST_CATALOG`, catalogue 13, its
  features, `host: "web 0.1.0"`, the env) and mounts the first page. A bundle that declares a newer catalogue fails
  to load with "Needs a newer iii app", as on an older iii app. Of catalogues 5 and 6 it draws HtmlView, Timeline,
  HeatGrid, Sentence, Countdown, Slider, a Meter's `tones` and `selected`, a Chart's `tones`, `zeros`, `ahead` and
  `stack: opposed` (not its `live`), an Image's
  `file`, `aspect` and `anchor`, a Text's `size`, a Scroll's `snap` and `at`, a Button's `keys`, all of a ListRow and
  a held button (`onHold`), and nothing else: another of their types is a box with its name ("Dial: only in the iii
  app"), and what else they added to an older type (an Image's `region`, a Divider's `now`) is logged once and not
  drawn. So is what catalogue 9 added (a RemoteScreen's `foot`, an Image's `mark`). Of 10 and 12, which come in changes
  of their own, there is nothing here yet. Look
  at the log before a picture of the preview goes anywhere. A Button's `keys` are drawn as on the desktop app: with a
  mouse and `windowClass: 'wide'`, or with `env: { platform: 'macos' }`, which also writes them as a Mac does (⇧C).
  It applies the ops to its tree (`HostTree`, the same rules as the SDK's test harness: violations are logged,
  never thrown; a List's and a DataGrid's rows come by `listSplice`), resolves `$item` bindings per List row,
  and sends events and item events only when the node's `events` mask has them. A TextField's text follows the
  handshake: the person's edits count up, a script write lands only at the host's count and not while an IME
  composes. A MessageField's text, caret and looks are the SDK's own `Field` (`@iii-dev/native-ui/field`). Switch, Checkbox, Segmented, Lanes, Sheet and ListDetail show the person's change at once (outside
  templates).
- **Requests:** `call`/`on`/`off` reach the caller's fakes (other namespaces get `forbidden`, unknown functions
  `function_not_found`, a call times out after `timeoutMs`); `nav.push`/`pop`/`replace`/`popToRoot` move a deck of
  cards inside the preview; `toast` (its action answers whether it was tapped), `actionMenu`, `confirm` and
  `prompt` are small web dialogs; `openUrl` asks first and opens the address from that click; `clipboardWrite`,
  `share` and `saveFile` use the browser's, with a file of the worker too, and answer what it did: `denied` when it
  refused, `cancelled` when the person closed the share sheet (nothing happened, so say nothing: the iii app answers as soon as
  its sheet is shown, whatever is done there), `unsupported` where it has none (no share sheet in most
  browsers of a computer, no clipboard on a page that isn't https); `filesPick` opens the browser's dialog, and
  `filesSend` hands each file to the caller's fakes in pieces; storage lives in memory with the catalogue's quotas; a fatal
  `reportError` stops the app.
- **A widget** is mounted in the cell it is given (`WIDGET_BOX`, or `w` and `h`) and hears of its body, what the app's
  frame leaves: 32 less across, 58 less down.

## Rendering

React 19 components with CSS variables (`--nui-*`, `src/render/tokens.css`) and classes prefixed `nui-`. Icons are
Lucide, limited to `catalog.json › icons.names` (an unknown name draws a neutral square, logged once). Markdown is a
small CommonMark + GFM parser with no raw HTML; links send `link [href]` and never navigate. CodeView uses
highlight.js with the Apple host's class → colour map, and draws `diff` itself. Charts, gauges, meters, steps and
waveforms are SVG, with the readout and `select` of `design.md`. Timestamps use `Intl` and refresh themselves.

### Files, and the surface (catalogue 7)

A file of the worker (`{fn, payload, key}`) is read part by part through `calls`, with the limits and the codes of
`catalog.json › media` (`src/host/files.ts`); one with a key is asked for once. A Canvas, and the size of an HtmlView's
page, are worked out with `@iii-dev/native-ui/surface`, the arithmetic of `vectors/surface.json`. What is simpler here
than in the iii app: a drag has no fling, a walk that is interrupted ends at once, a page that stops answering is not noticed, and a page is told the browser's light or dark, not the
preview's `theme`.

A page (an HtmlView's, a Canvas's `playing`) is a document in a sandboxed frame inside another sandboxed frame, which
has the sealed page's Content-Security-Policy and `frame-src 'none'`. So the page asks nothing of the network, sees
nothing of the preview, and goes nowhere: a `location` or a `<meta http-equiv="refresh">` puts the browser's own error
in its box (`test/sealed.test.ts`, which runs where there is a Chrome). It is less sealed than in the iii app: Chrome
opens a bare connection to where such a navigation would go before it refuses it, as `<link rel="preconnect">` does,
with nothing in it but the host's name, and a page has no means to stop that. It was measured in Chromium alone.

So a page is shown only in a host that says `ownPages` (`hostOptions`, or the prop of `NativeUiStill`): whoever runs the
host wrote the pages its app shows. Without it, as by default, an HtmlView is its label, a Canvas keeps the board's
picture, none of a page's events come (`ready`, `error`, …), and a running app's log (`onLog`) says so once. Leave it off for an app
that shows pages somebody else wrote: this package can't yet show them as `catalog.json › media.sealed` asks.

### What is made of parts (catalogue 8)

All of it is drawn: Ring, Road, Tiles, Spine, and what Blocks, Meter, Timeline, Chart, HeatGrid, Sentence, Lanes and
Pin got. Where each thing stands is worked out with `@iii-dev/native-ui/parts`, the arithmetic of `vectors/parts.json`,
so a page looks here as in the iii app. What is simpler here: the Tab key and a screen reader follow the
layout of a Tiles only in a browser that has `reading-flow` (Chromium); in another they follow its `ids`.

### Where a message is written (catalogue 13)

All of it is drawn. A MessageField is a transparent `textarea` over the same text drawn with its look, so its letters
have to stand where the browser puts the caret: no look changes the width of one here, and `strong` is a stroke around
the letters, not another weight. `test/field-layout.test.ts` measures it in Chromium. What is simpler here than in the
iii app: a browser doesn't say which keyboard a key is of, so where the finger is the only pointer every Return is a new
line; and a photo goes as it is, a HEIC too.

Three pieces are exported on their own, for a page that shows code or Markdown the way the host does (the docs
site renders its pages with them on the server):

| Export | What it is |
|---|---|
| `@iii-dev/native-ui-web/highlight` | `highlightLines(code, language)`: lines of `{ text, kind }` segments (style with `.nui-root .nui-c-<kind>`). |
| `@iii-dev/native-ui-web/markdown` | `parseMarkdown(text)`: the host's CommonMark + GFM blocks, with no raw HTML. |
| `@iii-dev/native-ui-web/icons` | `LUCIDE`: the catalogue's icons, kebab-case name → Lucide component. |

A `.nui-root` without a `data-theme` of its own follows the page's `[data-theme]`.

## Develop

```sh
pnpm --filter @iii-dev/native-ui-web test        # vitest (+ jsdom): conformance replay, host and render tests
pnpm --filter @iii-dev/native-ui-web typecheck
pnpm --filter @iii-dev/native-ui-web gen:icons    # src/render/icons.generated.ts from the catalogue
```
