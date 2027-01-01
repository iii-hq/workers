# @iii-dev/console-ui

The compile-time surface of the console's injectable-UI runtime module —
types for `setup(host)`, the slot contracts, the extension engine client,
the shared component library, stable CSS recipes, and the canonical token
inventory.

**The root entry has no bundleable runtime, by design.** At runtime the
console's import map resolves `@iii-dev/console-ui` to
`/vendor/console-ui.js`, which re-exports the running SPA's own React tree,
engine client, and components from `window.__III_CONSOLE__`. Every worker
shares the console's single copy — no component (or React) ships inside a
worker's asset, which is what keeps injected bundles tens of KiB. The
`index.js` entry throws with instructions if a build bundles it anyway. The
`/format` and `/hooks` subpaths are the deliberate exception: React-free
helpers that bundle into the worker asset (see below).

## Using it in a worker UI

Inside this repo the package is linked through the pnpm workspace — no
publishing, no copying types around (see [Publishing](#publishing) for the
projects outside it):

```jsonc
// <worker>/ui/package.json
{ "dependencies": { "@iii-dev/console-ui": "workspace:*" } }
```

```tsx
import {
  CollapsibleCard,
  CollapsibleCardContent,
  CollapsibleCardTrigger,
  List,
  ListItem,
  Selector,
  SegmentedControl,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  type Host,
  uiClasses,
} from '@iii-dev/console-ui'
```

Use the shared contracts for repeated Console interactions:

- `List`/`ListItem`, `Card`, `CollapsibleCard`, `CardHighlight`, `Panel`, `Chip`, `Badge`, `IconButton`, and the `Table`
  family provide the common structural language. `uiClasses` exposes
  equivalent stable recipes for semantic markup that does not need another
  React wrapper. `CardHighlight` is the borderless neutral inset for related
  content that needs emphasis inside a card; it is not a hover, selection, or
  status treatment. `CollapsibleCard` composes with `CollapsibleCardTrigger`
  and `CollapsibleCardContent` for an accessible auto-height transition that
  honors reduced motion and keeps worker-local content mounted. `Badge` is the
  shared rounded status label; use its
  `default`, `ok`, `accent`, `warn`, or `alert` variant instead of recreating
  status-pill colors in worker CSS.
- Compose simple tables as `TableViewport` → `TableFrame` → `Table`, then use
  the semantic header/body/row/head/cell parts. Tables use natural-case sans
  headers, horizontal row dividers, responsive overflow, and no outer card or
  border. Use `density="compact"` in chat; reserve mono for technical cell
  values such as identifiers, paths, types, and code.
- `TabsList variant="line"`/`TabsTrigger` and `SegmentedControl
  variant="tabs"` switch peer content views with a bottom rule, neutral active
  underline, 600-weight natural-case labels, and semantic 16 px icons by
  default. Use `SegmentedControl variant="radio"` for persisted exclusive
  choices. Selected rows, cards, tabs, chips, and segments remain neutral in
  both themes; accent is not a selection token.
- `Selector` is the searchable single-choice control, with grouped/disabled
  options, caller-owned async filtering, loading/empty/error/validation
  states, and optional free-form creation. `Select` is for small finite lists.
  `ModelPicker` is the Console-owned responsive model catalog picker for chat
  and injected profile editors; worker UIs provide the catalog and selection.
- `WorkerConfigurationPanel` edits one worker's settings where the choice is
  made — a picker page, a sheet — with the Settings editor (the worker's
  registered form, validation, the save bar) and none of the Settings chrome:
  the surface around it gives the title and the way back, and
  `onDirtyChange` lets it guard leaving. Read it from
  `host.components.WorkerConfigurationPanel` and fall back to
  `WorkerConfigurationDialog` on Consoles that lack it.
- Shared `Tooltip`, `Dialog`, `ConfirmDialog`, `DropdownMenu`, `Select`,
  `Selector`, and `BottomSheet` portals preserve an injected worker's
  `data-iii-ui` scope. `IconButton` combines an accessible label with the
  shared tooltip contract. `useConfirm()` (render its `dialog`, then `await
  confirm({ … })`) or `ConfirmDialog` replaces `window.confirm` — a lint
  error in worker UI: cancel owns initial focus, Escape cancels, and unsaved
  items can be listed under the description.
- `AnnotationLayer` is the one way to put numbered pins with notes on a
  picture: the note is written in a callout beside the pin; the page owns
  the list and sends it on through `host.chat.compose`. `AnnotationList`
  is the same notes as rows.
- `ImageViewer` is the one full-screen image surface: wheel and pinch zoom
  about the pointer, drag pans, double-click toggles fit and actual size,
  `+`/`-`/`0`/`1` and arrows on the keyboard, Escape closes and focus returns
  to the opener. Wrap the thumbnail in `ImageThumbnailButton` and pass a
  caption that is an attachment name or a relative path.
- `PageSidebar` owns sidebar collapse motion, stable focus/ARIA, pointer and
  keyboard resize, best-effort persistence, and container breakpoints in the
  Console host. Workers provide navigation content and declarative limits;
  they do not ship gesture, storage, or transition implementations. Children
  remain mounted while collapsed, and instances sharing a `storageKey` stay
  synchronized. Narrow navigation is full-width by default for list/detail
  and hierarchy drill-in; `narrowMode="drawer"` is an explicit opt-in for
  secondary navigation that overlays an unchanged main workspace. A drawer
  closes when a button, link or tab inside it is picked; a panel people keep
  working in passes `closeDrawerOnSelect={false}`. Bump `expandRequest` (a
  number) to expand the sidebar or open its drawer from a rail action.
- Human-facing chrome uses sans and authored sentence/title case. Mono is only
  for machine-readable identifiers, paths, values, payloads, code, and tabular
  data. Application icons use a 16 px baseline; do not author icons below
  16 px.
- `tokens` names the CSS variables workers may use, including the
  `--motion-duration-*` and `--motion-ease-*` vocabulary. Shared motion
  recipes honor reduced motion; high-frequency streaming updates should be
  immediate.

Function-call renderers (`host.functionCalls.register`) receive the
harness's optional user-facing `message.description`. A renderer can declare
`metadata: { display: true }` to keep a successful rich artifact (for example
a screenshot or file-change summary) visible in the chat flow; return `null`
for unsupported/error shapes to fall through to the next renderer.
Observer renderers (`host.observerRenderers?.register`) claim an observed
function by id (`isMatch('cron::on-tick')`) and render its observers'
registrations, fires and retirements from the observer's `args` and
`filters`.
Message-block renderers (`host.chat?.registerMessageBlockRenderer?.({ tag,
render })`) draw a block the worker writes into a user message: a
`<tag name="value">` line, the body and `</tag>`, as their own paragraph.
The console cuts each block of a registered tag out of the bubble and renders
it below with `{ tag, attributes, body, sessionId? }`; unregistered tags and
tags inside code stay text, and the last registration of a tag wins.

Renderers can also open their worker's registered page with contextual JSON:

```tsx
host.panels?.open({
  pageId: 'shell',
  context: { type: 'file', path: '/repo/src/app.ts', line: 12, endLine: 40 },
})
```

(The shell's `file` context takes an optional `line`/`endLine` window; the
page opens the file and selects those lines.) The reverse direction goes
through `host.chat?.compose({ text, inline: true })`: an inline compose
appends to the end of the draft's last line instead of starting a paragraph,
which is how the IDE's "Add to Chat" selection action hands a
`#file(path:from-to)` token to the composer. `CodeEditor` offers that bar
through its `selectionActions` prop and lands on a referenced window through
`revealLines(from, to)` on its handle.

Several chats can be open side by side, so `compose` hands the draft to ONE
composer: the only chat open, else the one the operator typed in last. Two
options shape that for a page that sits beside the chat:

```tsx
const result = host.chat?.compose({
  text: '#file(/repo/src/app.ts:12-40)',
  inline: true,
  // No chat on screen: open the console's chat to the right of this page.
  beside: 'ext:ide',
  // Several chats open: insert nothing and say so, instead of guessing.
  ifUnambiguous: true,
})
if (result === 'ambiguous') await copyText(reference) // let the operator paste it
```

Older consoles return nothing; treat that as composed.

`submit: true` sends the text as well, but only together with `sessionId`: the
page says which chat it means (a card answering for its own chat). Without one
the console picks the chat, and the text waits there for the operator to send.
`sendInChat(host.chat, { sessionId, text })` from `@iii-dev/console-ui/chat`
opens that chat first, waits for it, and answers whether it was handed over.

The host reuses an existing page or places it beside chat, and delivers a
`panelContext` event to the page's `PageRenderProps`. Use the event `id` to
react to repeated clicks. Context is ephemeral; fetch large bodies from the
worker by opaque id.

The console keeps inactive pane tabs mounted. Use `PageRenderProps.visible`
to pause work or dismiss a portal when the page is hidden. The prop is
`true` for the selected tab in each displayed column and for a standalone
page. It becomes `false` behind another pane tab, in a hidden phone column
or when a column starts closing. Older consoles omit it, so check
`visible === false` before dismissing a portal. Handle browser tab changes
separately with `document.visibilityState`. A modal or a change of focus
leaves the page's layout visibility unchanged.

The console also keeps the workspaces used last mounted while another one is on
screen. What a worker mounted starts over then, unless it is a page registered
with `resumable: true`. A resumable page keeps its state and its DOM. It isn't told
through `visible`: React runs the cleanup of every effect, as on unmount,
renders nothing while the page is out of sight, and runs the effects again when
the person comes back. Before you set it:

- Start timers, observers and requests in effects and stop them in the cleanup.
  What was started elsewhere goes on out of sight.
- Set again in the effect what its cleanup unset: `mounted.current = false`
  without the `= true` leaves the page dead when it comes back.
- Don't reset state for a new selection in an effect: it runs on return too, and
  wipes what was typed. Give the component a `key`, or compare with the last
  selection while rendering.
- Don't put unsaved work aside for the next mount in a cleanup. It is still in
  the page, and what was put aside goes stale.
- Put `data-unmount-when-left` on an element while the page can't wait, because
  its state shows work that its cleanup ends. Leaving then unmounts the
  workspace, as it does when a page holds an `<iframe>` that runs scripts or
  has a dialog open (an element with that role and `data-open`, as the console's
  own dialogs have).

Any workspace screen, a built-in one like `traces` included, opens the same
local way, placed beside a screen of your choice in the tab the operator is
looking at, with no bus round trip:

```tsx
if (host.panels?.openScreen) {
  host.panels.openScreen({
    screen: 'traces',
    relativeTo: 'ext:learn-iii', // beside this page, in whichever tab shows it
    direction: 'right',
    sizes: [0.3, 0.4, 0.3], // the tab after placement; ignored on a mismatch
  })
} else {
  // Older console: the bus call places it too, a round trip later.
  await host.iii.call('ade::workspace::open', { screen: 'traces' })
}
```

Everything above is imported from the package root, which stays external in
the build — `buildWorkerUi` (see *Building a worker UI* below) does that for
all six import-map specifiers.

Two subpaths DO bundle (React-free helpers and hooks the Console itself
uses): `@iii-dev/console-ui/format` — `formatRelative`, `formatDuration`,
`formatBytes`, `errorMessage`/`errorCode`, `copyText`, `unwrapEnvelope` —
and `@iii-dev/console-ui/hooks` — `useContainerNarrow`, `usePaneState`,
`useCopyFlash`, `useWorkerLive` (fetch, then re-fetch after calls of the
observed sources, one read at a time; re-read on tab focus while the observers
are missing; no polling), `useDebounce`, `useSplitDrag` (pointer + arrow keys for a
`role="separator"`). A third, `@iii-dev/console-ui/agent-symbol`, bundles
the agent marks: `AgentSymbol` (one mark per harness `icon` token with a
Lucide-shaped `size`/`strokeWidth`/`className` API), `AGENT_SYMBOL_OPTIONS`
(the pickable tokens with labels) and `agentSymbolKey`. A profile keeps the
same face in the composer, the chat, the sidebar and the Directory. A fourth,
`@iii-dev/console-ui/page-from-module`, bundles `pageFromModule`: a page's
`render` whose body is a `module` asset that loads when the page first opens
(`ade/injectable-ui` › Pages that load when opened).

For absolute timestamps, subscribe once in the component that renders them.
The snapshot changes when someone edits General → Appearance on this engine.
Include it in the dependencies of any memoized labels.

```tsx
import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'

function Updated({ ms }: { ms: number }) {
  const preferences = useDateTimeFormat()
  return <time>{formatDateTime(ms, {
    date: { dateStyle: 'short' },
    time: { timeStyle: 'short' },
  }, preferences)}</time>
}
```

`formatDateTime` takes a Date, epoch milliseconds or a date string. Omit
the preferences argument to read the current snapshot outside React. Pass
`date: false` for a clock or `time: false` for a date. System uses the
supplied Intl options, defaulting to the browser's `toLocaleString()`.
Both imports bundle with the page, so older consoles without this setting
keep the same System behavior. Keep wire timestamps and exports unchanged.

With a date preference, an empty date option or `dateStyle` gives a full
numeric date. Explicit fields keep short labels short. For example,
`{ date: { day: 'numeric', month: 'short' }, time: false }` gives `23 Dec`
in either day-first format. Month-first and year-first give `Dec 23`
because the month comes before the day in both. A weekday or a month
alone stays a name, and `{ date: { weekday: 'short' }, time: { timeStyle: 'short' } }`
can show `Mon 09:00`. The selected order uses English names.

Newer shared components: `Eyebrow` (the mono caps label; `uiClasses.eyebrow`
is the class form), `SearchField`, `Toolbar`/`StatusBar` (36 px raised and
28 px quiet strips with an `end` slot), `MetaRow`/`ActionLine` (a card's
metadata strip and its `icon`-led action lines — pass a Lucide element, not a
glyph string), `BottomSheet`, `Kbd`/`KeyCombo`, `LiveRegion`, and
`<Tooltip label="…">` as the one-line form of the trigger/content
composition. `setup(host)` may return a disposer; the loader runs it first on
hot reload and disconnect. Icons come from `lucide-react` (external, shared
with the console) — never inline SVG copies.

### The engine client

`host.iii` is the tab's engine client (`ExtensionIii`): `call(functionId,
payload?, { timeoutMs? })` resolves to the function's result; `on(id,
handler)` registers a browser-local handler as `<id>::<browserId>`; and
`observe(source, target, options?)` observes a function with such a handler
as its target and returns the disposer. `observe` delivers the observed
function's output (the event, for an event source) unless the source sets
`capture`, in which case the handler receives the `Observed` envelope
(`deliver` is deprecated and never reaches the engine). `trigger` is the same function as `call`.

```tsx
const handler = 'iii::state-ui::events'
const off = host.iii.on(handler, (event: StateEvent) => apply(event))
const dispose = host.iii.observe(
  { function_id: 'state::on-changed', filters: { 'input.scope': { $eq: 'orders' } } },
  `${handler}::${host.iii.browserId}`,
)
```

`useWorkerLive` from `@iii-dev/console-ui/hooks` wraps that pattern: one
handler, an observer per source, a fetch on mount and after observed calls.

```tsx
const live = useWorkerLive({
  iii: host.iii,
  handlerId: 'iii::state-ui::events',
  sources: [{ function_id: 'state::on-changed', filters: { 'input.scope': { $eq: 'orders' } } }],
  fetch: () => host.iii.call('state::list', { scope: 'orders' }),
})
```

How often it reads:

- Calls during a read are remembered, and one read follows. What a read answers
  is shown even when calls keep coming; it is never older than what was shown.
- After two seconds a read no longer holds back the next one. There are never
  more than two at a time.
- In a background tab, calls wait until the person is back, then it reads once.
  Until that read has answered, `fresh` is false.
- After a lost connection it reads once.
- When a call has to be read and the read reaches nobody, it is tried again
  after 1, 2, 4, 8 and 16 seconds. Then the next call asks, at most every 32
  seconds. The data stays, with its `readAt`.
- `refresh()` reads at once, always. Call it after the page changed something.

When an event carries the changed row, `onEvent` puts it into the data and
nothing is read. It is asked again about the answer of a read that was on its
way, which may be from before the event:

```tsx
onEvent: (orders, event) => {
  const { order } = event as { order?: Order }
  const shown = orders.find((o) => o.id === order?.id)
  // Not on this page of the list, or an older worker: read again.
  if (!order || !shown) return undefined
  if (order.updated_at < shown.updated_at) return orders
  return orders.map((o) => (o === shown ? order : o))
}
```

Every visit starts empty unless the read has a key. `remember` names the read
and everything its answer depends on; the last answer then stays in the tab's
memory (never on disk, at most 200 per page script, gone an hour after its
last page closed) and the next visit shows it at once while it reads again:

```tsx
const live = useWorkerLive({
  iii: host.iii,
  handlerId: 'iii::orders-ui::events',
  sources: ['orders::on-changed'],
  fetch: () => host.iii.call('orders::list', { shop, status }),
  remember: ['orders::list', { shop, status }],
})
```

- `fresh` is false while `data` comes from the tab's memory, and `readAt` says
  when it was read. Say so on the page, and disable what acts on the data
  until `fresh`.
- A changed key reads again by itself and never shows another key's data.
- A read that reached nobody (a timeout, a worker that is away) changes
  nothing: old data stays old, and what the page has read itself stays
  `fresh` beside the `error`. Any other failure clears the data, for this
  visit and the next; without `remember` the data stays on screen, no longer
  `fresh`. A `fetch` that wraps a failure in an error of its own
  must carry the `code` over, or it counts as a refusal.
- A page hears only its own reads. One that is open in another pane keeps what
  it shows, also after a refusal there, until its own next read.
- Leave `remember` out for secrets, sign-in links and codes, and the state of
  a running sign-in: nothing is kept then.

Full authoring guide: `workers/docs/sops/injectable-console-ui.md`.

## Building a worker UI

Every worker's `ui/build.mjs` is the shared esbuild driver:

```js
import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({ scope: 'state' })
```

`scope` is the `data-iii-ui` value the console wraps the render in — the first
segment of the asset path, normally the worker name. The driver bundles
`page.tsx` + `styles.css` into `dist/` (`--watch` rebuilds on change,
unminified), keeps the six import-map specifiers external (only the exact
`@iii-dev/console-ui` root — `/format`, `/hooks` and `/page-from-module`
bundle), and after each
build fails on an unscoped selector, an unprefixed `@keyframes`, `@font-face`,
an asset over 8 MiB or a `var(--color-…)` token the console does not define,
then lints the source against the design rules below.

Options: `entryPoints` (default `['page.tsx', 'styles.css']`), `outdir`
(`'dist'`), `pageModules` (page bodies that load when they are opened, each
with the modules it may share with the script), `root` (`process.cwd()`; pass `import.meta.dirname` when invoked
from elsewhere), `keyframePrefixes` (`[scope, `${scope}-ui`]`),
`allowUnscopedSelectors` (selector prefixes that are global on purpose, e.g. a
portal root), `strictTokens` (default `true`; `false` warns instead), `lint`
(`false` skips the lint; `{ strict, disable, allow }` tunes it — see below),
`minify` (`!watch`), `watch`, `plugins`, `extraExternal`, `define`. Custom
builds import `workerUiExternals`, `workerUiExternalsPlugin`, `assertScoped`
and `checkTokens` from the same module. `tsconfig.json` extends
`@iii-dev/console-ui/tsconfig.worker-ui.json`.

### Lint rules

`@iii-dev/console-ui/lint-worker-ui` — `lintWorkerUi({ root, scope, strict,
disable, allow })` — scans `styles.css`, `page.tsx` and `src/**` (never
`dist/` or tests) and returns `{ errors, warnings, noted }` of `{ rule, file,
line, excerpt, hint }`. The driver prints the findings grouped by rule after every
non-watch build and fails on errors; `strict: true` promotes every warning,
`strict: 'all'` the `new` rules too (for a page that starts now),
`disable: ['rule']` drops a rule, `allow: { rule: ['substring', /re/] }`
ignores matching excerpts, and a `lint-allow <rule>` comment on the line
above a finding does the same in place. CLI: `node
packages/console-ui/lint-worker-ui.mjs <worker>/ui [--strict | --strict=all] [--json]`, or
`--all` from the repo root for one row per worker. `node
packages/console-ui/dead-classes.mjs <worker>/ui [prefix]` lists prefixed
class tokens the code uses without a selector and selectors nothing uses —
a regex heuristic (ids and `data-*` values show up), so grep before deleting.

| Rule | Level | Checks |
| --- | --- | --- |
| `no-window-dialogs` | error | `window.confirm/alert/prompt(` — use `useConfirm()`/`ConfirmDialog` |
| `console-root` | error | a script that sets a style, a class or the theme on `document.documentElement` or `body`: they are the console's and every other page's |
| `icon-size` | error | Lucide `size`, `<svg width/height>` or `size-3`/`w-3 h-3` classes below 16 px |
| `accent-selection` | error | `var(--color-accent…)` in a rule whose selector is a selected/active/current state (focus rules excepted) |
| `no-inline-svg` | warning | `<svg` in a `.tsx` outside `icons.tsx`/`icons/` — import from `lucide-react` |
| `radius` | warning | `border-radius` other than `0`, `6px`, `9999px`, `50%`, `var(--radius-*)`, `inherit` |
| `font-family` | warning | anything but `var(--font-…)`/`inherit` |
| `font-size` | warning | below `11px`/`0.6875rem` |
| `case-transform` | warning | `text-transform` (or `textTransform:`) uppercase/lowercase/capitalize — use the Eyebrow recipe |
| `focus-stroke` | warning | `:focus`/`:focus-visible` outline, box-shadow or border in accent — use `--color-rule-focus` |
| `shadow` | warning | `box-shadow` that is not `var(--shadow-*)`, `none` or a token inset/1–2 px stroke |
| `hex-color` | warning | `#hex`/`rgb()`/`hsl()` literals in CSS (custom properties on the scope root are fine) |
| `motion-literal` | warning | `transition`/`animation` with a literal `ms`/`s` duration — use `--motion-duration-*` |
| `keyframes-shared` | warning | `@keyframes …spin/pulse/shimmer/fade` — use `uiClasses.spin`/`uiClasses.pulse` |
| `viewport-media` | warning | `@media (max-width|min-width …)` — use `@container` |
| `tailwind-in-worker` | warning | `className` strings with 3+ Tailwind utilities |
| `zod-import` | warning | `import { z } from 'zod'` or `import z from 'zod'` bundles zod's error texts in every language (200 kB) — use `import * as z from 'zod'` |
| `plain-control` | new | a `<button>`, `<input>`, `<textarea>` or `<select>` — use the shared part, or `Pressable` for one with a look of its own, read from `host.components.Pressable` with a `<button>` to fall back to: older consoles lack it, and a page that imports a missing name doesn't load. Hidden fields and file fields are fine |
| `control-name` | new | a button or a field with no words, `aria-label`, `id` or label around it. People who hear the page and agents find a control by its name |
| `risky-control` | new | a button that starts with "Delete", "Remove", "Revoke", "Uninstall", "Sign out", "Log out", "Publish", "Deploy", "Pay" or "Send" and has no `risky` |
| `drawn-color` | new | a colour written out: `white`, `oklch(…)`, or any in a script or a `style`. A theme only changes tokens. A value for when a token is missing is fine, and so are logos |

A `new` rule came when pages had many findings already. The build prints their
number, and `packages/console-ui/lint-new.mjs` shows what your branch adds; CI
warns about that, and fails for a page that is new. It doesn't read the page's
`build.mjs`: what may stay needs a comment, not `allow` or `disable`. For a file
that draws a picture, say, one is enough: `lint-allow-file <rule>: <reason>` covers
the whole file for that rule, and counts only with a reason.

## Transcript annotation renderers

Workers can feature-detect
`host.chat?.registerTranscriptRenderer?.({ id, render })` to render a detail
for an assistant-origin envelope:

```ts
origin.<id> = {
  type: 'console.transcript',
  version: 1,
  summary: 'safe plain-text summary',
  data: { /* worker-owned JSON */ },
}
```

The renderer receives only `{ version, summary, data }`, never the surrounding
transcript or complete origin. Lookup is exact by `id`, with last registration
winning; asset replacement, worker disconnect, and per-worker disable dispose
the renderer automatically. The host scopes and error-boundary-wraps it. A
missing, disabled, disconnected, or incompatible renderer leaves the safe
summary visible. Ordinary origin fields do not create rows.

## Keeping it honest

The declarations are hand-modeled on the console's real components; two
guards in `ade/web` fail the build/tests when they drift:

- `src/lib/console-ui-conformance.test.ts` — type-level check that every
  declared component export is satisfied by the real component, plus runtime
  checks that the curated `components` record matches `component-names.mjs`
  and the public token/class manifests match the Console stylesheet.
- `src/lib/selection-conformance.test.ts` — protects neutral selection from
  accidental accent text, border, outline, or ring regressions.
- `src/lib/icon-size-conformance.test.ts` — prevents application icon usages,
  component defaults, and root SVGs below 16 px from re-entering Console or
  checked-in worker UI.
- `src/lib/typography-conformance.test.ts` — keeps human-facing shared chrome
  sans and prevents CSS case transforms from returning to common recipes.
- `scripts/generate-vendor-shims.mjs` — evaluates the generated shim, so a
  bad export name fails the console build, never a browser tab.

Declared props are the *supported authoring surface*: the real components
may accept more (Radix pass-through), and those extras carry no
compatibility promise.

## Publishing

The scaffolds in [iii-hq/templates](https://github.com/iii-hq/templates)
(`worker-node-ade`, `worker-crud`, `worker-python-ade`) install this package
from npm at an exact version, and the agent that builds a new user's worker
reads its types. A stale release teaches an API the console no longer has:
0.3.0 still declared `registerTrigger` and had no `observe`.

Publishing is automatic:
[`publish-npm-packages.yml`](../../.github/workflows/publish-npm-packages.yml)
runs on every push to `main` that touches this folder, packs it, and stages
a new version on npm when the packed files differ from npm's `latest`. The
version comes from the conventional commits since the last release (`feat` →
minor, `!` or `BREAKING CHANGE` → major, minor below 1.0.0, anything else →
patch). The org token can only stage: a maintainer approves the stage with
2FA (`npm stage approve <id>`, the id is in the run's summary), and the next
run (at most an hour later) commits the version to `package.json` and tags
`@iii-dev/console-ui@<version>`.
To pick the version yourself, bump `version` in `package.json` in your PR; to
force a bump or dry-run the plan, dispatch the workflow by hand.

After a release that a worker UI can see, in iii-hq/templates bump
`@iii-dev/console-ui` in those three `package.json` files and run each one's
`typecheck`/`build`.
