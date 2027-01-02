/**
 * The written pages, in Markdown: the same text draws the HTML page and is served as `<slug>.md`. Site links
 * are written from the site's root (`/chart`): the HTML resolves them under the base path, the Markdown
 * makes them absolute. A ```example block names a live example: a preview with its source on the page, the
 * source in the Markdown.
 */

import { CATALOG_VERSIONS, catalog, GROUPS, slugOf } from './catalog'
import { DASHBOARDS, type Dashboard, SECTIONS } from './dashboards'
import { LOOK } from './look'
import { WORKERS } from './workers'

const versions = CATALOG_VERSIONS.map((v) => `| ${v.version} | ${v.title} | ${v.added} |`).join('\n')

export const HOME_MD = `native-ui is how a worker of iii draws its own screens. The worker ships one small script; the iii app draws it with native parts on the phone, the tablet and the computer, and this site draws it in the browser.

- [Getting started](/start): what it is, and the first screen.
- [Components](/catalog): the ${catalog.types.length} parts, each with a page of its own.
- [Dashboards](/dashboards): ${DASHBOARDS.length} whole screens, with their source.
- [Workers](/workers): the screens our own workers ship, running.
- [Playground](/playground): ask for a screen, and an agent builds it in the browser.
- [The iii API](/api): calls, observers, navigation, dialogs, storage.

## Components

${GROUPS.map((g) => `- **${g.title}** (${LOOK[g.id]?.verb.toLowerCase() ?? ''}): ${g.types.map((t) => `[${t}](/${slugOf(t)})`).join(', ')}`).join('\n')}

## Dashboards

${DASHBOARDS.map((d) => `- [${d.name}](/dashboards/${d.id}): ${d.line}`).join('\n')}

## Workers

${WORKERS.map((w) => `- **${w.name}**: ${w.about}`).join('\n')}
`

export const DASHBOARDS_MD = `${DASHBOARDS.length} whole screens, each in one file. The numbers are made up; the layout, the colours and what a press does are what to take from them.

${SECTIONS.map(
  (s) =>
    `## ${s.title}\n\n${s.line}\n\n${DASHBOARDS.filter((d) => d.section === s.id)
      .map((d) => `- [${d.name}](/dashboards/${d.id}): ${d.line} ${d.look}`)
      .join('\n')}`,
).join('\n\n')}
`

export const dashboardMd = (d: Dashboard): string => `${d.line} ${d.look}

\`\`\`example
dash-${d.id}
\`\`\`
`

export const WORKERS_MD = `The page runs the native-ui app each of these workers ships, built from the worker's own folder, over the made-up data its tests use. Nothing is recorded: a press calls the worker's functions, and the page lists each call and event as it goes by.

| Worker | What it does | Its app |
| --- | --- | --- |
${WORKERS.map((w) => `| ${w.name} | ${w.about} | \`${w.id}/native-ui/src/app.tsx\` |`).join('\n')}
`

export const PLAYGROUND_MD = `Say what you want to see and an agent builds it: it reads the catalogue, writes the app, compiles it, runs it and fixes what broke, until the screen is up. All of it happens in the browser tab.

## Where your key goes

The playground asks for a key of Anthropic, OpenAI or DeepSeek. The page keeps it in memory and sends it to that provider only, straight from the browser: this site has no server that takes it, and the page's content policy blocks a request to any other address, ours included. It is gone when the tab closes or reloads.

A key in a browser is still a key to look after. Make one for this alone, in a workspace or a project of its own, with a small budget and a short life, and delete it when you are done. An Anthropic organization with zero data retention can't be called from a browser.

Without a key, the page plays a run whose model side was written in advance, mistakes included. The rest (the loop, the compiler, the app) happens for real. There are four, and each ends on an app that is also here as an example:

\`\`\`example
play-bakery
\`\`\`

\`\`\`example
play-tour
\`\`\`

\`\`\`example
play-aquarium
\`\`\`

\`\`\`example
play-chess
\`\`\`

## What runs in the tab

- **The loop.** A port to TypeScript of the turn loop of iii's harness: the model's turn, its tool calls, their results, the waits between retries, the limits and Stop. The harness itself is a Rust worker on an iii engine, and it doesn't run in a browser.
- **The compiler.** The same Babel transform \`buildNativeUi\` uses, in a Web Worker.
- **The check.** The app runs once in QuickJS, compiled to WebAssembly: the kind of VM a phone runs it in. What it throws goes back to the model.
- **The screen.** The web port of the app's components, as on every page of this site.
`

export const OVERVIEW_MD = `native-ui is how a worker draws its own screens in the iii app. The worker ships a small **TSX** bundle; the app runs it in a sandboxed VM on the device (one VM per worker, no network, no \`eval\`) and draws what it describes with its own native components: Jetpack Compose on Android, SwiftUI on iPhone, iPad and the Mac. The script decides **what** appears; the app decides **how and when**: layout, virtualized lists, gestures, text editing, and the phone, tablet and desktop arrangements.

Every preview on this site runs the real bundle, the exact output of \`buildNativeUi\`, in a Web Worker, and draws it with a web port of the app's components, in the app's colours and type. Calls to the engine go to small fakes, so everything works offline.

## Quick start

A worker keeps its app next to its code:

\`\`\`text
<worker>/native-ui/
  package.json        dependencies: "@iii-dev/native-ui"; devDependencies: "solid-js" (the JSX types), "typescript"
  tsconfig.json       { "extends": "@iii-dev/native-ui/tsconfig.app.json", "include": ["src"] }
  build.mjs           buildNativeUi({ entry: 'src/app.tsx', outfile: 'dist/native.js', ns: '<ns>' })
  src/app.tsx         defineApp({ pages: { root: … } })
\`\`\`

\`\`\`sh
pnpm add @iii-dev/native-ui
pnpm add -D solid-js typescript
\`\`\`

The app is TSX on Solid's fine-grained reactivity: a signal that changes updates exactly the props that read it.

\`\`\`tsx
import { Button, Column, createSignal, defineApp, Page, Text } from '@iii-dev/native-ui'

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
\`\`\`

\`\`\`js
// build.mjs
import { buildNativeUi } from '@iii-dev/native-ui/build'

await buildNativeUi({ entry: 'src/app.tsx', outfile: 'dist/native.js', ns: 'demo' })
\`\`\`

The build bundles the app into one script, checks its size, and runs it once in a QuickJS VM like the device's (the smoke run). The worker serves the bundle; the iii app loads it when someone opens the worker.

## defineApp

\`defineApp({ pages, catalog? })\` declares every page once; \`root\` is required. A page is a component \`(props: { page, params }) => JSX\`, or \`{ component, modal?, fullScreen? }\`. The app mounts a page instance per card of its deck: \`iii.nav.push(name, params)\` stacks one and resolves with the result it leaves with (\`usePage().pop(result)\`), or \`null\` after Back.

\`\`\`tsx
defineApp({
  catalog: 3,
  pages: {
    root: Inbox,
    message: Message,
    compose: { component: Compose, modal: true },
  },
})
\`\`\`

- **Props** come from the catalogue and are typed: enums take their names (\`role="title"\`, \`kind="primary"\`), \`null\` or \`undefined\` is the default. Every component also takes the [common props](/protocol#common-props).
- **Events** are \`on<Event>\` props (\`onPress\`, \`onChange\`, \`onSelect\`…). A handler subscribes the node: the app only sends the events a node subscribed, and only arms the gestures behind them.
- **Slots**: \`children\` is slot 0; the other slots are props named after them (\`actions\`, \`trailing\`, \`detail\`…).
- **Text**: the JSX children of \`Text\`, \`Button\`, \`Badge\`, \`Chip\`, \`Markdown\`, \`Checkbox\` and \`CodeView\` become their text.
- **Lists** keep their items on the host: a [List](/list) has up to four templates whose props bind to item fields.
- Everything outside the tree (calls, navigation, toasts, storage) goes through the [\`iii\` object](/api).

## Catalogue versions

The catalogue is append-only: tags, codes and enum values are never renumbered. \`catalog\` in \`defineApp\` (default 1) is the lowest version the app needs; an iii app with an older catalogue shows "Needs a newer iii app" instead of running it. The SDK warns once when an app uses a piece newer than it declared. Every component page says which version added it.

| Version | | What it added |
| --- | --- | --- |
${versions}

The current catalogue is version ${catalog.catalogVersion}: ${catalog.types.length} components, ${catalog.events.length} events and ${catalog.icons.names.length} icons. Its machine-readable schema is [catalog.json](/catalog.json).

## What the VM has

ECMAScript itself, \`console\`, \`setTimeout\` and \`setInterval\`, \`queueMicrotask\` and \`performance.now()\`. No DOM, \`fetch\`, \`URL\`, \`TextEncoder\`, \`atob\`, \`Intl\`, \`eval\` or \`new Function\`: \`parseUrl(url)\` stands in for \`URL\`, and the host formats what needs a locale (a [Timestamp](/timestamp)). A step that runs past ${catalog.limits.stepBudgetMs} ms stops the app with "stopped responding", so filter with plain substrings and send heavy work to the worker.

## For agents

Every page is also Markdown: add \`.md\` to its address ([chart.md](/chart.md)). [llms.txt](/llms.txt) lists the pages, [llms-full.txt](/llms-full.txt) has all of them in one file, and [catalog.json](/catalog.json) is the canonical schema.
`

export const API_MD = `Everything outside the tree goes through \`iii\`, as a request the app checks. Each one returns a promise; a failed request rejects with an \`IiiError\` whose \`code\` is one of the catalogue's [error codes](/protocol#error-codes).

\`\`\`tsx
import { iii, IiiError } from '@iii-dev/native-ui'
\`\`\`

| | |
| --- | --- |
| \`iii.app\` | \`{ key: 'worker:<ns>', ns }\` |
| \`iii.call(fn, payload?, { timeoutMs? })\` | Calls a function of the app's own namespace. |
| \`iii.on(fn, { args?, filters? }, handler)\` | Observes a function of the app's namespace; returns an unsubscribe. |
| \`iii.nav\` | \`push\`, \`pop\`, \`replace\`, \`popToRoot\` over the pages of \`defineApp\`; from a widget, \`push\` opens the app with the page on top (catalogue 6; before it, a widget's own \`open\` does), within 5 s of a touch on a widget. |
| \`iii.ui\` | \`toast\` (with an action), \`actionMenu\`, \`confirm\`, \`prompt\`, \`focus\`. From a [widget](/widget) the three questions are \`forbidden\`. |
| \`iii.chat\` | \`start(text)\`, \`open(session, { text? })\`: the app's Chat (catalogue 6; the \`text\` of \`open\`, 9). |
| \`iii.mic\` | \`start({ seconds?, chunkMs?, to? })\`: a recording that goes to a function of the worker (catalogue 6). |
| \`iii.files\` | \`pick({ accept?, max?, maxBytes?, preview? })\`: the person's own photos and files, each sent in pieces to a function of the worker (catalogue 11). |
| \`iii.storage\` | \`get\`, \`set\`, \`remove\`, \`keys\`, on the device. |
| \`iii.env\`, \`iii.onEnv\` | The window class, posture, platform, visibility, theme, locale and network; from catalogue 5 the time zone and the pages' box, from 7 the hinge. \`iii.env.catalog\`: the catalogue the app draws, for an app that also runs on older ones. |
| \`iii.clipboard\`, \`iii.openUrl\`, \`iii.share\`, \`iii.saveFile\` | The system's clipboard (\`writeText\`; \`writeFile\` from catalogue 7), browser, share sheet and files. From a [widget](/widget) all but \`writeText\` are \`forbidden\`. |
| \`iii.reportError(err, { fatal? })\` | The log, or the app's failure screen. |

## Calls and observers

\`iii.call(fn, payload?, { timeoutMs? })\` calls a function of the app's own namespace (\`<ns>::…\`, never \`iii::…\` or \`engine::…\`: those are refused before they reach the host, with \`forbidden\`). \`timeoutMs\` defaults to ${catalog.limits.callTimeoutMsDefault.toLocaleString('en-US')} and goes up to ${catalog.limits.callTimeoutMsMax.toLocaleString('en-US')}. Every call can fail or hang: clear a loading state in a \`finally\`.

\`iii.on(fn, { args?, filters? }, handler)\` observes a function: the handler runs with each of its outputs. It returns an unsubscribe function with a \`ready\` promise: observe first, then read the initial state after \`ready\`, and nothing falls between the two.

\`\`\`tsx
const [tickets, setTickets] = createSignal<Ticket[]>([])
const stop = iii.on<Ticket>('kanban::on-change', {}, (t) => setTickets((all) => upsert(all, t)))
await stop.ready
setTickets((await iii.call<{ tickets: Ticket[] }>('kanban::tickets::list')).tickets)
\`\`\`

The hooks wrap both for a component's lifetime: \`useCall(fn, payload?)\` is a Solid resource that calls again when \`payload()\` changes, and \`useObserve(fn, source, handler)\` observes while the scope lives.

\`\`\`example
api-call
\`\`\`

## Navigation

\`iii.nav.push(page, params)\` stacks a page of \`defineApp\` and resolves with what it leaves with: \`usePage().pop(result)\`, or \`null\` after Back. \`usePage().replace(name, params)\` swaps the page's card for another page, \`iii.nav.popToRoot()\` goes home (\`iii.nav.pop(page, result)\` and \`iii.nav.replace(page, name, params)\` take the page explicitly). A page declared \`modal\` shows an X instead of the chevron.

A page keeps its place: left for another tab, or under a page it pushed, it comes back with every Scroll, List and DataGrid where it was, and with what the script changed meanwhile (from the iii app that draws catalogue 6 on). Don't move it to the top when \`iii.env.visible\` turns true.

\`\`\`tsx
const picked = await iii.nav.push('pick', { from: 'today' })
if (picked) setDate(picked as string)

function Pick() {
  const page = usePage()
  return <Button onPress={() => page.pop('2026-11-27')}>Pick today</Button>
}
\`\`\`

\`\`\`example
api-nav
\`\`\`

## Toasts, menus and dialogs

- \`iii.ui.toast(text, kind?)\`: a notice; \`kind\` is \`info\`, \`success\` or \`error\`. It sits above the [Page](/page)'s \`bottom\` (or a Sheet's fixed end) and above the keyboard, never on them.
- \`iii.ui.toast(text, { kind?, action })\` (catalogue 3): a toast with a button, which is a question: it resolves \`true\` when the person taps the action (Undo), \`false\` when the toast goes away.
- \`iii.ui.actionMenu(anchor, { title?, subtitle?, actions })\`: an action sheet on a phone, a menu at the \`anchor\` node (a \`ref\`) on a desktop; each action has a \`label\` and optionally an \`icon\`, \`hint\`, \`checked\` or \`destructive\`. Resolves with the index tapped, or -1 when it was dismissed or, from the iii app that draws catalogue 6 on, went with its page.
- \`iii.ui.confirm({ title, message?, confirm, destructive? })\` resolves \`true\` or \`false\`; \`iii.ui.prompt({ title, message?, initial?, placeholder?, confirm, keyboard?, mono? })\` with the text, or \`null\`.
- \`iii.ui.focus(ref, focused?)\` gives a TextField or a MessageField the focus (or takes it away).
- **A question listens once the hand has rested.** \`confirm\`, \`prompt\`, \`actionMenu\`, \`iii.openUrl\`, \`iii.share\`, \`iii.saveFile\` (which asks on a computer only) and the app's own question about the microphone come at once, over a Sheet too, which stays as it was, but take no press and no key until 500 ms have gone by with none. Until then their buttons are dimmed. So the second tap of a double tap, or a Return meant for a field, answers nothing. It is so from the iii app that draws catalogue 6 on, for a worker's app of any catalogue, and the script does nothing for it.

\`\`\`tsx
async function archive(id: string) {
  move(id, 'archive')
  if (await iii.ui.toast('Archived', { kind: 'success', action: 'Undo' })) move(id, 'inbox')
}
\`\`\`

\`\`\`example
api-ui
\`\`\`

## The Chat

Catalogue 6. \`iii.chat.start(text)\` opens the app's Chat at a new conversation with \`text\` (up to ${catalog.limits.maxChatTextChars.toLocaleString('en-US')} characters) in its field: nothing is sent, the person reads it, changes it and sends it. It may be a stranger's: the app keeps these forms, which its composers, the engine or Claude Code read as more, as words. A \`#file(…)\`, a mention and a \`/skill:…\` get a character nobody sees after their sign; a \`/\`, \`!\` or \`&\` that starts the text, and an \`@\` before a path that leaves the folder or is hidden, an MCP server's resource (\`@demo:doc://notes\`) or an agent (\`@agent-okapi\`), get a backslash before it. Control characters go, and so does U+FFFC, which the composers keep for the place of a pill; a text of nothing else is \`invalid\`. A file of the folder (\`@src/a.ts\`) may still be attached: the agent works there already. Claude Code also obeys some words without a sign, which stay as they are: \`ultracode\` anywhere sets more agents to work, and \`exit\`, \`quit\`, \`:q\` or \`:wq\` as the whole text closes it, so put words of your own around a stranger's. \`iii.chat.open(session)\` opens a conversation that exists; with \`{ text }\` (catalogue 9) the text is in its field, as \`start\`'s, and \`false\` also says that nobody can write in it, while an iii app of an older catalogue rejects with \`unsupported\`. What the person had written there and not sent stays, and \`text\` goes after it. The Chat comes at once, over a Sheet or a menu of the app's own too; only a question of the app's (\`confirm\`, \`prompt\`, \`openUrl\`, \`saveFile\` on a computer, the microphone's) is answered first. A Sheet left open is there again when the person comes back, unless the script closed it. Both resolve \`true\` as soon as the Chat is there, and \`false\` when the environment has no Chat or no such conversation, or the person left the page before the engine answered; \`open\` also when the engine answers with an error, or not within 10 s, and then nothing moves later either. Asked for by a page that isn't on screen, they wait until it is. From a [widget](/widget) they go at once and need a touch of the last 5 s, as \`iii.nav.push\` (letting go of a held button counts too); else they are \`forbidden\`.

\`\`\`example
api-chat
\`\`\`

## The microphone

Catalogue 6. \`iii.mic.start\` asks for the microphone and records, and **the sound goes from the app to a function of the worker, never to the script**: 16-bit mono PCM at 16,000 samples a second, a call each \`chunkMs\` (200 by default). In \`to.args\`, \`$seq\` is the call's number, \`$pcm\` its base64 and \`$last\` true in the last one:

\`\`\`tsx
const recording = await iii.mic.start({
  seconds: 60,
  to: { fn: 'voice::dictation::audio', args: { id, seq: '$seq', pcm16: '$pcm', last: '$last' } },
})
const { reason, seconds } = await recording.done // resolves however it ended, once the worker has all of it
\`\`\`

- The app itself asks the person before the worker's first recording in an environment, and remembers a yes. No button of the question is the default: Return doesn't answer it. The question ends an \`onHold\` with \`cancel\`: they hold the button again to talk.
- It works within 5 s of a touch of the person: a press, a hold, a long press, a choice, a link pressed ([Markdown](/markdown), [HtmlView](/html-view)) or a Page's shortcut that the script got as an event. A choice is what they leave chosen, told once at the end: a Slider let go, a time taken, something dropped. A yes to \`iii.ui.confirm\`, an item taken from \`actionMenu\` and the button of a \`toast\` are touches too, from when they are given. Typing in a field, its submit, a \`prompt\`'s answer, a \`ValueView\`'s edit, a scroll and a focus are none, nor is the end of a hold: \`release\` and \`cancel\` take back the start's. **One touch starts one recording**, and is used up for a widget's \`iii.nav.push\` and \`iii.chat\` too, as it is by a no (\`denied\`) and not by \`busy\`; the app's own Stop, or any change of page (\`iii.nav.push\` too), takes back any touch before it: call it in the handler of the press itself, or right after that yes, never in an effect, in the page just pushed or when another recording ends.
- It rejects with \`denied\` (they or the system said no; the next press may ask again), \`busy\` (a recording runs already), \`forbidden\` or \`unsupported\`.
- \`seconds\` is at most ${catalog.limits.micSecondsMax} (${catalog.limits.micSecondsDefault} by default). \`recording.stop()\` ends it; so do the app's own Stop, leaving the page, a call. \`reason\` is \`stopped\`, \`limit\`, \`left\`, \`interrupted\` or \`failed\`.
- Without \`to\`, the app keeps the sound for up to 10 s until \`recording.sendTo(to)\` says where it goes: record at once, open the worker's session meanwhile.
- A [Waveform](/waveform) with \`source="mic"\` draws it; [Button](/button) and [IconButton](/icon-button) have \`onHold\` to hold and talk.

\`\`\`example
api-mic
\`\`\`

## The person's files

Catalogue 11, for an app that declares any: ask \`iii.env.catalog >= 11\`. \`iii.files.pick\` lets the person choose photos, videos and files in the system's own way, and **a file goes from the app to a function of the worker, never to the script**, which hears its name, its type and its size:

\`\`\`tsx
const { files, refused } = await iii.files.pick({ accept: ['image/*', '.pdf'], max: 10, preview: true })
for (const file of files) {
  await file.sendTo(
    {
      fn: 'notes::file::add',
      args: { upload, name: '$name', size: '$size', data: '$data', offset: '$offset', more: '$more' },
    },
    { onProgress: (part) => setPart(file.id, part) }, // 0 to 1
  )
}
\`\`\`

- It needs a touch of the person of the last 5 s on a page, by the rule of \`iii.mic.start\` above, and uses it up. From a [widget](/widget) it is \`forbidden\`; with a choice open already \`busy\`; in an iii app of an older catalogue \`unsupported\`, with nothing asked.
- \`accept\` has types (\`image/png\`), kinds (\`image/*\`) and endings (\`.pdf\`). \`max\` is 1 by default and at most ${catalog.limits.maxFilesPicked}; \`maxBytes\` ${catalog.limits.maxFileBytes / 1024 / 1024} MiB by default and at most. With \`preview\`, a picture has a small JPEG for an [Image](/image)'s \`src\`.
- Nothing chosen is no error: both lists are empty. \`refused\` says of each file that can't be taken \`why\`: \`too_many\`, \`type\`, \`too_big\` or \`unreadable\`.
- In \`args\`, \`$data\` is the piece (base64 of at most ${catalog.limits.fileChunkBytes / 1024} KiB), \`$offset\` where it begins, \`$more\` whether another follows, \`$last\` whether it is the last, and \`$name\`, \`$mime\`, \`$size\`, \`$width\` and \`$height\` the file's. \`sendTo\` resolves with what the function answered to the last piece.
- After a lost connection it goes on by itself, three times in a row at most; then the next \`sendTo\` to the same \`fn\` and \`args\` goes on from where it was. **A piece may come twice**: the function writes it at its \`$offset\`, or passes over what it has.
- Files pasted into a [MessageField](/message-field) or dropped on it come the same way, with no \`pick\` and no touch (catalogue 13).
- \`file.drop()\` lets one go, also while it is sent (\`cancelled\`). The app keeps ${catalog.limits.maxFilesKept} files or ${catalog.limits.maxFilesKeptBytes / 1024 / 1024 / 1024} GiB for a worker at most, then \`pick\` is \`quota\`.

**Files dropped on a page** are another thing. \`filesTo\` (catalogue 12), on any node, says where they go, and the iii app sends them with its own upload for Storage: whole folders, files over 100 MB, a question for each name that is there, and it goes on after the page is closed. So the address is one of Storage's, \`iii://storage/<bucket>/<folder>/\`, and \`iii.env.sendsFiles\` says whether this worker has it here. Every other worker uses \`iii.files\`.

## Storage

\`iii.storage\` keeps JSON on the device, per environment and worker: \`get\`, \`set\`, \`remove\`, \`keys\`. Keys up to ${catalog.limits.maxStorageKeyChars} characters, values up to ${catalog.limits.maxStorageValueBytes / 1024} KiB, ${catalog.limits.maxStorageBytesPerWorker / 1024} KiB in all (\`quota\`). In the previews it lives in memory.

\`\`\`example
api-storage
\`\`\`

## The environment

\`iii.env\` is reactive in Solid scopes, and \`iii.onEnv(handler)\` hears each change; \`useEnv()\` is the hook. \`windowClass\` is \`compact\` or \`wide\` (the cut is 720 dp), \`posture\` is \`flat\`, \`tabletop\` or \`book\`, \`platform\` is \`android\`, \`ios\`, \`ipados\`, \`macos\` or \`web\` (these previews), then \`visible\`, \`theme\`, \`locale\` and \`online\`. Catalogue 5 adds \`timeZone\`, the device's IANA zone (\`UTC\` from an older host), for the worker to work out days and schedules in, and \`width\` and \`height\`, the box the app's pages are drawn in, in dp (0 from an older host), for a layout the window class doesn't settle. Catalogue 7 adds \`hinge\`, \`{ at, size }\` in dp of that box, from its start side when \`posture\` is \`book\` and from its top when it is \`tabletop\`, for a page laid out on both sides of the fold; \`null\` when nothing bends there. Use \`visible\` to stop work nobody sees. Don't lay [Lanes](/lanes) out from the window class: the host decides from its own width.

\`\`\`example
api-env
\`\`\`

## Clipboard, links, sharing and files

\`iii.clipboard.writeText(text)\` copies. \`iii.openUrl(url)\` always asks the person first, with the address in view, and takes only http, https and mailto (another scheme is refused with \`forbidden\`). \`iii.share\` and \`iii.saveFile\` hand up to 25 MiB to the system.

\`\`\`example
api-clipboard-url
\`\`\`

**A file the worker has** (catalogue 7) goes there by itself, and the script never holds it. \`iii.clipboard.writeFile(file, 'image')\` puts a PNG, JPEG or WebP on the clipboard as a picture, \`writeFile(file, 'text')\` a text, as a page's HTML. It resolves when the file is there: say "Copied" then. \`iii.share({ file, filename })\` and \`iii.saveFile({ file, filename })\` take \`file\` in place of \`data\`, up to ${catalog.limits.maxFileBytes / 1024 / 1024} MiB. \`share\` resolves when the system's sheet is shown, whatever the person does there: never say "Sent". \`file\` is \`{ fn, payload?, key? }\`, as an [Image](/image#notes)'s. All three need a touch of the person on a page of the app in the last 60 s, so the worker may draw the picture first; else they are \`forbidden\`. An iii app that draws an older catalogue answers \`unsupported\` at once; what your app declares doesn't matter, so ask \`iii.env.catalog >= 7\` first. Some iii apps for Android (catalogues 7 to 9) still answer it to an app that declares less than 7: say what the person can do then. They reject with \`cancelled\` when the person stopped one, or a newer copy took its place (nothing happened: say nothing), and with \`too_big\`, \`unsupported\` or what the function failed with.

\`\`\`example
api-files
\`\`\`

## Errors

\`iii.reportError(err)\` writes to the app's log; with \`{ fatal: true }\` it shows the app's failure screen, with Restart. An exception nobody catches does the same.
`

export const EXAMPLES_MD = `Whole screens built from the catalogue, each one app with its own pages, data and fakes. They are the best place to see how the pieces work together: a dashboard that observes live metrics, a board with drag and drop between lanes, a chat that loads older messages as you scroll up, and a settings form.

## Dashboard

\`\`\`example
dashboard
\`\`\`

## Board

\`\`\`example
board
\`\`\`

## Chat

\`\`\`example
chat
\`\`\`

## Settings

\`\`\`example
settings
\`\`\`
`
