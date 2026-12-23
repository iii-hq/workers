---
name: iii-native-ui
description: Gives a worker of the iii engine its own native screen in the iii app (iPhone, iPad, Mac, Android). Use it whenever the user wants a worker (one they have, or one you write for them) to show an app, a screen, a page or a UI in the iii app, wants to see or drive a worker's data from their phone, mentions a "native UI", a "worker app" or @iii-dev/native-ui, or asks why a worker's app does not show up in the iii app's Home. Covers the app (TSX with the iii native UI SDK), its tests, the function that serves it from the worker, hot reload, and a check of what the iii app will see. Finds the engine by itself; nothing to configure.
---

# iii native UI: a worker's own screen in the iii app

A worker can ship a small app that the iii app (iPhone, iPad, Mac, Android) draws with its own native components:

- The worker registers one internal function, `<ns>::native-ui`, where `<ns>` is the prefix of its functions
  (`demo-notes` in `demo-notes::list`). The function's metadata is the **descriptor** (a title, an icon, one line,
  and the bundle's path, sha256 and size); its handler serves the **bundle**, one JavaScript file.
- The iii app lists the engine's functions and shows each valid descriptor as an app in that engine's **Home**: its
  title, its icon and a badge with `<ns>`. Opening it fetches the bundle, checks its sha256 and runs it in a sandbox
  (no DOM, no network, no `fetch`), which describes pages, lists and buttons that the app draws natively.
- The script may only **call and observe the worker's own functions** (`<ns>::…`): everything it shows comes from
  them, and everything it changes goes through them.
- The app is there while the worker is connected to the engine. The device then remembers it ("Start", "Install").

The app is TSX written with the SDK `@iii-dev/native-ui` (Solid signals, `createList`, components such as `Page`,
`List`, `ListRow`, `TextField`, `Button`). The SDK lives in the public repository `github.com/iii-hq/workers`
(`packages/native-ui`) and is not released on npm yet, so step 2 copies it into the worker. A worker **inside that
repository** follows its `docs/sops/native-ui.md` instead (the Rust crate `iii-native-ui` and `build.rs`).

Every command works in bash (3.2 or later) and zsh, on Linux and macOS. Copy each block whole and change only the
lines at its top that say so; values go in single quotes (a `'` inside is written `'\''`).

## What you need

```bash
# Check the tools.
for tool in iii jq node pnpm git; do command -v "$tool" >/dev/null 2>&1 || echo "missing: $tool"; done
v=$(node --version 2>/dev/null); case "$v" in (v[0-9].* | v1[0-9].* | v2[01].*) echo "old: node $v (22 or later)" ;; esac
v=$(pnpm --version 2>/dev/null); case "$v" in ([1-9].*) echo "old: pnpm $v (10 or later)" ;; esac
```

If something is missing or old, tell the user what and how to install it, and install it only when they agree:

- `iii`: `curl -fsSL https://install.iii.dev/iii/main/install.sh | sh` (then `~/.local/bin` must be on `PATH`).
- `jq`: macOS 15 and later ship `/usr/bin/jq`; otherwise `brew install jq`, `sudo apt-get install -y jq` or
  `sudo dnf install -y jq`.
- `node` (22 or later): `brew install node`, or the installer from nodejs.org (Linux packages are often older).
- `pnpm` (10 or later): `npm install -g pnpm`.
- `git`: `xcode-select --install` on macOS, `sudo apt-get install -y git` or `sudo dnf install -y git` on Linux.

## 1. Find the engine

The worker connects to one engine, and the app shows up in that engine's Home in the iii app. Use the first of
these that applies, then keep that engine for the rest of the conversation:

1. **The user named one** (a port, a `ws://` address, a project): use that one only. If it does not answer, say so
   and stop. Never fall back to another engine on your own.
2. Otherwise run the block below. It tries iii's default address, `ws://127.0.0.1:49134`, and keeps it when an engine
   answers there. Else it asks `iii ps --json` for every engine on this machine: one is used; with several, the one
   whose compose project holds the current folder; when any engine did not answer at all, or nothing settles it, it
   lists them for the user.

Do not rely on `III_URL`: the iii app's terminal removes it, and a stray one points elsewhere. Always pass the
address.

```bash
# Find the engine that runs the workers.
NEED=engine::functions::list
HERE=$(pwd -P)  # an engine whose compose project holds this folder is the one, when several answer
probe() {  # prints ok, absent (the engine answers but runs no such function) or why it did not answer
  r=$(iii --no-update-check trigger "$NEED" --engine "$1" --timeout-ms "$2" </dev/null 2>&1 >/dev/null) && { echo ok; return; }
  case "$r" in (*function_not_found*) echo absent; return ;; esac
  r=$(printf '%s\n' "$r" | sed -n '/^Error: /,$p' | sed '1s/^Error: //')
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  r=$(printf '%s\n' "${m:-$r}" | head -1 | cut -c1-160); echo "${r:-no answer}"
}
default=$(probe ws://127.0.0.1:49134 5000)
if [ "$default" = ok ]; then
  echo "engine: ws://127.0.0.1:49134 (the default port)"
elif ! ps=$(iii --no-update-check ps --json </dev/null 2>&1) || ! rows=$(printf '%s\n' "$ps" |
    jq -r '.[] | select(.kind == "engine") | .pid as $p | (.compose_file // "-") as $c
      | ((.ports // []) | if length == 0 then ["-"] else . end)[] | "\($p)\t\(.)\t\($c)"' 2>/dev/null); then
  echo "error: could not list the engines on this machine (iii ps --json): $(printf '%s\n' "$ps" | head -1 | cut -c1-160)"
else
  seen=$(printf '%s\n' "$rows" | while IFS=$'\t' read -r pid port compose; do
      [ -n "$pid" ] || continue
      if [ "$port" = - ]; then r='its port is unknown'
      elif [ "$port" = 49134 ]; then r=$default
      else r=$(probe "ws://127.0.0.1:$port" 10000); fi
      [ "$r" = absent ] || printf '%s\t%s\t%s\t%s\n' "$pid" "$port" "$compose" "$r"
    done | awk -F'\t' '$4 == "ok" { if (!($1 in ok)) print; ok[$1] = 1; next } !($1 in other) { other[$1] = $0 }
      END { for (p in other) if (!(p in ok)) print other[p] }')
  found=$(printf '%s\n' "$seen" | awk -F'\t' '$4 == "ok"')
  unsure=$(printf '%s\n' "$seen" | awk -F'\t' 'NF && $4 != "ok"')
  mine=$(printf '%s\n' "$found" | while IFS=$'\t' read -r pid port compose r; do
    [ -n "$HERE" ] && [ -n "$pid" ] && [ "$compose" != - ] || continue
    case "$HERE/" in ("${compose%/*}/"*) printf '%s\t%s\n' "$port" "$compose" ;; esac
  done)
  if [ -z "$found$unsure" ]; then
    echo "none: no engine on this machine answers $NEED"
  elif [ -z "$unsure" ] && [ "$(printf '%s\n' "$found" | grep -c .)" = 1 ]; then
    printf '%s\n' "$found" | while IFS=$'\t' read -r pid port compose r; do echo "engine: ws://127.0.0.1:$port (compose: $compose)"; done
  elif [ -z "$unsure" ] && [ "$(printf '%s\n' "$mine" | grep -c .)" = 1 ]; then
    printf '%s\n' "$mine" | while IFS=$'\t' read -r port compose; do echo "engine: ws://127.0.0.1:$port (the compose project of this folder: $compose)"; done
  else
    echo "ask: more than one engine could be the one; ask the user which to use:"
    printf '%s\n' "$found" "$unsure" | while IFS=$'\t' read -r pid port compose r; do
      [ -n "$pid" ] || continue
      if [ "$r" = ok ]; then note="answers $NEED"; else note="did not answer: $r"; fi
      if [ "$port" = - ]; then where="engine pid $pid"; else where="ws://127.0.0.1:$port"; fi
      echo "  $where  compose: $compose  ($note)"
    done
  fi
fi
```

- `engine: <address>`: use that address as `ENGINE` below.
- `ask: ...`: show the user the list (address, compose project, and whether it answered) and ask which engine.
  Never pick one yourself: an engine that did not answer in time may be the right one, busy or starting.
- `none: ...`: no engine runs on this machine. Tell the user (the iii app's onboarding, or `iii` itself, sets one
  up) and stop. Do not start engines yourself.
- `error: ...`: the engines on this machine could not be listed. Say so (with the reason) and ask the user for the
  engine's address.

## 2. Lay out the worker

The worker folder holds the worker's own code and, for the app:

```text
<worker>/
  package.json           the worker (iii-sdk); an existing worker keeps its own
  worker.mjs             the worker's functions; an existing worker keeps its own
  native-ui.mjs          serves the app: the <ns>::native-ui function (step 4)
  pnpm-workspace.yaml    the worker, its app and the SDK
  vendor/native-ui/      the SDK, copied by the block below
  native-ui/             the app (step 3)
    package.json  tsconfig.json  tsconfig.test.json  build.mjs  src/app.tsx  test/app.test.ts
    dist/native.js       the bundle, built (not committed)
```

```bash
# Copy the native UI SDK into the worker.
WORKER='<the worker folder>'
REPLACE=''    # 'yes' only after the user agreed to replace a vendor/native-ui that differs (the block says when)
REF=ce68e9d454a4540fd3411a7bf768f936bb697db5    # the SDK with the catalogues up to 6; this skill's templates were built and tested with it
case "$WORKER" in (*'<'*) echo "stopped: fill in WORKER first"; exit 1 ;; esac
mkdir -p -- "$WORKER" || exit 1
ws="$WORKER/pnpm-workspace.yaml"
vendor="$WORKER/vendor/native-ui"
if [ -e "$ws" ] && ! grep -q 'vendor/native-ui' "$ws"; then
  echo "stopped: $ws exists; add native-ui and vendor/native-ui to its packages, and the catalog of"
  echo "  github.com/iii-hq/workers/blob/$REF/pnpm-workspace.yaml to its catalog, then run this block again"; exit 1
fi
src=$(mktemp -d "${TMPDIR:-/tmp}/iii-native-ui.XXXXXX") || exit 1
trap 'rm -rf "$src"' EXIT
git init -q "$src/workers" </dev/null &&
  git -C "$src/workers" remote add origin https://github.com/iii-hq/workers </dev/null &&
  git -C "$src/workers" sparse-checkout set packages/native-ui </dev/null &&
  git -C "$src/workers" fetch -q --depth 1 --filter=blob:none origin "$REF" </dev/null &&
  git -C "$src/workers" checkout -q FETCH_HEAD </dev/null ||
  { echo "stopped: could not download the SDK ($REF) from github.com/iii-hq/workers"; exit 1; }
[ "$(git -C "$src/workers" rev-parse HEAD)" = "$REF" ] || { echo "stopped: the download is not the SDK at $REF"; exit 1; }
sdk="$src/workers/packages/native-ui"
mkdir -p "$src/sdk" && cp -R "$sdk/package.json" "$sdk/README.md" "$sdk/catalog.json" "$sdk/src" "$sdk/scripts" \
  "$sdk/conformance" "$sdk/tsconfig.app.json" "$sdk/tsconfig.test.json" "$src/workers/LICENSE" "$src/sdk/" || exit 1
echo "github.com/iii-hq/workers packages/native-ui at $REF" > "$src/sdk/SOURCE"
if [ ! -e "$vendor" ] && [ ! -L "$vendor" ]; then
  mkdir -p -- "$WORKER/vendor" && cp -R "$src/sdk" "$vendor" || exit 1
  echo "sdk: $vendor (the SDK at $REF)"
elif diff -r -q -x node_modules -- "$vendor" "$src/sdk" >/dev/null 2>&1; then
  echo "sdk: $vendor is already the SDK at $REF"
elif [ "$REPLACE" = yes ]; then
  rm -rf -- "$vendor" && cp -R "$src/sdk" "$vendor" || exit 1
  echo "sdk: $vendor replaced by the SDK at $REF"
else
  echo "stopped: $vendor differs from the SDK at $REF (its SOURCE: $(head -1 "$vendor/SOURCE" 2>/dev/null || echo none))."
  echo "  Replacing it loses those differences, local edits included: ask the user; set REPLACE='yes' only if they agree."
  diff -r -q -x node_modules -- "$vendor" "$src/sdk" 2>&1 | head -10 | sed "s|$src/sdk|<the SDK>|; s|^|  |"
  exit 1
fi
if [ ! -e "$ws" ]; then
  { printf '%s\n' '# The worker, its native app and the SDK copied from github.com/iii-hq/workers.' 'packages:' \
      '  - native-ui' '  - vendor/native-ui' ''
    awk '/^catalog:/ { on = 1; print; next } on && /^[^ ]/ { on = 0 } on && NF' "$src/workers/pnpm-workspace.yaml"
    printf '%s\n' '' '# esbuild installs its binary in a postinstall script.' 'allowBuilds:' '  esbuild: true' \
      'onlyBuiltDependencies:' '  - esbuild'
  } > "$ws" || exit 1
fi
echo "workspace: $ws"
```

The block fetches one fixed commit of the SDK (`REF`, the one this skill's templates were built and tested with) and
checks that it got it. Commit `vendor/native-ui` with the worker (its `SOURCE` names the commit; keep its
`LICENSE`), and ignore `node_modules/` and `native-ui/dist/` in git. Run again, the block leaves an identical folder
alone (its `node_modules/` from `pnpm install` aside) and never replaces one that differs (an older SDK, or edits) unless the user agreed (`REPLACE='yes'`).

## 3. Write the app

Before writing, read `vendor/native-ui/README.md`: its **Components** (every component and its props), **Lists**,
**The capability object** (`iii.call`, `iii.on`, `iii.nav`, `iii.ui`, `iii.storage`…) and **Pitfalls**. The files
below are a complete app: a list of notes, a field and a button. Write them with your file tools, then replace every
`demo-notes` with the worker's namespace and the rest with what the user asked for.

`native-ui/package.json`:

```json
{
  "name": "demo-notes-native-ui",
  "private": true,
  "type": "module",
  "scripts": {
    "build": "tsc --noEmit && node build.mjs",
    "watch": "node build.mjs --watch",
    "test": "vitest run"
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

`native-ui/tsconfig.json` (the app, with exactly the sandbox's globals) and `native-ui/tsconfig.test.json` (the tests,
in Node):

```json
{ "extends": "@iii-dev/native-ui/tsconfig.app.json", "include": ["src"] }
```

```json
{ "extends": "@iii-dev/native-ui/tsconfig.test.json", "include": ["test"] }
```

`native-ui/build.mjs` (it type-checks nothing: `pnpm build` runs `tsc` first):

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
  Button, createList, createSignal, defineApp, EmptyState, iii, List, ListRow, onMount, Page, Row, TextField,
} from '@iii-dev/native-ui'

interface Note { id: string; text: string; when: string }

const notes = createList<Note>({ key: 'id' })

// Worker data is checked entry by entry: one bad entry is skipped, never the whole list.
function toNotes(value: unknown): Note[] {
  const list = (value as { notes?: unknown } | null)?.notes
  if (!Array.isArray(list)) return []
  return list.flatMap((n) =>
    n && typeof n.id === 'string' && typeof n.text === 'string'
      ? [{ id: n.id, text: n.text, when: typeof n.when === 'string' ? n.when : '' }]
      : [],
  )
}

async function reload() {
  try {
    notes.set(toNotes(await iii.call('demo-notes::list', {}, { timeoutMs: 10_000 })))
  } catch (err) {
    iii.ui.toast(`Couldn't load the notes: ${(err as Error).message}`, 'error')
  }
}

function Notes() {
  const [text, setText] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const add = async () => {
    if (!text().trim() || busy()) return
    setBusy(true)
    try {
      await iii.call('demo-notes::add', { text: text().trim() }, { timeoutMs: 10_000 })
      setText('')
      await reload()
    } catch (err) {
      iii.ui.toast(`Couldn't add the note: ${(err as Error).message}`, 'error')
    } finally {
      setBusy(false)
    }
  }
  onMount(() => {
    // Observe first, then read: no change is missed in between.
    const stop = iii.on('demo-notes::on-change', {}, () => void reload())
    void stop.ready.then(reload, reload)
  })
  return (
    <Page
      title="Notes"
      bottom={
        <Row gap={8} padding={[8, 12]}>
          <TextField testTag="text" weight={1} placeholder="A note" value={text()} onChange={setText} onSubmit={add} />
          <Button testTag="add" kind="primary" enabled={!busy()} onPress={add}>Add</Button>
        </Row>
      }
    >
      <List
        testTag="notes"
        weight={1}
        dividers
        source={notes}
        templates={[(row) => <ListRow title={row.text} subtitle={row.when} icon="notebook-pen" />]}
        empty={<EmptyState icon="notebook-pen" title="No notes yet" description="Type one below and tap Add." />}
      />
    </Page>
  )
}

defineApp({ pages: { root: Notes } })
```

`native-ui/test/app.test.ts` (the SDK's test host runs the built bundle as the iii app would, with the worker's
functions faked by `calls`):

```ts
import { readFileSync } from 'node:fs'
import { createTestHost } from '@iii-dev/native-ui/testing'
import { expect, test } from 'vitest'

// `pnpm build` first: the tests load the bundle the iii app would load.
const bundle = readFileSync(new URL('../dist/native.js', import.meta.url), 'utf8')

test('lists the notes and adds one', async () => {
  const notes = [{ id: '1', text: 'First', when: '2026-01-01 10:00' }]
  const host = await createTestHost({
    bundle,
    ns: 'demo-notes',
    calls: {
      'demo-notes::list': () => ({ notes }),
      'demo-notes::add': (payload) => {
        const { text } = payload as { text: string }
        notes.unshift({ id: '2', text, when: '2026-01-01 10:05' })
        return notes[0]
      },
    },
  })
  await host.mount('root')
  await host.tick(10)
  expect(host.keys('notes')).toEqual(['1'])
  await host.type('text', 'Second')
  await host.press('add')
  await host.tick(10)
  expect(host.keys('notes')).toEqual(['2', '1'])
})

test('a bad entry is skipped and a call that hangs ends in a toast', async () => {
  const host = await createTestHost({
    bundle,
    ns: 'demo-notes',
    calls: {
      'demo-notes::list': () => ({ notes: [{ id: '1', text: 'Kept' }, { id: 2 }] }),
      'demo-notes::add': () => new Promise(() => {}),
    },
  })
  await host.mount('root')
  await host.tick(10)
  expect(host.keys('notes')).toEqual(['1'])
  await host.type('text', 'Never answered')
  await host.press('add')
  await host.tick(10_000)
  expect(host.toasts.at(-1)?.text).toMatch(/Couldn't add the note/)
})
```

What the sandbox and the iii app hold every app to (the README's Pitfalls has more):

- `defineApp({ pages: { root, … } })` once; `root` is the page the app opens, the others are pushed with `iii.nav`.
  An app that uses a newer catalogue says it in `defineApp({ catalog: N, … })` and the worker serves `catalog: N`
  (step 4): the same number on both sides, the lowest that holds what the app uses. 2: `Markdown`, `Lanes`, `hue`,
  drag and drop, `listFill`. 3: `Stat`, `Chart`, `Gauge`, `Meter`, `Timestamp`, `Checkbox`, `CodeView`, `Avatar`,
  `Steps`, `Waveform`. 4: `Stat.chart` and `Chart.curve` on a page (Home widgets carry their own). 5, time and data:
  `Countdown`, `Timeline`, `Dial`, `HeatGrid`, `Slider`, `TimePicker`, `Sentence`, `DataGrid`, `ValueView`, `Diff`,
  `Treemap`, `Flow`. 6, media and gestures: `Video`, `HtmlView`, `Image`'s `file`, `region`, `point`, `zoom`
  and `anchor`, `Markdown.images`, `Scroll.snap`, `Text.size`, `TextField.role`, `ListRow`'s `subtitleTone` and
  `titleLines`, `CodeView.numbers`, `Timestamp.size`, `muted` on a `Timeline`'s track and its `nowLabel`,
  `DataGrid.checked`, `Diff kind="words"`, `Chart`'s `ahead` and `zeros`, `Meter.tones`, `onHold` and `keys` on a
  button, `Page.shortcuts`, `iii.chat`, `iii.mic`. An older iii app shows "Needs a newer iii app" instead of the app.
  The SDK copied in step 2 has the catalogues up to `catalogVersion` in `vendor/native-ui/catalog.json`: for a piece
  of a later one, put a newer commit of iii-hq/workers that has it in `REF` and run that block again.
- A screenshot, a recording or a published page the worker has goes as a **file** (`Image.file`, `Video.src`,
  `HtmlView.src`: `{ fn, payload, key }`), never as base64 through the script: the iii app calls `fn` with `payload`
  plus `{ offset, length }`, in any order, and reads `{ data, size, mime }` (`data` in base64, `size` the whole
  file's). `payload` comes from a device: check that the path it names stays in its folder. With a `key` (a hash) the
  app keeps the bytes for days, told by `fn`, `payload` and `key`: leave it out for a picture that shows private
  things. `iii.mic` sends sound to a function of the worker the same way, without the script seeing it.
- An `HtmlView` shows a page in a sealed box: it opens no connection, so what it needs is in it. Never count on the person
  typing there (on Android it takes no text): taps are fine, and what the person writes goes in a `TextField`.
- `region` (a picture) and `at` (a Video) set to the value they had go out again only when the app listens to
  `onRegion` (`onTime`) and a signal of its own holds it: `createSignal(null, { equals: false })`.
- No DOM, network, `fetch`, `URL`, `TextEncoder`, `Intl` or `eval`. Anything outside the screen goes through `iii`,
  and data comes from the worker's functions. Compute the strings a row shows in the worker or the script: the app
  formats nothing but times.
- Times go as instants (epoch ms: `Timestamp.at`, `ListRow.time`, `Countdown.until`, a `Timeline`'s marks) and the
  iii app writes them, in the person's locale and zone, and moves what follows the clock by itself. The VM has no
  time zones: a day's start or "Friday 09:00" comes from the worker, given `iii.env.timeZone`.
- Long lists are `List` with `createList` (keys unique: pass repeated data through `lastPerKey`), never a `For` of
  a thousand rows.
- Every call can fail or hang: pass `timeoutMs`, catch, and leave the screen usable (a toast, the button back).
- A button that takes another's place under the finger ("Delete" turned into "Sure?", the next item's "Approve") must
  not take the tap meant for the one before: ignore presses in its first 400 ms, and act on what was shown when the
  finger came down (keep that item's id with the button), never on what is current when the handler runs.
- A Home widget can't ask the person anything: `iii.ui.confirm`, `actionMenu` and `prompt`, `iii.openUrl`, `iii.share`
  and `iii.saveFile` from one are `forbidden` (Home draws no dialog). Open a page that asks (the `Widget`'s `open`, or
  `iii.nav.push` in an app of catalogue 6), or ask on the button itself, with a second press.
- Never build a regex from user text in the script (a slow one stops the app for good): filter with a substring,
  or let the worker do it.
- The script decides **what** appears and the iii app decides **how** (phone, tablet, Mac): no layout per device.
- Icons (the app's own in step 4, and every `icon=` in the app) are names from the `ICONS` list of the check block
  in step 5: both iii apps draw those. Any other name shows a placeholder (a puzzle piece or a square), as an older
  iii app does for the ten that came with catalogue 6 (`arrow-down-to-line`, `audio-lines`, `book-open`,
  `chart-no-axes-column-increasing`, `folder-x`, `message-circle-question-mark`, `message-square-plus`, `mic`,
  `pen-line`, `wrench`).

## 4. Serve it from the worker

`native-ui.mjs`, next to the worker's code, serves whatever `native-ui/dist/native.js` holds:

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

For a new worker, `package.json` and `worker.mjs` (an existing JavaScript or TypeScript worker keeps its own and only
adds the `serveNativeUi` call, after its functions):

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
const engine = process.argv[2]
if (!engine) {
  console.error('usage: node worker.mjs ws://127.0.0.1:<port>')
  process.exit(2)
}
const iii = registerWorker(engine, { workerName: NS })

// The functions the app calls and observes: only `demo-notes::…`.
const notes = []
// Observers of a function receive what its handler returns: the app observes this one to hear of changes.
iii.registerFunction(`${NS}::on-change`, async (change) => change, { description: 'A note was added' })
iii.registerFunction(`${NS}::list`, async () => ({ notes }), { description: 'List the notes' })
iii.registerFunction(
  `${NS}::add`,
  async ({ text } = {}) => {
    if (typeof text !== 'string' || !text.trim()) throw new Error('text is required')
    const when = new Date().toLocaleString('sv-SE', { dateStyle: 'short', timeStyle: 'short' }) // 2026-01-31 09:05
    const note = { id: String(Date.now()), text: text.trim(), when }
    notes.unshift(note)
    void iii.call({ function_id: `${NS}::on-change`, payload: { added: note.id } }).catch(() => {})
    return note
  },
  { description: 'Add a note' },
)

serveNativeUi(iii, {
  ns: NS,
  // title: 1 to 40 characters; icon: one of the ICONS of the check block (step 5); blurb: 1 to 120 characters.
  app: { title: 'Notes', icon: 'notebook-pen', blurb: 'Short notes kept by the demo-notes worker.' },
  catalog: 1, // the same number as defineApp({ catalog }) in native-ui/src/app.tsx (1 when it says none)
})
```

Pin `iii-sdk` to the engine's version: `0.28.0` for an engine 0.28, `0.27.0` for an engine 0.27 (`iii --version`
prints the CLI's, which is usually the engine's).

The demo keeps its notes in memory to stay small. A real worker stores them through the engine's `database` worker
(never a driver of its own), registers its change event with `private: true` so that only it can announce a change,
and calls the event after the write is committed, with the id and a revision: the `iii-backend` skill covers that
design.

**A worker in another language** registers the same function with its own iii SDK: the id `<ns>::native-ui`;
metadata `{"internal": true, "native_ui": {"v": 1, "app": {"title", "icon", "blurb"}, "bundle": {"path":
"<ns>/native.js", "hash": <sha256 of the bundle's UTF-8 bytes, lowercase hex>, "size": <bytes>}, "catalog": 1,
"dev": false}}`; the handler answers `{"path": "<ns>/native.js"}` with `{"content", "hash", "size"}` and fails any
other path with `UNKNOWN_NATIVE_UI_ASSET: <path>`. Register it again (same id, new hash) whenever the bundle
changes. The app itself is still built with Node (step 5).

## 5. Build, test, start, check

```bash
# Build and test the app.
WORKER='<the worker folder>'
case "$WORKER" in (*'<'*) echo "stopped: fill in WORKER first"; exit 1 ;; esac
pnpm --dir "$WORKER" install || { echo "stopped: pnpm install failed in $WORKER"; exit 1; }
pnpm --dir "$WORKER/native-ui" build || { echo "stopped: the app does not build (above: the first error)"; exit 1; }
pnpm --dir "$WORKER/native-ui" test || { echo "stopped: the app's tests fail"; exit 1; }
echo "built: $WORKER/native-ui/dist/native.js"
```

`build` type-checks the app, bundles it (it fails above 256 KiB) and runs it once in the SDK's test host, so a
bundle that would not start in the iii app is never written. Fix every error before going on.

**Starting, stopping or restarting a worker is the user's decision**, every time. First see what already runs under
the namespace on that engine:

```bash
# See what runs under the namespace.
ENGINE='<the engine address>'
NS='<the worker namespace: the part before :: in its functions>'
case "$ENGINE$NS" in (*'<'*) echo "stopped: fill in ENGINE and NS first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-native-ui.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms 15000 </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
out=$(iii_ engine::functions::list '{"include_internal": true}') || { echo "error: $(why "$out")"; exit 1; }
printf '%s\n' "$out" | jq -r --arg ns "$NS" '[.functions[]? | select(.function_id | startswith($ns + "::"))] as $f
  | if ($f | length) == 0 then "free: nothing on this engine registers \($ns)::..." else
      "taken: \($f | length) function(s) under \($ns)::, registered by "
        + ([$f[] | .worker_name // "an unnamed worker"] | unique | join(", ")), ($f[:20][] | "  \(.function_id)"),
      (if ($f | length) > 20 then "  ..." else empty end) end'
```

Then ask the user, saying exactly what would happen. For example: "Start the worker now? I would run
`node worker.mjs 'ws://127.0.0.1:49134'` in `<the worker folder>` in the background; it registers `demo-notes::list`,
`demo-notes::add`, `demo-notes::on-change` and `demo-notes::native-ui` on that engine and runs until stopped."

- **`free:`**: on a yes, start it as a **background command** from the worker folder,
  `node worker.mjs '<the engine address>'`. It is now a worker you started: say so, and stop it only when the user
  asks or agrees (when they are done, ask).
- **`taken:`**: something already answers under that namespace: most often the user's running copy of this worker,
  sometimes another worker using the same name. Say which (`registered by …`) in the question. A second copy would
  answer the same functions (calls split between the two) and its `<ns>::native-ui` would replace the app. The
  usual way is that the user restarts their own worker, the way they run it, so that it serves the app. **Never stop,
  restart or replace a worker you did not start**, and never start a second copy without a clear yes to exactly
  that.

When the worker runs (yours or the user's), check what the iii app will find:

```bash
# Check the app as the iii app sees it.
ENGINE='<the engine address>'
NS='<the worker namespace: the part before :: in its functions>'
case "$ENGINE$NS" in (*'<'*) echo "stopped: fill in ENGINE and NS first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-native-ui.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms 15000 </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
sha256() { if command -v sha256sum >/dev/null 2>&1; then sha256sum; else shasum -a 256; fi | cut -d' ' -f1; }
IFS= read -r -d '' ICONS <<'END_OF_ICONS' || true
activity anchor app-window archive arrow-big-up arrow-down arrow-down-right arrow-down-to-line arrow-down-up
arrow-down-wide-narrow arrow-left arrow-left-right arrow-right arrow-up arrow-up-down arrow-up-narrow-wide
arrow-up-right at-sign atom audio-lines badge-check ban bell bell-ring binary bird book-open bot box boxes braces
brain bug building cable calendar calendar-clock camera case-sensitive cat chart-area chart-column chart-line
chart-no-axes-column-increasing chart-pie check chevron-down chevron-left chevron-right chevron-up chevrons-up-down
circle circle-alert circle-check circle-dashed circle-dot circle-minus circle-pause circle-play circle-plus
circle-question-mark circle-stop circle-x clipboard-paste clock clock-arrow-up cloud cloud-upload code coffee
columns-2 columns-3 command container contrast copy corner-down-left corner-down-right corner-left-up cpu crown
database database-zap dog dot download ellipsis ellipsis-vertical ethernet-port external-link eye eye-off fan
feather file file-archive file-audio file-code file-diff file-key file-plus file-text file-video files film fish
flag flame flask-conical folder folder-git-2 folder-open folder-plus folder-tree folder-x fullscreen funnel
gallery-horizontal-end gamepad-2 gauge gem ghost git-branch git-commit-horizontal git-compare git-fork git-graph
git-merge git-pull-request globe gpu grip-horizontal grip-vertical hand hard-drive hash heart hexagon history
hourglass house image image-plus inbox infinity info kanban key key-round keyboard keyboard-off laptop layers
layout-dashboard layout-grid leaf link link-2 list list-checks list-filter list-plus list-restart list-todo
list-tree loader-circle lock lock-keyhole log-in log-out mail maximize maximize-2 memory-stick message-circle
message-circle-question-mark message-square message-square-more message-square-plus messages-square mic microchip
milestone minimize minimize-2 minus monitor moon more-horizontal mountain mouse-pointer-click move music network
notebook-pen option orbit palette panel-bottom panel-left panel-left-close panel-left-open panel-right
panel-right-close panels-top-left paperclip pause pen-line pencil pin pin-off play plug plus power puzzle radar redo
refresh-cw regex reply rocket rotate-ccw rotate-cw route rows-2 rows-3 satellite save scaling scan scissors
scroll-text search send server settings share share-2 shield shield-check shield-off signal-high sliders-horizontal
sparkles sprout square square-check square-plus square-split-horizontal square-terminal star sun table table-2
table-properties tag target tent terminal text-cursor-input text-wrap thermometer thumbs-down thumbs-up ticket timer
toggle-left trash trash-2 trees trending-down trending-up triangle triangle-alert type undo undo-2 unlink unplug
upload user user-plus user-round users users-round volume-2 volume-x wand-sparkles waves-horizontal waypoints
whole-word wifi wifi-off wrench x zap zoom-in zoom-out
END_OF_ICONS
IFS= read -r -d '' RULES <<'END_OF_RULES' || true
def text($n): type == "string" and (gsub("\\s"; "") | length) > 0 and length <= $n;
def whole: type == "number" and (tojson | test("^[0-9]+$"));
[$icons | splits("\\s+") | select(length > 0)] as $known
| (.metadata.native_ui // null) as $u | ($u.bundle // {}) as $b
| if ($ns | test("^[a-z0-9][a-z0-9_-]{0,63}$") | not) then "problem: the namespace \($ns) must be a-z 0-9 _ -, up to 64"
  else empty end,
  if ($u | type) != "object" then "problem: metadata.native_ui is missing" else
    (if ($u | has("v") | not) or ($u.v | whole and . == 1) then empty
     else "problem: v is \($u.v | tojson); it must be the number 1" end),
    (if ($u.app.title | text(40)) then empty else "problem: app.title must be 1 to 40 characters" end),
    (if ($u.app.blurb | text(120)) then empty else "problem: app.blurb must be 1 to 120 characters" end),
    (if ($b.path | type == "string" and test("^[a-z0-9._/-]{1,512}$") and endswith(".js")
        and (split("/")[0] == $ns) and (any(split("/")[]; . == "..") | not))
     then empty else "problem: bundle.path must be \($ns)/<name>.js, in a-z 0-9 . _ / -, without .." end),
    (if ($b.hash | type == "string" and test("^[0-9a-f]{64}$")) then empty
     else "problem: bundle.hash must be a sha256 in lowercase hex" end),
    (if ($b.size | whole and . <= 1048576) then empty
     else "problem: bundle.size must be a whole number of bytes, 0 to 1048576" end),
    (if ($u | has("catalog") | not) or ($u.catalog | whole and . >= 1) then empty
     else "problem: catalog must be a whole number, 1 or more" end),
    (if ($u.app.icon | type == "string" and test("^[a-z0-9]+(-[a-z0-9]+)*$") | not)
     then "note: app.icon is not a Lucide name; the iii app draws a puzzle piece"
     elif ($u.app.icon | IN($known[]) | not)
     then "note: app.icon \($u.app.icon) is not one of the ICONS both iii apps draw; it shows as a puzzle piece"
     else empty end),
    (if .metadata.internal == true then empty else "note: metadata.internal is not true; make the function internal" end),
    (if (.namespace // "default") == "default" then empty
     else "note: registered in the namespace \(.namespace); the iii app shows only the default one's" end)
  end
END_OF_RULES
out=$(iii_ engine::functions::list '{"include_internal": true}') || { echo "error: $(why "$out")"; exit 1; }
d=$(printf '%s\n' "$out" | jq -c --arg id "$NS::native-ui" '[.functions[]? | select(.function_id == $id)] | .[0] // empty')
[ -n "$d" ] || { echo "none: no $NS::native-ui on this engine; is the worker running, connected to $ENGINE?"; exit 1; }
found=$(printf '%s\n' "$d" | jq -r --arg ns "$NS" --arg icons "$ICONS" "$RULES") ||
  { echo "error: could not read the descriptor"; exit 1; }
[ -z "$found" ] || printf '%s\n' "$found"
case "$found" in (*problem:*) echo "stopped: the iii app would not show this app; fix the problems above"; exit 1 ;; esac
printf '%s\n' "$d" | jq -r '.metadata.native_ui | "app: \(.app.title) (icon \(.app.icon), catalog \(.catalog // 1)"
  + "\(if .dev then ", dev: reloads while open" else "" end)): \(.app.blurb)"'
asset=$(printf '%s\n' "$d" | jq -r .metadata.native_ui.bundle.path)
want=$(printf '%s\n' "$d" | jq -r .metadata.native_ui.bundle.hash)
wanted=$(printf '%s\n' "$d" | jq -r .metadata.native_ui.bundle.size)
b=$(iii_ "$NS::native-ui" "$(jq -nc --arg p "$asset" '{path: $p}')") ||
  { echo "stopped: $NS::native-ui did not serve $asset: $(why "$b")"; exit 1; }
got=$(printf '%s\n' "$b" | jq -j '.content // ""' | sha256)
bytes=$(printf '%s\n' "$b" | jq -j '.content // ""' | wc -c | tr -d ' ')
[ "$got" = "$want" ] && [ "$bytes" = "$wanted" ] ||
  { echo "stopped: the bundle served ($bytes bytes, sha256 $got) is not the one described ($wanted bytes, sha256 $want)"; exit 1; }
printf '%s\n' "$b" | jq -j '.content // ""' | grep -q __vm_receive ||
  { echo "stopped: $asset is not a native UI bundle; build it with @iii-dev/native-ui/build"; exit 1; }
printf '%s\n' "$b" | jq -r --arg icons "$ICONS" '[$icons | splits("\\s+") | select(length > 0)] as $known
  | [.content // "" | scan("icon\\s*:\\s*\"([a-z0-9-]+)\"") | .[0] | select(IN($known[]) | not)] | unique
  | if length > 0 then "note: the app uses icons the iii apps lack (drawn as a square): \(join(", "))" else empty end'
echo "bundle: $asset, $bytes bytes, sha256 matches"
echo "ok: the iii app lists this app in the Home of $ENGINE while the worker runs"
```

## 6. Change it while the app is open

For a quick loop with the user watching on their phone, run both of these as background commands from the worker
folder, instead of the plain `node worker.mjs`. Ask first, as in step 5: this means stopping the worker you started
there (a worker the user runs is theirs to restart this way, or not):

- `pnpm --dir native-ui watch` rebuilds `dist/native.js` on every change to the app;
- `NATIVE_UI_WATCH=1 node worker.mjs '<the engine address>'` serves each new build, with `dev: true`.

While a page of the app is open, the iii app asks for the descriptor every 1.5 s and reloads the app when its hash
changes (the pages' state starts over). `watch` skips the type check: run the build block again before you call the
work done, and when the user is done iterating, ask before you stop the two (and before starting the worker again
without `NATIVE_UI_WATCH`).

## 7. Tell the user

Say what the app shows and does, and where to find it: in the iii app, the environment of this engine, **Home**
(and its Apps view), by its title and icon with the `<ns>` badge; a long press adds it to the toolbar. It is there
while the worker runs: when it stops, the app stays listed as "Start" or "Install". If you started the worker, say so
and that it stops with this session or when asked. How it keeps running (the engine's compose file, a service, a
terminal) is the user's choice: ask, and never change the engine's configuration on your own.

## When something fails

| Output | What to do |
|---|---|
| `missing: ...` or `old: ...` | Tell the user how to install it (top of this skill); go on once it is there. |
| `ask: ...` | Ask the user which engine; never guess, even when only one of them answered. |
| `none: no engine on this machine answers` | No engine runs here. Tell the user and stop. |
| `error: could not list the engines` | Tell the user, with the reason, and ask for the engine's address. |
| `stopped: ... pnpm-workspace.yaml exists` | The worker already is a pnpm workspace: add the two packages and the catalog to it as the message says. |
| `stopped: could not download the SDK` | No network, or no `git`: tell the user. |
| `stopped: the download is not the SDK at ...` | The commit fetched is not the pinned one: tell the user; do not copy anything by other means. |
| `stopped: ... vendor/native-ui differs from the SDK` | Show the user the differences it lists and ask; set `REPLACE='yes'` only on their yes. |
| `taken: ...` | Something already registers that namespace: tell the user who, and let them decide (step 5). Never stop or replace it yourself. |
| `stopped: the app does not build` | Read the first error above it (a type error, a size over 256 KiB, a smoke run that failed) and fix the app. |
| `none: no <ns>::native-ui on this engine` | The worker is not running, runs against another engine, or failed at start (read its output: `no app to serve` means build first). |
| `problem: ...` | The iii app would reject the descriptor: fix what it names in `serveNativeUi`'s `app`, `ns` or `catalog`. |
| `note: ... icon` | Pick a name from `ICONS` in the check block; the app still opens. |
| `stopped: the bundle served ... is not the one described` | The bundle changed while checking (run the check again) or the function serves another file. |
| `error: Timed out waiting for the engine` | The engine is not running at that address. Tell the user; do not use another engine on your own. |
