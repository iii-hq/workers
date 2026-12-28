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
| `hostOptions` | Anything else of `WebHostOptions` (a custom `vm`, `watchdogMs`, `openUrl`). |

The preview fills its box: give it a height. A change of `bundle`, `ns`, `page`, `params` or `storage` restarts the
app; `env`, `theme`, `windowClass`, `calls` and `observers` go to the running one.

## How it runs a bundle

- **The VM** is a dedicated Web Worker made from blob URLs (no file to serve, any `basePath`). Its bootstrap installs
  the globals a native-ui VM has (`console`, `performance.now`, timers, `queueMicrotask`, `__host_send`), denies
  `eval` and every function constructor, `importScripts` the bundle, then removes what a VM lacks (`fetch`,
  `XMLHttpRequest`, `WebSocket`, `URL`, `TextEncoder`, `atob`, `Intl`, …). A ping that goes unanswered for 4 s
  stops it (the watchdog), unless the tab is hidden.
- **The host** (`WebHost`, `src/host/host.ts`) waits for `ready`, sends `init` (`HOST_CATALOG`, catalogue 8, its
  features, `host: "web 0.1.0"`, the env) and mounts the first page. A bundle that declares a newer catalogue fails
  to load with "Needs a newer iii app", as on an older iii app. Of catalogues 5 and 6 it draws HtmlView, Timeline,
  HeatGrid, Sentence, a Meter's `tones` and `selected`, a Chart's `tones` and `zeros`, an Image's
  `file`, `aspect` and `anchor`, a Text's `size`, a Scroll's `snap` and `at`, a Button's `keys`, all of a ListRow and
  a held button (`onHold`), and nothing else: another of their types is a box with its name ("Slider: only in the iii
  app"), and what else they added to an older type (an Image's `region`, a Divider's `now`) is logged once and not
  drawn. Look
  at the log before a picture of the preview goes anywhere. A Button's `keys` are drawn as on the desktop app: with a
  mouse and `windowClass: 'wide'`, or with `env: { platform: 'macos' }`, which also writes them as a Mac does (⇧C).
  It applies the ops to its tree (`HostTree`, the same rules as the SDK's test harness: violations are logged,
  never thrown; a List's and a DataGrid's rows come by `listSplice`), resolves `$item` bindings per List row,
  and sends events and item events only when the node's `events` mask has them. A TextField's text follows the
  handshake: the person's edits count up, a script write lands only at the host's count and not while an IME
  composes. Switch, Checkbox, Segmented, Lanes, Sheet and ListDetail show the person's change at once (outside
  templates).
- **Requests:** `call`/`on`/`off` reach the caller's fakes (other namespaces get `forbidden`, unknown functions
  `function_not_found`, a call times out after `timeoutMs`); `nav.push`/`pop`/`replace`/`popToRoot` move a deck of
  cards inside the preview; `toast` (its action answers whether it was tapped), `actionMenu`, `confirm` and
  `prompt` are small web dialogs; `openUrl` asks first and opens the address from that click; `clipboardWrite`,
  `share` and `saveFile` use the browser's, with a file of the worker too, and answer what it did: `denied` when it
  refused, `cancelled` when the person closed the share sheet (nothing happened, so say nothing: the iii app answers as soon as
  its sheet is shown, whatever is done there), `unsupported` where it has none (no share sheet in most
  browsers of a computer, no clipboard on a page that isn't https); storage lives in memory with the catalogue's quotas; a fatal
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
with nothing in it but the host's name, and a page has no means to stop that. It was measured in Chromium alone. Show
here only pages you wrote.

### What is made of parts (catalogue 8)

All of it is drawn: Ring, Road, Tiles, Spine, and what Blocks, Meter, Timeline, Chart, HeatGrid, Sentence, Lanes and
Pin got. Where each thing stands is worked out with `@iii-dev/native-ui/parts`, the arithmetic of `vectors/parts.json`,
so a page looks here as in the iii app. What is simpler here: the Tab key and a screen reader follow the
layout of a Tiles only in a browser that has `reading-flow` (Chromium); in another they follow its `ids`.

Three pieces are exported on their own, for a page that shows code or Markdown the way the host does (the docs
site renders its pages with them on the server):

| Export | What it is |
|---|---|
| `@iii-dev/native-ui-web/highlight` | `highlightLines(code, language)`: lines of `{ text, kind }` segments (style with `.nui-root .nui-c-<kind>`). |
| `@iii-dev/native-ui-web/markdown` | `parseMarkdown(text)`: the host's CommonMark + GFM blocks, with no raw HTML. |
| `@iii-dev/native-ui-web/icons` | `LUCIDE`: the catalogue's icons, kebab-case name → Lucide component. |

A `.nui-root` without a `data-theme` of its own follows the page's `[data-theme]`.

## Parts

`@iii-dev/native-ui-web/parts` is `Chart`, `Meter`, `Steps` (with its `StepMarker`, and `StepTile`, 44 px with
an icon), `Avatar` and `Timestamp` as plain React components with typed props: the same ones the node renderers draw
with, without the host, the catalogue or the icons table. It is for a surface with its own look, such as a Console
page. The rest of `src/render/plain.tsx` joins the entry when a surface needs it.

```tsx
import { Chart, Meter } from '@iii-dev/native-ui-web/parts'
import '@iii-dev/native-ui-web/parts.css'

<div className="nui-root">
  <Meter segments={[{ value: 3, color: 'var(--nui-hue-blue)', label: 'used' }]} max={10} legend />
  <Chart series={[120, 180, 90]} kind="bar" tones={[null, 'danger', null]} unit="ms" />
</div>
```

`parts.css` styles only what is under `.nui-root`, sets no variable and has no reset; `tokens.css` and
`base.css` are not needed. The surface maps the variables to its own tokens, for dark and light alike;
`@iii-dev/native-ui-web/console.css` is that map for the Console and the pages of its workers.

```css
.nui-root {
  --nui-text: var(--color-ink);
  --nui-text-secondary: var(--color-ink-secondary);
  --nui-muted: var(--color-ink-muted);
  --nui-faint: var(--color-ink-faint);
  --nui-dim: var(--color-ink-dim);
  --nui-canvas: var(--color-background);
  --nui-elevated: var(--color-surface-raised);
  --nui-hairline: var(--color-border);
  --nui-input-edge: var(--color-border-strong);
  --nui-success: var(--color-success);
  --nui-success-text: var(--color-success-text);
  --nui-warning: var(--color-warning);
  --nui-attention: var(--color-attention);
  --nui-destructive: var(--color-danger);
  --nui-destructive-text: var(--color-danger-text);
  --nui-hue-blue: #3b82f6; /* and -purple, -teal, -green, -amber, -rose, each with its -text step */
  --nui-font-sans: var(--font-sans);
  --nui-font-mono: var(--font-mono);
  --nui-font-ui-mono: var(--font-mono);
  --nui-radius-sm: 6px;
  --nui-shadow-floating: none;
}
```

The type weights are the page's `--font-weight-normal`, `-medium` and `-semibold` (Tailwind's names).

## Develop

```sh
pnpm --filter @iii-dev/native-ui-web test        # vitest (+ jsdom): conformance replay, host and render tests
pnpm --filter @iii-dev/native-ui-web typecheck
pnpm --filter @iii-dev/native-ui-web gen:icons    # src/render/icons.generated.ts from the catalogue
```
