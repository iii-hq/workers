---
name: native-ui
tags: native-ui, screens, app, phone, desktop, responsive, workers
description: >-
  Give a worker its own native screen in the iii app, on a phone, a tablet
  and a computer, and see it work before the person does. Use it whenever
  somebody wants a worker (one they have, or one you write for them) to show
  a page, an app or a UI in the iii app, wants to see or drive its data from
  their phone, asks for a screen for a worker without saying where it opens,
  or says such a screen looks wrong on a device or in a narrow window. The
  ADE, the web console, doesn't draw it: the skill says what to do for a
  person who is there. For agents that call functions; Claude Code has
  iii-native-ui.
---

# A worker's own screen, on every device

A worker can ship a small app that the iii app (iPhone, iPad, Mac, Android, Linux, Windows) draws with its own native
components. The worker registers one internal function, `<ns>::native-ui`, which serves a bundle: one JavaScript file,
written in TSX with the SDK `@iii-dev/native-ui`. The iii app lists it in the engine's **Home** and runs it in a sandbox:
no DOM, no network, no `fetch`. The script may only call and observe the worker's own functions (`<ns>::…`).

You do everything here with functions: files with `coder::*`, commands with `shell::*`, and the screen with
`ui-simulator::*`, the worker that came with this kit. It runs the bundle with the iii app's own code, on any device, and
gives you the pictures. Read its skill, `ui-simulator` (`directory::skills::get { "id": "ui-simulator" }`), before the
first scenario: it has the format and the way of working. If no `ui-simulator::*` function exists, the computer isn't a
Mac or a Linux one it has a build for: say so, test with the SDK's test host (its README, **Testing**) and tell the
person that nobody has seen the screen.

## Where the person opens it

Only the iii app draws this screen. The ADE, iii's web console, doesn't, and the iii app doesn't show a page made for the
ADE. So settle it before you write anything. What the person said comes first: "in the iii app", "on my phone" or "native"
is this skill, and "a page in the ADE" or "in the console" is the ADE's skills, below. When they didn't say, look at
where they write from, with your own session's id:

```
session::get { "session_id": "<your session id>" }        → meta.metadata.surface
```

| `surface` | The person is in | Do |
|---|---|---|
| `android`, `apple`, `desktop` | The iii app | Go on with this skill, without asking, and say where the screen opens |
| `console` | The ADE | Ask |
| Anything else, or none | Unknown | Ask |

Ask once, with `harness::ask`, before any file. Say in the question that the native screen opens in the iii app (a phone, a
tablet, a computer) and not in the ADE, and give the two: **a native screen in the iii app**, or **a page in the ADE**. For
the page, leave this skill: `ade/iii-node` is for a Node worker in a project of its own, `ade/injectable-ui` for the others.

When you go on without asking, your first message, before any file, says that the screen opens in the iii app and not in the
ADE. The mark can be old: a conversation started in the app and continued in the ADE still has the app's, and that line is
what lets the person stop you in time.

A worker can have both, so a native screen never takes away the page a worker already has in the ADE. When you hand the
work to a sub-agent, write the answer in its task. If you are the sub-agent and the task doesn't say, you can't ask: report
the question instead of choosing.

## 1. Before writing

1. **What does a person come here for?** The thing they look for or do most leads the first page, on the phone too.
2. **What does the worker answer?** Read its functions' code or call them. A screen is only as good as what it is given:
   when it needs something no function has (a total, a change event), add the function to the worker first.
3. **Decide the page at three widths** and write it down in a line each: a phone (360 to 430), a page beside something
   else (480 to 700: an open foldable, the panel beside the Chat, a narrow window) and a computer (1200 and more). See
   [Every width](#every-width).
4. **Ask `ui-simulator::catalog`** for each part ("a list beside its detail", "bars by hour"). There are components for
   most things; boxes drawn by hand lose the keyboard, the screen reader and the device's own look.

Node 22 or later and pnpm 10 or later are needed. When one is missing, say which and ask before installing it.

## 2. The files

```
<worker>/
  package.json  pnpm-workspace.yaml  worker.mjs  native-ui.mjs     the worker
  native-ui/    package.json  tsconfig.json  build.mjs  src/app.tsx  the screen
  scenarios/    normal.json  empty.json  …                           what ui-simulator runs
```

This is a complete one, notes with a list and its detail. Write the files with `coder::create-file`, change every
`demo-notes` to the worker's namespace, then the rest to what was asked. A worker that exists keeps its own files and
gets `native-ui/`, `scenarios/`, `native-ui.mjs`, the workspace file and the call to `serveNativeUi`. A worker inside the
repository `github.com/iii-hq/workers` follows its `docs/sops/native-ui.md` instead.

`pnpm-workspace.yaml`:

```yaml
# The worker and its native app.
packages:
  - native-ui

# pnpm holds back versions younger than a day and takes an older one without a word: not for the SDK.
minimumReleaseAgeExclude:
  - '@iii-dev/native-ui'

# esbuild installs its binary in a postinstall script.
allowBuilds:
  esbuild: true
onlyBuiltDependencies:
  - esbuild
```

`native-ui/package.json`:

```json
{
  "name": "demo-notes-native-ui",
  "private": true,
  "type": "module",
  "scripts": {
    "build": "tsc --noEmit && node build.mjs",
    "watch": "node build.mjs --watch"
  },
  "dependencies": { "@iii-dev/native-ui": "latest" },
  "devDependencies": {
    "solid-js": "^1.9.17",
    "typescript": "^6.0.3"
  }
}
```

`native-ui/tsconfig.json`:

```json
{ "extends": "@iii-dev/native-ui/tsconfig.app.json", "include": ["src"] }
```

`native-ui/build.mjs`:

```js
import { buildNativeUi } from '@iii-dev/native-ui/build'

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'demo-notes',
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
```

`native-ui/src/app.tsx`:

```tsx
import {
  Button, Column, createEffect, createList, createSignal, defineApp, EmptyState, IconButton, iii, List, ListDetail, ListRow, onMount,
  Page, Row, Scroll, Show, Spinner, Text, TextField, Timestamp,
} from '@iii-dev/native-ui'

interface Note { id: string; text: string; at: number }
interface Line { id: string; text: string; selected: boolean }

const CALL = { timeoutMs: 10_000 }
const [notes, setNotes] = createSignal<Note[] | null>(null)
const [problem, setProblem] = createSignal('')
const [openId, openNote] = createSignal<string | null>(null)
const opened = () => notes()?.find((n) => n.id === openId())
// What a List draws: its rows are fields of these, never signals read in the row.
const lines = createList<Line>({ key: 'id' })

// Worker data is checked entry by entry: one bad entry is skipped, never the whole list.
function toNotes(value: unknown): Note[] {
  const list = (value as { notes?: unknown } | null)?.notes
  if (!Array.isArray(list)) throw new Error('the worker answered something else')
  return list.flatMap((n) =>
    n && typeof n.id === 'string' && typeof n.text === 'string' && typeof n.at === 'number'
      ? [{ id: n.id, text: n.text, at: n.at }]
      : [],
  )
}

async function reload() {
  try {
    setNotes(toNotes(await iii.call('demo-notes::list', {}, CALL)))
    setProblem('')
  } catch (err) {
    setProblem((err as Error).message)
  }
}

async function remove(note: Note) {
  if (!(await iii.ui.confirm({ title: 'Delete this note?', message: note.text, confirm: 'Delete', destructive: true }))) return
  try {
    await iii.call('demo-notes::remove', { id: note.id }, CALL)
    await reload()
  } catch (err) {
    iii.ui.toast(`Couldn't delete the note: ${(err as Error).message}`, 'error')
  }
}

function NewNote() {
  const [text, setText] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const add = async () => {
    if (!text().trim() || busy()) return
    setBusy(true)
    try {
      await iii.call('demo-notes::add', { text: text().trim() }, CALL)
      setText('')
      await reload()
    } catch (err) {
      iii.ui.toast(`Couldn't add the note: ${(err as Error).message}`, 'error')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Row gap={8} padding={[8, 12]} align="center">
      <TextField testTag="text" weight={1} placeholder="A note" value={text()} onChange={setText} onSubmit={add} />
      <Button testTag="add" kind="primary" enabled={!busy() && !!text().trim()} onPress={add}>Add</Button>
    </Row>
  )
}

function Notes() {
  createEffect(() => lines.set((notes() ?? []).map((n) => ({ id: n.id, text: n.text, selected: n.id === openId() }))))
  onMount(() => {
    // Observe first, then read: no change is missed in between.
    const stop = iii.on('demo-notes::on-change', {}, () => void reload())
    void stop.ready.then(reload, reload)
  })
  return (
    <Page title="Notes">
      <Show
        when={notes()}
        fallback={
          <Show when={problem()} fallback={<Column weight={1} align="center" justify="center"><Spinner /></Column>}>
            <EmptyState
              icon="triangle-alert" title="The notes didn't load" description={problem()}
              actions={<Button testTag="retry" onPress={() => { setProblem(''); void reload() }}>Try again</Button>}
            />
          </Show>
        }
      >
        <ListDetail
          weight={1}
          showDetail={!!opened()}
          onDismiss={() => openNote(null)}
          list={
            <Column weight={1}>
              <List
                testTag="notes"
                weight={1}
                dividers
                source={lines}
                templates={[(row) => (
                  <ListRow title={row.text} selected={row.selected} onPress={(r: Line) => openNote(r.id)} />
                )]}
                empty={<EmptyState icon="notebook-pen" title="No notes yet" description="Type one below and tap Add." />}
              />
              <NewNote />
            </Column>
          }
          detail={
            <Show when={opened()}>
              {(n) => (
                <Page title="Note" actions={<IconButton testTag="delete" icon="trash-2" size={44} a11yLabel="Delete" onPress={() => remove(n())} />}>
                  <Scroll weight={1}>
                    <Column padding={16} gap={8}>
                      <Text testTag="note" role="body">{n().text}</Text>
                      <Timestamp at={n().at} style="dateTime" role="small" tone="secondary" />
                    </Column>
                  </Scroll>
                </Page>
              )}
            </Show>
          }
          emptyDetail={<EmptyState icon="notebook-pen" title="Pick a note" />}
        />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Notes } })
```

The SDK's reference is its own README, of the version you installed: `native-ui/node_modules/@iii-dev/native-ui/README.md`.
It is long: search it with `coder::search` for the part you need (**Lists**, **The capability object**, **Pitfalls**).

`scenarios/normal.json`:

```json
{
  "app": { "ns": "demo-notes", "bundle": "../native-ui/dist/native.js", "title": "Notes", "catalog": 3 },
  "clock": "2026-12-28T20:00:00Z",
  "calls": {
    "demo-notes::list": { "return": { "notes": [
      { "id": "2", "text": "Call the dentist on Thursday", "at": 1798484400000 },
      { "id": "1", "text": "Milk", "at": 1798398000000 }
    ] } }
  },
  "steps": [
    { "tap": "Milk" },
    { "expect": { "tag": "note", "text": "Milk" } }
  ]
}
```

`native-ui.mjs` serves the bundle:

```js
// Serves this worker's native app to the iii app: one internal function, `<ns>::native-ui`, whose metadata is
// the descriptor and whose handler serves the bundle that `pnpm --dir native-ui build` wrote.
import { createHash } from 'node:crypto'
import { readFileSync, watchFile } from 'node:fs'

const MAX_BYTES = 1024 * 1024 // the iii app refuses a bigger bundle

export function serveNativeUi(iii, { ns, app, catalog = 1, file = new URL('./native-ui/dist/native.js', import.meta.url) }) {
  const path = `${ns}/native.js`
  const dev = process.env.NATIVE_UI_WATCH === '1' // serve each new build; an open page of the app reloads
  let served = null
  const serve = () => {
    let content
    try {
      content = readFileSync(file, 'utf8')
    } catch {
      return
    }
    const size = Buffer.byteLength(content, 'utf8')
    if (size === 0 || size > MAX_BYTES || content === served?.content) return
    const hash = createHash('sha256').update(content, 'utf8').digest('hex')
    served?.ref.unregister()
    const ref = iii.registerFunction(
      `${ns}::native-ui`,
      async (req) => {
        if (req?.path !== path) throw new Error(`UNKNOWN_NATIVE_UI_ASSET: ${req?.path}`)
        return { content, hash, size }
      },
      {
        description: `Serves the ${ns} worker's app to the iii app`,
        metadata: { internal: true, native_ui: { v: 1, app, bundle: { path, hash, size }, catalog, dev } },
      },
    )
    served = { ref, content }
    console.log(`${ns}::native-ui serves ${path}: ${size} bytes, sha256 ${hash}`)
  }
  serve()
  if (!served) throw new Error('no app to serve: run `pnpm --dir native-ui build` (the bundle must be 1 MiB or less)')
  if (dev) watchFile(file, { interval: 500 }, serve)
}
```

For a new worker, `package.json` and `worker.mjs`:

```json
{
  "name": "demo-notes",
  "private": true,
  "type": "module",
  "scripts": { "start": "node worker.mjs" },
  "dependencies": { "iii-sdk": "0.28.0" }
}
```

```js
// The demo-notes worker: its functions, and its app in the iii app.
import { registerWorker } from 'iii-sdk'
import { serveNativeUi } from './native-ui.mjs'

const NS = 'demo-notes'
const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134', { workerName: NS })

let notes = []
const changed = (id) => void iii.call({ function_id: `${NS}::on-change`, payload: { id } }).catch(() => {})

// Observers of a function receive what its handler returns: the app observes this one to hear of changes.
iii.registerFunction(`${NS}::on-change`, async (change) => change, { description: 'A note was added or removed' })
iii.registerFunction(`${NS}::list`, async () => ({ notes }), { description: 'List the notes' })
iii.registerFunction(
  `${NS}::add`,
  async ({ text } = {}) => {
    if (typeof text !== 'string' || !text.trim()) throw new Error('text is required')
    const note = { id: crypto.randomUUID(), text: text.trim(), at: Date.now() }
    notes = [note, ...notes]
    changed(note.id)
    return note
  },
  { description: 'Add a note' },
)
iii.registerFunction(
  `${NS}::remove`,
  async ({ id } = {}) => {
    notes = notes.filter((n) => n.id !== id)
    changed(id)
    return { removed: true }
  },
  { description: 'Remove a note' },
)

serveNativeUi(iii, {
  ns: NS,
  // title: 1 to 40 characters; icon: a Lucide name; blurb: 1 to 120 characters.
  app: { title: 'Notes', icon: 'notebook-pen', blurb: 'Short notes kept by the demo-notes worker.' },
  catalog: 3, // the same number as defineApp({ catalog }) in native-ui/src/app.tsx
})
```

Pin `iii-sdk` to the engine's version (0.28.0 for an engine 0.28). The demo keeps its notes in memory; a real worker
stores them through the engine's `database` worker, and announces a change after it is written. The skill
`iii/app-skills/claude-code/iii-backend` has that design. When the engine has no `database::*` function, ask whether to
add that worker; on a no, keep them in a file of the worker's own (Node has `node:sqlite`), and say where it is and that
nothing copies it.

## 3. The loop

Install once with `shell::exec { "command": "pnpm", "args": ["install"], "cwd": "<worker>" }`, then build after every
change with `{ "command": "pnpm", "args": ["--dir", "native-ui", "build"], "cwd": "<worker>" }`: it checks the types,
bundles and runs the bundle once. Fix its first error first.

Then, as the skill `ui-simulator` says: `look` at the usual scenario, **look at every picture**, read the widths, fix,
look again. A scenario for each state: nothing yet, slow, never answering, an error, long names and many rows. `run` them
all on `phone`, `tablet` and `desktop`, `dark` and `light`, last.

What goes wrong most in a first version, and only the pictures show:

- The computer's page is the phone's, stretched: one column of 1200 dp, buttons as wide as the window.
- What matters is below what doesn't; a page opens on a title, a count and a paragraph before the first thing to use.
- The same thing said twice: a page's title and a heading under it, a count in words and in a badge.
- An empty, a slow and a failed page that look alike. Each says what it is, and the failed one has a way out.
- A row cut where its difference is (`invoice-2026-0…`): give it two lines (`titleLines`, catalogue 6) or cut the middle.

## Every width

The app gives the page a box and says how wide it is; it doesn't scale it. A person changes that box while the page is
open: turns a phone, opens a fold, drags the edge of a panel. So the layout follows the width, and never the platform.

**Let a component decide first.** These arrange themselves by the room they have, and are right in a panel too:

| For | |
|---|---|
| Things, and what one of them is | `ListDetail`: side by side where there is room, one over the other on a phone, with the way back |
| A page of a few figures, charts and lists | `Tiles` (catalogue 8): `layouts` from a width up |
| Columns of cards | `Lanes`: a board, or one lane at a time |
| A table | `DataGrid`: a table, or a card per row with its first three columns |
| Labels, chips, small buttons | `Row wrap` |

**Then the width.** `iii.env.width` is the box the pages are drawn in, in dp (catalogue 5; 0 on an older app, so treat 0 as
a phone), and `iii.env.windowClass` is `wide` from 720. Both change while the page is open: read them inside the JSX or a
memo, never into a constant at the start.

```tsx
const wide = () => iii.env.width >= 900
<Show when={wide()} fallback={<Column gap={16}><Figures /><Orders /></Column>}>
  <Row gap={24}><Column width={320}><Figures /></Column><Column weight={1}><Orders /></Column></Row>
</Show>
```

- A `Show` on the width builds its side again when it changes: keep what is typed, open or picked in signals outside it.
- Give one child of a `Row` a `weight`, and `maxLines` or a wrap to words from the worker: two texts with neither push
  each other off a phone. No fixed width above 320 without a narrower way.
- Text that is read stays under about 680 dp wide: cap it and leave the rest to something else, or empty.
- What goes away on a phone is one press away there (`iii.ui.actionMenu`, a page of its own), never gone. `look` lists
  what can be pressed at some widths only.
- A finger needs 44 × 44. An `IconButton` is 36 unless it has `size={44}`.
- The keyboard takes a third of a phone: a form's button follows its last field, in a `Scroll` or a `Sheet`.
- All of a `Sheet` scrolls, its buttons too: when it is taller than the page they are out of sight, and nobody knows.
  Keep a form to what fits over the keyboard, and give a calendar a step of its own. Look at the sheet on `iphone` and
  `desktop`, with its longest content.
- A `Page` is a page, or the detail of a `ListDetail`. Anywhere else a computer draws nothing for it.
- `iii.env.platform` is for words ("⌘K"), never for layout: a Mac window can be as narrow as a phone.

## 4. Start it and check the real thing

**Starting, restarting or adding a worker is the person's decision**, every time: ask with `harness::ask`, saying which
project's compose file it goes into and which functions it registers. On a yes:

```
compose::add { "workers": [{ "worker": "path:///work/demo-notes", "scripts": { "run": "node worker.mjs" } }] }
```

The container takes the name of the worker's **folder** (`demo-notes` here), not the one in its `package.json`. Look at
`compose::list` first: one with that name is replaced by yours, without a word. A worker in a folder called `worker` needs
another folder name. Never call `compose::stop`: it stops every project, and Compose itself. One container is
`compose::down { "container": "demo-notes" }`, and `compose::remove { "worker": "demo-notes" }` takes it out of the file.

`compose::add` answers with an `operation_id`, and `compose::operation { "operation_id": "…" }` says how it went. Compose
gives the worker its engine's address in `III_URL`. After a new build, `compose::restart { "container": "demo-notes" }`: the
worker serves the bundle it read when it started. If functions with that prefix were already there
(`engine::functions::list { "prefix": "demo-notes::" }`), another worker has the name: stop and ask.

Then, with the worker running:

1. Call each function the screen calls and give what it answered to `ui-simulator::fits`. An `error` there is a screen that
   breaks for the person and not in your scenarios: fix the scenario, then the screen.
2. `ui-simulator::served { "ns": "demo-notes", "path": "<worker>/scenarios/normal.json" }`: the app takes it, and it is the
   build you tested.

## 5. Tell the person

What the screen shows and does, where it is (the iii app, this engine's **Home**, by its title and icon; not the ADE), and
on which devices you saw it. Say what you didn't see: it was drawn by the simulator, and nobody has opened it on a phone yet. Say
that the worker you added stays in the project's compose file until it is removed.
