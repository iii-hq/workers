#!/usr/bin/env node
/**
 * conformance/apps/*.tsx → conformance/*.json, by running each flow in the
 * test harness.
 *
 *   node scripts/gen-conformance.mjs          write the files
 *   node scripts/gen-conformance.mjs --check  exit 1 when they are stale
 *
 * Each file is one flow, self-describing, for the hosts to replay in their
 * own unit tests: `toVm` and `fromVm` are the exact json-v0 messages of each
 * direction, `order` interleaves them (`order[i]` says which list the i-th
 * message of the transcript comes from), `tree` is the host's tree of every
 * card and mounted widget at the end, `host` what else the host did (writes it dropped, toasts,
 * menus). `designExamples` names the §5.7 strings the flow reproduces;
 * design-examples.json holds those strings with their decoded form.
 */

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeUi } from '../src/build.mjs'
import { createDecoder, createTestHost } from '../src/testing/index.mjs'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')

const STARTED = {
  session_id: 's1',
  url: 'about:blank',
  headless: true,
  preview: false,
  timestamp: 1761151200000,
}

/** The §5.7 strings (json-v0), exactly as the design writes them. */
export const DESIGN_EXAMPLES = [
  {
    id: 'counter.ready',
    dir: 'fromVm',
    message:
      '[[23,{"sdk":"0.1.0","catalog":1,"features":["ops.json.v0","list.splice.v1","text.handshake.v1","remote-screen.v1","widget.v1"],"pages":[{"name":"root","modal":false,"fullScreen":false}]}]]',
  },
  {
    id: 'counter.init',
    dir: 'toVm',
    message:
      '[[1,{"catalog":1,"features":["ops.json.v0","list.splice.v1","text.handshake.v1","remote-screen.v1","widget.v1"],"host":"android 0.1.0","engine":"quickjs-ng 0.17.0","app":{"key":"worker:demo","ns":"demo"},"env":{"windowClass":"compact","posture":"flat","platform":"android","visible":true,"theme":"dark","locale":"en-US","online":true}}],[6,1,"root",{}]]',
  },
  {
    id: 'counter.mount',
    dir: 'fromVm',
    message:
      '[[1,1,40],[2,1,16,"Demo"],[1,2,1],[2,2,16,12],[2,2,8,16],[1,3,10],[2,3,16,"Count 0"],[2,3,17,7],[3,2,0,0,3],[1,4,20],[2,4,16,"Add"],[2,4,17,1],[2,4,2,2],[3,2,0,1,4],[3,1,0,0,2],[7,1,1]]',
  },
  { id: 'counter.press', dir: 'toVm', message: '[[2,4,1,[]]]' },
  { id: 'counter.update', dir: 'fromVm', message: '[[2,3,16,"Count 1"]]' },
  {
    id: 'list.mount',
    dir: 'fromVm',
    message:
      '[[1,10,30],[2,10,16,"id"],[1,11,31],[2,11,16,{"$item":"title"}],[2,11,17,{"$item":"url"}],[2,11,21,true],[2,11,2,6],[3,10,1,0,11],[8,10,0,0,[{"id":"s1","title":"Example Domain","url":"example.com"},{"id":"s2","title":"iii","url":"iii.dev"}]]]',
    excerpt: 'The ops of the List; in a whole message the List is then attached (here [7,1,10], the root of page 1).',
  },
  { id: 'list.press', dir: 'toVm', message: '[[3,10,"s2",11,1,[]]]' },
  {
    id: 'list.update',
    dir: 'fromVm',
    message: '[[8,10,1,1,[{"id":"s2","title":"iii — More application.","url":"iii.dev"}]]]',
  },
  { id: 'text.edit', dir: 'toVm', message: '[[4,20,2,"ab"]]', context: { 20: 'TextField' } },
  { id: 'text.write', dir: 'fromVm', message: '[[2,20,16,["https://ab",2]]]', context: { 20: 'TextField' } },
  {
    id: 'requests.send',
    dir: 'fromVm',
    message:
      '[[20,7,1,{"fn":"browser::sessions::list","payload":{}}],[20,8,2,{"sub":3,"fn":"browser::on-session-started","args":{},"filters":{}}]]',
  },
  { id: 'requests.responses', dir: 'toVm', message: '[[8,8,1,null],[8,7,1,{"sessions":[]}]]' },
  {
    id: 'requests.observed',
    dir: 'toVm',
    message:
      '[[9,3,{"session_id":"s1","url":"about:blank","headless":true,"preview":false,"timestamp":1761151200000}]]',
  },
  {
    id: 'requests.error',
    dir: 'toVm',
    message: '[[8,9,0,{"code":"forbidden","message":"browser may only call browser::… functions"}]]',
  },
  { id: 'nav.push', dir: 'fromVm', message: '[[20,12,10,{"page":"console","params":{"session":"s1"}}]]' },
  { id: 'nav.mount', dir: 'toVm', message: '[[6,2,"console",{"session":"s1"}]]' },
  { id: 'nav.back', dir: 'toVm', message: '[[7,2],[8,12,1,{"result":null}]]' },
  { id: 'env.change', dir: 'toVm', message: '[[5,{"windowClass":"wide"}]]' },
]

/**
 * The start of `ready` (op 23) in the recordings, with the design's SDK version: a release only changes the number, so
 * what the hosts replay stays the same.
 */
const RECORDED_SDK = '[[23,{"sdk":"0.1.0"'

/** The host of the catalogue 2 flows: the app as it is now. */
const HOST = { host: 'android 0.1.0', engine: 'quickjs-ng 0.17.0' }

/** The host of the §5.7 strings: an app of catalogue 1, as the design writes its `init`. */
const DESIGN_HOST = { ...HOST, catalog: 1 }

/** Friday 18 December 2026, 14:26 UTC: the clock of the catalogue 5 flows, the NOW of their apps. */
const NOW = Date.UTC(2026, 11, 18, 14, 26)

/** What demo::file answers in the catalogue 7 flows: a part of one file, as catalog.json › media.file. */
const CATALOG7_FILES = {
  'demo::file': ({ path, offset, length }) => {
    const mime = { 'pay.png': 'image/png', 'pay.html': 'text/html' }[path]
    if (!mime) throw Object.assign(new Error(`There is no ${path}`), { code: 'not_found' })
    const bytes = mime === 'image/png' ? PNG : Buffer.from('<!DOCTYPE html><title>Payment</title><p>R$ 407')
    return { data: bytes.subarray(offset, offset + length).toString('base64'), size: bytes.length, mime }
  },
}

/** A picture of one px. */
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
)

/** The flows; each runs on a fresh host with the app built from conformance/apps/<app>.tsx. */
export const FLOWS = [
  {
    name: 'counter',
    app: 'counter',
    description:
      'Design §5.7, a counter: Page "Demo" > Column (gap 12, padding 16) > Text "Count 0" (role title), Button "Add" (primary, press). init and mount go in one message; one press and the text update.',
    host: { ns: 'demo', ...DESIGN_HOST },
    designExamples: ['counter.ready', 'counter.init', 'counter.mount', 'counter.press', 'counter.update'],
    async run(h) {
      await h.mount('root')
      await h.press({ type: 'Button', text: 'Add' })
    },
  },
  {
    name: 'list',
    app: 'list',
    description:
      'Design §5.7, a list: List 10 (keyField "id") as the root of page 1, template 0 = ListRow 11 with title and url bound, subtitle mono, press and longPress (mask 6); the items arrive in one listSplice. A tap on the second row changes its title (one splice of one item), a long press removes the first.',
    host: { ns: 'demo', ...DESIGN_HOST, ids: { node: 10 } },
    designExamples: ['list.mount', 'list.press', 'list.update'],
    async run(h) {
      await h.mount('root')
      await h.itemPress({ type: 'List' }, 's2')
      await h.itemLongPress({ type: 'List' }, 's1')
    },
  },
  {
    name: 'list-splice',
    app: 'list-splice',
    description:
      'A List with two templates chosen by kindField "kind" (rows and section headers), header, empty and footer slots, a trailing IconButton in the row template. An observed event replaces the items four times (first fill, an append plus a changed title, a removal in the middle, a reorder) and createList().set sends only the splices that changed; then a tap on a row and on the close button inside a row.',
    host: { ns: 'demo', ...DESIGN_HOST },
    async run(h) {
      await h.mount('root')
      const header = { key: 'h-tabs', kind: 1, title: 'TABS' }
      const a = { key: 'a', kind: 0, title: 'Example Domain', url: 'example.com/' }
      const b = { key: 'b', kind: 0, title: 'iii', url: 'iii.dev' }
      const c = { key: 'c', kind: 0, title: 'GitHub', url: 'github.com/login' }
      const tabsChanged = (rows) => h.emitObserved('demo::on-tabs-changed', { rows })
      await tabsChanged([header, a, b])
      await tabsChanged([header, a, { ...b, title: 'iii — More application.' }, c])
      await tabsChanged([header, a, c])
      await tabsChanged([header, c, a])
      await h.itemPress('tabs', 'a')
      await h.itemPress('tabs', 'c', 'close')
    },
  },
  {
    name: 'text',
    app: 'text',
    description:
      'Design §5.7, text: TextField 20 is the root of page 1; the person types "a" then "ab" in one turn (one text entry with count 2) and the script normalizes it to "https://ab", written with that count.',
    host: { ns: 'demo', ...DESIGN_HOST, ids: { node: 20 } },
    designExamples: ['text.edit', 'text.write'],
    async run(h) {
      await h.mount('root')
      await h.type({ type: 'TextField' }, ['a', 'ab'])
    },
  },
  {
    name: 'text-handshake',
    app: 'text-handshake',
    description:
      "The edit-count handshake: the script lower-cases each edit (written with the count it saw); then an observed event makes the script write \"filled\" with count 1 while the person had typed again (count 2): the host drops that write (see host.droppedWrites), the person's text reaches the script as the next text entry, and the script's answer with count 2 applies. Submit sends the host's text.",
    host: { ns: 'demo', ...DESIGN_HOST },
    async run(h) {
      await h.mount('root')
      await h.type('name', 'Ab')
      h.typeWhileBusy('name', 'abC')
      await h.emitObserved('demo::on-fill', { text: 'filled' })
      await h.submit('name')
    },
  },
  {
    name: 'requests',
    app: 'requests',
    description:
      "Design §5.7, a call, an observer, an error (namespace browser; ids seeded to request 7 and subscription 3): a press sends a call and an on in one message; the host answers the on at once and the call after; the observed event arrives; a second press calls engine::functions::list, outside the namespace, and the host's policy answers forbidden. iii.call refuses that call before the wire, so the app sends it raw (the harness's test-only rawRequests).",
    host: { ns: 'browser', ...DESIGN_HOST, ids: { req: 7, sub: 3 }, rawRequests: true },
    calls: {
      'browser::sessions::list': () => ({ sessions: [] }),
    },
    designExamples: ['requests.send', 'requests.responses', 'requests.observed', 'requests.error'],
    async run(h) {
      await h.mount('root')
      await h.press({ type: 'Button', text: 'Load' })
      await h.emitObserved('browser::on-session-started', STARTED)
      await h.press({ type: 'Button', text: 'Engine' })
    },
  },
  {
    name: 'nav-back',
    app: 'nav',
    description:
      'Design §5.7, navigation: the root (page 1) pushes "console" with {session: "s1"} (request 12); the host mounts it as page 2; Back unmounts it and answers the push with {result: null}; the script destroys the page\'s nodes.',
    host: { ns: 'browser', ...DESIGN_HOST, ids: { req: 12 } },
    designExamples: ['nav.push', 'nav.mount', 'nav.back'],
    async run(h) {
      await h.mount('root')
      await h.press({ type: 'Button', text: 'Console' })
      await h.back()
    },
  },
  {
    name: 'nav-result',
    app: 'nav',
    description:
      'Navigation with a result: the root pushes "console" (a fullScreen page); the console pops itself with {picked: "error"} (navPop); the host unmounts it and answers the push with that result, which the root shows.',
    host: { ns: 'browser', ...DESIGN_HOST },
    async run(h) {
      await h.mount('root')
      await h.press({ type: 'Button', text: 'Console' })
      await h.press({ type: 'Button', text: 'Done' })
    },
  },
  {
    name: 'env',
    app: 'env',
    description: 'Design §5.7, env: the window passes 720 dp; only the key that changed travels, and the page follows.',
    host: { ns: 'demo', ...DESIGN_HOST },
    designExamples: ['env.change'],
    async run(h) {
      await h.mount('root')
      await h.env({ windowClass: 'wide' })
    },
  },
  {
    name: 'action-menu',
    app: 'action-menu',
    description:
      'An action menu anchored to the IconButton in the Page actions slot (anchor = its node id): title, subtitle, three actions (one with a hint, one destructive); the host answers index 2, and the page shows the choice.',
    host: { ns: 'demo', ...DESIGN_HOST },
    ui: { actionMenu: () => 2 },
    async run(h) {
      await h.mount('root')
      await h.press({ type: 'IconButton', label: 'More' })
    },
  },
  {
    name: 'markdown',
    app: 'markdown',
    description:
      'Catalogue 2, Markdown (type 19): a dense, selectable Markdown with a heading, a list, a code block, a web link and an app link (kan:KAN-12), subscribed to link. The person taps the app link, then the web link: each arrives as link [href] (event 14), the host opens nothing, and the script shows the last href.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.link('notes', 'kan:KAN-12')
      await h.link('notes', 'https://example.com')
    },
  },
  {
    name: 'lanes-select',
    app: 'board',
    description:
      'Catalogue 2, Lanes (type 33) in a ListDetail with listFill: titles Todo/Doing/Done with counts, one List per lane in slot 0 (dragGroup "cards", drop subscribed), cards with a Badge whose hue is bound to the item (the script\'s names travel as indexes). The person settles on lane 2, then on lane 1 (select [index], event 5): the host shows it at once, and the script sets selected to the same lane.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.select('lanes', 2)
      await h.select('lanes', 1)
    },
  },
  {
    name: 'list-drop',
    app: 'board',
    description:
      'Catalogue 2, drag and drop (List.dragGroup, drop [key, index, source], event 15): KAN-1 is dropped at index 2 of its own lane (a reorder: the index counts the items without it), then KAN-2 from lane 0 to index 1 of lane 1, then KAN-4 from lane 1 to the empty lane 2. Each time the script splices both lists in the handler (one message with the listSplice ops and the new counts).',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.drop('lane-0', 'KAN-1', 2)
      await h.drop('lane-1', 'KAN-2', 1, 'lane-0')
      await h.drop('lane-2', 'KAN-4', 0, 'lane-1')
    },
  },
  {
    name: 'list-fill',
    app: 'board',
    description:
      'Catalogue 2, ListDetail.listFill (prop 19): the board fills the width while no card is open. A tap on KAN-4 in lane 1 sets Lanes.selected to 1 and showDetail to true in the same message, with the detail page; dismiss closes it and the board fills the width again.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.itemPress('lane-1', 'KAN-4')
      await h.emit('board', 'dismiss')
    },
  },
  {
    name: 'hue',
    app: 'hue',
    description:
      'Catalogue 2, named hues (enum hue: none, blue, purple, teal, green, amber, rose): an Icon (prop 19), a Badge (19) and a StatusDot (19) in each hue, by index on the wire (none, the default, does not travel); a Chip (21) in blue turns green on a press.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.press('chip')
    },
  },
  {
    name: 'catalog3',
    app: 'catalog3',
    description:
      'Catalogue 3, the display and data types: Avatar (70) with a status and one with an icon, Timestamp (71, short), Checkbox (26), Card.tone (18), Stat (73) with a sparkline (a null gap), Chart (74, area, two series with hues, labels, a legend, a threshold, axes), Gauge (75, ring and half), Meter (76) with a legend, Steps (77), CodeView (72, ts, line numbers from 10, line 11 marked) and Waveform (78). The person checks the Checkbox (change [true], shown at once), then picks step 1, chart point 2, line 11 and the middle of the waveform (select [value], event 5): the script writes each in the last Text.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.toggle('todo')
      await h.select('plan', 1)
      await h.select('latency', 2)
      await h.select('code', 11)
      await h.select('voice', 0.5)
    },
  },
  {
    name: 'widget',
    app: 'widget',
    description:
      'Catalogue 4, a widget (widget.v1): ready carries the declaration of "load" (sizes S M L, a many with a per-size max, a one, a toggle, and a one shown only at M and L: sizes ["M", "L"]; catalog 4). The host mounts it in an M cell ([6, inst, "load", {}, {kind: "widget", size: "M", w: 358, h: 120}]): the root is a Widget (42: subtitle, badge, tone attention, open "detail" with openParams) over a stretching Row of two Stats with their series as the backdrop (Stat.chart 26 = 1) and a List with fit (24). surface [10, inst, {size: "S", …}] leaves one Stat, in place; params [11, inst, {…}] turns on the List\'s row, changes the window and sets chart (hidden at S, its value kept) to under, in place: at S the Stat keeps the backdrop.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      const inst = await h.mountWidget('load', {}, { size: 'M', w: 358, h: 120 })
      await h.resizeWidget(inst, { size: 'S', w: 170, h: 120 })
      await h.setWidgetParams(inst, { metrics: ['gpu', 'cpu'], window: '1m', top: true, chart: 'under' })
    },
  },
  {
    name: 'chart-style',
    app: 'chart-style',
    description:
      'Catalogue 4, the chart style: Stat.chart (26, enum statChart: under, backdrop) and Chart.curve (26, enum curve: smooth, straight). Three Stats in a Row 120 tall that stretches them draw their series as the backdrop (an area, a line, bars: [2, id, 26, 1]); a fourth draws it under, the default, which does not travel. One Chart (two lines) has curve straight ([2, id, 26, 1]); the other (an area with a gap) is smooth, the default, which does not travel. A press swaps them: the first Stat goes under and the first Chart smooth (each back to its default), the second Chart straight.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.press('swap')
    },
  },
  {
    name: 'catalog5-time',
    app: 'catalog5-time',
    description:
      'Catalogue 5, time: Countdown (80) of each kind, Slider (27), TimePicker (28), Sentence (29), Timeline (81), Dial (82) and HeatGrid (83). The host clock starts at 1797603960000 and the env says America/Sao_Paulo. 8 s later the bar Countdown gets to zero: end (17, no arguments), once; "late" was already past and sends nothing. The person drags the jitter Slider over 15 and 25 and lets go (change, change, commit 18): the script sets value and label. "stubborn" only listens to change, and its script ignores it: the SDK subscribes to commit too and sends 0.25 again after it. Then a tap on the Sentence\'s time slot, 09:30 in the TimePicker, a Timeline mark ([track, mark]) and a lane off its marks ([track, null]), the Dial\'s hand let go on 570 (only commit), one of its marks, and the HeatGrid cell 1, 3, an empty one.',
    host: { ns: 'demo', ...HOST, now: NOW, env: { timeZone: 'America/Sao_Paulo' } },
    async run(h) {
      await h.mount('root')
      await h.tick(8000)
      await h.slide('jitter', [15, 25])
      await h.slide('stubborn', 0.75)
      await h.select('sentence', 'time')
      await h.pick('time', '09:30')
      await h.select('timeline', 'nightly-report', 'r1')
      await h.select('timeline', 'sync-orders', null)
      await h.slide('dial', 570)
      await h.select('dial', 'backup')
      await h.select('week', 1, 3)
    },
  },
  {
    name: 'catalog5-values',
    app: 'catalog5-values',
    description:
      'Catalogue 5, ValueView (84) and Diff (85), whose value, base, before and after travel in a box of one element ([v], the value type "value"): {"$item": "not a binding"} and the JSON null are data in it, an absent prop is not set. The value nested 40 levels deep has its 33rd level on as one string (limits.maxValueDepth 32). The person edits a choice, a number, a time, a null whose hint says text, an item of a list and a key with a dot (edit 19, [path, value], the path an array): the script puts each in the draft, and the Diffs follow. "stubborn" takes no edit, so the SDK sends its value again. Reset puts the old document back.',
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.edit('editor', ['status'], 'packed')
      await h.edit('editor', ['total'], 175.5)
      await h.edit('editor', ['updated_at'], 1797607206000)
      await h.edit('editor', ['note'], 'Leave it at the door')
      await h.edit('editor', ['items', 1, 'gift'], false)
      await h.edit('editor', ['tax.rate'], 0.18)
      await h.edit('stubborn', ['on'], true)
      await h.press('reset')
    },
  },
  {
    name: 'catalog5-grid',
    app: 'catalog5-grid',
    description:
      'Catalogue 5, DataGrid (34) in a wide window: rows {key, cells} by listSplice (8), one cell per column in order: a list as its length, an object as its keys in one line, a missing number as null. Columns carry a summary of each kind (split, bars, text). Titles sort (20, [column]): the script answers with the sort prop and the rows in the new order; a tap on the split\'s "paid" filters (21, [column, value]) and the summary says selected 1; again, and it is back. A row is selected by its key, the end loads a fifth order, and an observed event changes one row: one splice of one row.',
    host: { ns: 'demo', ...HOST, now: NOW, env: { windowClass: 'wide' } },
    async run(h) {
      await h.mount('root')
      await h.sort('grid', 'total')
      await h.filter('grid', 'status', 'paid')
      await h.filter('grid', 'status', 'paid')
      await h.select('grid', 'order_1041')
      await h.emit('grid', 'endReached')
      await h.emitObserved('demo::on-order-changed', {
        key: 'order_1040',
        status: 'shipped',
        total: 149.9,
        paid: true,
        updated: NOW,
        items: [{ sku: 'SKU-0', qty: 1 }],
        customer: { name: 'Ana Lima', city: 'Recife', since: 2024, vip: false },
      })
    },
  },
  {
    name: 'catalog5-maps',
    app: 'catalog5-maps',
    description:
      'Catalogue 5, Treemap (86) and Flow (87): a tap on a tile selects it, then opens it (22, [id]): the script shows the keys inside. "empty" has value 0, so it has no tile and stays for the screen reader. A tap on a Flow node selects it.',
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.select('space', 'orders')
      await h.open('space', 'orders')
      await h.select('flow', 's:orders')
    },
  },
  {
    name: 'catalog5-variants',
    app: 'catalog5-variants',
    description:
      'What catalogue 5 added to older types: Chart tones (27), selected (28), stack opposed (29) and live (30, {at, every}); Stat with a Switch in its control slot (1) and a Slider in its footer (2); ListRow time (24, epoch ms), hue (25), depth (26), expandable (27), expanded (28), zone (29), timeTone (30) around a Divider with now (18) and zone (19); Meter selected (22) with select. The person picks a bar, turns the sampling off and on, drags it to 40, opens the folder row and picks a segment twice. An observed event gives the live chart a new series and a later at, in one message; 20 s later, with nothing sent meanwhile, the host shows the points 2 to 6 of it and the person picks the last, one the host added (index 6 of a series of 5).',
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.select('runs', 3)
      await h.toggle('sampling-on')
      await h.toggle('sampling-on')
      await h.slide('sampling-share', 40)
      await h.press('folder')
      await h.select('kinds', 1)
      await h.select('kinds', 1)
      await h.emitObserved('demo::on-calls', { series: [5, 4, 8, 2, 1], at: NOW })
      await h.tick(20_000)
      await h.select('live', 6)
    },
  },
  {
    name: 'catalog5-feed',
    app: 'catalog5-feed',
    description:
      "Catalogue 5 inside a List template: ListRow time, hue and depth, a Countdown's until, a Diff's before and after and a ValueView's value, each bound to a field. The fields bound to a Diff or a ValueView hold a box in the items ([v]; a missing field stays missing: not set), the hue its index. 5 s later the first item's Countdown gets to zero: itemEvent end with its key, and the script removes it.",
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.tick(5000)
    },
  },
  {
    name: 'catalog6-pictures',
    app: 'catalog6-pictures',
    description:
      'Catalogue 6, pictures. Image: file (19, {fn, payload, key}) with src, aspect (20), region (21, [x, y, w, h]), point (22) and zoom (23). A press has where, in fractions of the whole picture (1, [x, y]): the script puts the region around it, moved to stay inside. region (25, [x, y, w, h]) is what the person sees now; the script leaves its own region, so nothing goes back. RemoteScreen: zoom (24), region (25), point (26) and the same event. Markdown: images (19) by the address in the text, one with file, one with src and play, one still loading; open (22, [address]). In a List template file, region and point are bound to the item, and the press has the place too. Last, the file fails: error (11).',
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.press('screen', 0.95, 0.2)
      await h.region('screen', [0.25, 0.25, 0.5, 0.5])
      await h.region('remote', [0, 0, 0.5, 1])
      await h.open('text', 'b.png')
      await h.itemEmit('clicks', 'c2', undefined, 'press', [0.5, 0.25])
      await h.emit('screen', 'error', ['not_found: There is no delivery.jpg'])
    },
  },
  {
    name: 'catalog6-rows',
    app: 'catalog6-rows',
    description:
      "Catalogue 6, data, in a wide window. Diff kind words (2) with role (21). DataGrid checked (19): the person marks m4 and then m1 (26, [keys], every key marked, in the order of the rows); the script keeps them and leaves only the receipts, so m2 is hidden and still marked: marking m3 sends the visible ones first and m2 last. The header's box unmarks all the visible ones. The second grid keeps its own: the SDK sends checked again. Chart ahead (31): a tap on the second planned bar selects 4, after the three of series. ListRow subtitleTone (31): danger under a name, and back to the default when the bar is selected; the next row's subtitle is a path, in mono. CodeView numbers (23): a patch of two hunks with the file's own lines, null at the hunks' titles; a tap on its last line selects 6, the position, not the 1039 it shows. Timestamp size (20): 12:34 in digits of 64 dp, counting up. A Timeline track muted: its failed mark tall and not red; the next one's detail in danger (detailTone), and Today in now's chip (nowLabel, 25). With the bar selected the second grid gets a new array of columns: the columns go out as they were, without the function, and only m4's row again, with tones beside its cells. The last ones: Text size (23), Image anchor (24) top, ListRow titleLines (32), TextField role (31), Button keys (23), Meter tones (23), Chart zeros (32) with a tick only in the last slot, a step's end, a hint's tone.",
    host: { ns: 'demo', ...HOST, now: NOW, env: { windowClass: 'wide' } },
    async run(h) {
      await h.mount('root')
      await h.check('grid', 'm4')
      await h.check('grid', 'm1')
      await h.check('grid', 'm3')
      await h.checkAll('grid')
      await h.check('one', 'm4')
      await h.select('hours', 4)
      await h.select('patch', 6)
    },
  },
  {
    name: 'catalog6-gestures',
    app: 'catalog6-gestures',
    description:
      "Catalogue 6, gestures. Button and IconButton hold (23, [phase] by name): held, out, back, let go; held on the other, out and let go there (cancel); a short press is a press. Page shortcuts (20) with shortcut (24, [id]): j moves the script's at, mod+enter says send; the third has keys no host has, and is skipped. Scroll snap center (19) and at (20): the person's drag comes to rest at 3 (select, [3]), the script sets the same at, and nothing moves.",
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.hold('talk', ['start', 'out', 'back', 'release'])
      await h.hold('talk-icon', ['start', 'out', 'cancel'])
      await h.press('talk')
      await h.shortcut('j')
      await h.shortcut('mod+enter')
      await h.select('pictures', 3)
    },
  },
  {
    name: 'catalog6-media',
    app: 'catalog6-media',
    description:
      'Catalogue 6, the new types. Video (65): src, poster, label, seconds, aspect, marks, at, loop. It is ready, plays (27, [seconds, playing]), the script sends at 2.5 and it goes on from there, then it stops. HtmlView (66) with html, whose link (14) comes with its address as the page means it (&amp; is &), and with src: ready (13), then an error (11, [code: words]).',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.emit('video', 'ready')
      await h.time('video', 0.5)
      await h.press('off')
      await h.time('video', 2.5)
      await h.time('video', 3, false)
      await h.link('report', 'https://acme.test/482?a=1&b=2')
      await h.emit('report-file', 'ready')
      await h.emit('report-file', 'error', ['stopped: the page stopped answering'])
    },
  },
  {
    name: 'catalog6-voice',
    app: 'catalog6-voice',
    description:
      "Catalogue 6, the app's functions. micStart (36, {seconds, chunkMs}) answers {id, rate}; the script asks for the end at once (micDone 39), then says where the sound goes (micSend 37: {id, to: {fn, args}}, $seq, $pcm and $last still in them: the host fills them, and the script never gets the sound). After 1.2 s micStop (38): it and micDone answer when the last chunk was answered. The person says no the first time, which is denied, and yes the second. chatStart (34, {text}) and chatOpen (35, {session}) answer {opened}. Waveform source mic (20) has nothing else to say.",
    host: { ns: 'demo', ...HOST },
    calls: { 'demo::sound': null },
    ui: { mic: (_, host) => host.requests.length > 1, chat: (asked) => 'text' in asked },
    async run(h) {
      await h.mount('root')
      await h.press('record')
      await h.press('record')
      await h.speak(1200)
      await h.press('stop')
      await h.press('ask')
      await h.press('open')
    },
  },
  {
    name: 'catalog7-surface',
    app: 'catalog7-surface',
    description:
      "Catalogue 7, Canvas (67) with everything it takes. boards (17): one with two files, one drawing, one planned and dim, and one whose x is null (a number JSON doesn't have), which has no place. A tap is press (1, [board, x, y], in fractions of the board, to 1/10000) and selects; a tap on no board is [null, x, y] in units of the surface; a long press (2), a label (select, 5) and a pin (open, 22) send theirs. view (22) goes out again each time the script sets it: Closer twice is the same {by: 1.35} twice. region (25, [x, y, w, h, zoom]) is where the surface came to rest: the script leaves view, so nothing goes back. Play sets playing (24): ready (13), a link (14) with its address as the page has it, then dismiss (7), Escape or a tap beside it, and the script stops it. The arrow in Cart's title is play (28, [board]), and the script plays it again. It arrives: one board of the list has a file and another state, and boards goes out whole.",
    host: { ns: 'demo', ...HOST, env: { windowClass: 'wide' } },
    async run(h) {
      await h.mount('root')
      await h.press('canvas', 'cart', 0.5, 0.25)
      await h.press('canvas', null, 430.5, -20)
      await h.longPress('canvas', 'pay', 0.1234, 1)
      await h.select('canvas', 'way')
      await h.open('canvas', 'n2')
      await h.press('both')
      await h.press('closer')
      await h.press('closer')
      await h.region('canvas', [-120.5, 0, 900, 640, 0.75])
      await h.press('point')
      await h.press('play')
      await h.pageSays('canvas', 'ready')
      await h.link('canvas', 'pay.html?from=cart')
      await h.escape('canvas')
      await h.play('canvas', 'cart')
      await h.press('arrive')
      await h.emit('canvas', 'error', ['not_found: There is no pay-780.webp'])
    },
  },
  {
    name: 'catalog7-pieces',
    app: 'catalog7-pieces',
    description:
      "Catalogue 7, Compare (68), Blocks (79) and Pin (88), and the same in a List template and in a widget. Compare: before, after, their labels, aspect, at, fold, fit, height, radius and pins, one of them only on the picture after; Next goes from wipe to side to hold (mode, 22), at goes back to its default, and region (28) is a part of both in side, then null again. Blocks: items as they were given, a line then a tile. Pin: a number, a state, a hue. In the List a Pin's n and state, a Blocks' items and a Compare's after are bound to fields; the press of a row changes its state, one listSplice. The widget has a Compare and a Blocks and nothing that takes a touch.",
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.press('next')
      await h.press('next')
      const row = h.findAll({ type: 'ListRow' }, { templates: true })[0]
      await h.itemPress('notes', 'n2', row.id)
      await h.mountWidget('round', {}, { size: 'M', w: 358, h: 120 })
    },
  },
  {
    name: 'catalog7-page',
    app: 'catalog7-page',
    description:
      'Catalogue 7, HtmlView with page (19), resize (20), fold (21) and cover (22), on a Fold that opens. The person drags the handle: frame (10, [w, h, scale]) while it moves, end (17, [w, h]) at the stop it is let go on; the script leaves page, so nothing goes back. The three buttons set page to a phone, to a computer with no height, and to null (the page is as wide as its box). The env brings hinge ({at, size}), then its place changes, then it is null.',
    host: { ns: 'demo', ...HOST, env: { windowClass: 'medium', posture: 'flat' } },
    async run(h) {
      await h.mount('root')
      await h.emit('page', 'ready')
      await h.resize('page', 845, { scale: 0.5 })
      await h.press('phone')
      await h.env({ posture: 'book', hinge: { at: 426, size: 0 } })
      await h.press('tall')
      await h.env({ hinge: { at: 420, size: 12 } })
      await h.press('box')
      await h.env({ posture: 'flat', hinge: null })
    },
  },
  {
    name: 'catalog7-out',
    app: 'catalog7-out',
    description:
      "Catalogue 7, files that go out. clipboardWrite (30) with {file, as} instead of {text}: the host reads the file from the worker and answers when it is on the clipboard; one that isn't there fails with the worker's code. Two in one tap: the first is cancelled and the second wins. share (32) and saveFile (33) with {file, filename} instead of the bytes: the host reads the file itself, and the answers are the ones they always had.",
    host: { ns: 'demo', ...HOST },
    calls: CATALOG7_FILES,
    async run(h) {
      await h.mount('root')
      for (const tag of ['image', 'html', 'gone', 'twice', 'share', 'save']) await h.press(tag)
    },
  },
  {
    name: 'catalog8-parts',
    app: 'catalog8-parts',
    description:
      "Catalogue 8, Ring (89) and Road (90), with Blocks, Meter, HeatGrid and Pin where they speak parts, and the same in a List template and in a widget. A tap on an arc of the Ring is select [id] and one in the middle select [null] (5): the script keeps it in selected, and in the text; an arc has parts, a value of its own and a tone. A Blocks with ids: select [id], a block that asks among them, and selected, which no arc has: the Ring shows none. Next changes the parts and the dates, then takes the arcs away: [], the dotted circle. In the List a Ring's parts and hue, a Pin's n and a Road's lands are bound to fields, lands to null in one; the press of a row changes them, one listSplice. The widget has a Ring, a Road and a Blocks and nothing that takes a touch.",
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.select('ring', 'signed')
      await h.select('ring', null)
      await h.select('tickets', 'KAN-58')
      await h.press('next')
      await h.press('next')
      const row = h.findAll({ type: 'ListRow' }, { templates: true })[0]
      await h.itemPress('projects', 'web', row.id)
      await h.mountWidget('pulse', {}, { size: 'M', w: 358, h: 168 })
    },
  },
  {
    name: 'catalog8-time',
    app: 'catalog8-time',
    description:
      'Catalogue 8, Timeline (81) with spans and months, and Chart (74) with ahead on a line, cone, marks, endLabels, ticks and yLabels, and bars with highlight and values. select of a track with spans has three arguments: [track, span, null] on a capsule, [track, span, item] on a block, [track, mark, null] on a mark beside the spans, [track, null, null] on the lane; one of a track without spans has two, as ever. A point ahead of a line can be picked: its index goes on after the last one of series. Add an agent moves the day a span lands, its note goes, and ahead changes: three props of two nodes.',
    host: { ns: 'demo', ...HOST, now: NOW },
    async run(h) {
      await h.mount('root')
      await h.select('time', 'web', 'signed')
      await h.select('time', 'web', 'audit', 'KAN-36')
      await h.select('time', 'docs', 'release')
      await h.select('time', 'web')
      await h.select('time', 'nightly', 'run')
      await h.select('burnup', 6)
      await h.press('faster')
    },
  },
  {
    name: 'catalog8-tiles',
    app: 'catalog8-tiles',
    description:
      'Catalogue 8, Tiles (35) with a layout per width, Spine (36), Lanes (31) with marks and a folded lane, and a Sentence (82) that counts. The layouts name an id that no child has (lost) and, at first, one that comes later (new): nothing is wrong with either. The plus of the Sentence is change [agents, 1] (4), the minus change [agents, -1]; at 5 the script sets max and the plus is off. A tap on the strip of the folded lane is select [3], and the script unfolds it. A new project adds a child and its id in one commit.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.step('say', 'agents', 1)
      await h.step('say', 'agents', 1)
      await h.step('say', 'agents', -1)
      await h.select('board', 3)
      await h.press('more')
    },
  },
  {
    name: 'toast-action',
    app: 'toast-action',
    description:
      'Catalogue 3, a toast with an action: Archive sends toast {text, kind, action} as a request (method 20, a reqId that waits for an answer); the host answers {action: true} (the person tapped Undo) and the script sets the state back to inbox.',
    host: { ns: 'demo', ...HOST },
    ui: { toast: () => true },
    async run(h) {
      await h.mount('root')
      await h.press('archive')
    },
  },
  {
    name: 'list-anchor',
    app: 'list-anchor',
    description:
      'Catalogue 3, List.anchor bottom (prop 23, enum listAnchor) with startReached subscribed (event 16): two messages; startReached brings two older ones in at index 0 (one listSplice), and a second startReached the last one older ones (ids 1 and 2 are the first).',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.emit('log', 'startReached')
    },
  },
  {
    name: 'catalog9-screen',
    app: 'catalog9-screen',
    description:
      'Catalogue 9, in an app that declares catalogue 1 and asks iii.env.catalog: a host that draws 9 does all of it for any app. RemoteScreen: foot (27) in dp, mark (28, [x, y, w, h]) and drag (29, [way], a name of dragWay): up makes the bar on the foot small, down large again. Image: the same mark (25). The mark goes (null), and chatOpen (35) has text beside session.',
    host: { ns: 'demo', ...HOST },
    ui: { chat: (asked) => asked.text === 'Look at step 3' },
    async run(h) {
      await h.mount('root')
      await h.drag('remote', 'up')
      await h.drag('remote', 'down')
      await h.press('ask')
    },
  },
  {
    name: 'catalog10-message',
    app: 'catalog10-message',
    description:
      'Catalogue 10, a message of the Chat: ready carries the declaration of "kept" (of two functions, when done, catalog 10, and reads: the function of its picture) while the app declares 1. The host mounts it for the calls of one answer ([6, inst, "kept", {calls: [{fn, input, output, state}]}, {kind: "message", w: 660, h: 480, session: "s1"}]): the root is a Message (43) whose text (16) is the words, over an Image and a Band (7). One call more is [11, inst, {calls}], which changes the text and adds an Image in place; a third call says nothing (its input has no key): left (17) is [2], and its row stays. Another width is [10, inst, {w, h}]. Open asks openUrl for an address of its own worker, answered without a question. A second message whose view throws is a Message with its text and an empty body, after a reportError that isn\'t fatal; a third, whose call says nothing, has neither, and left is [0].',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      const put = (key, size) => ({ fn: 'demo::put', input: { bucket: 'shop', key }, output: { size } })
      const inst = await h.mountMessage('kept', [put('mug.png', 48_210)])
      const two = [put('mug.png', 48_210), { ...put('cap.png', 9_100), fn: 'demo::finish' }]
      await h.setMessageCalls(inst, two)
      await h.setMessageCalls(inst, [...two, { fn: 'demo::put', input: { bucket: 'shop' }, output: {} }])
      await h.resizeMessage(inst, 300)
      await h.press('open')
      await h.mountMessage('kept', [put('broken', 1)])
      await h.mountMessage('kept', [{ fn: 'demo::put', input: {}, output: {} }])
    },
  },
  {
    name: 'catalog10-pieces',
    app: 'catalog10-pieces',
    description:
      "Catalogue 10, the pieces of a message beside Band: a Head (8) with no title (the host puts the worker's name), its code (18) and a Button in slot 0; Places (9) with three titles (16) and at (17) 0, the second Text on it with other words for the last picture (still, 24); a Crew (91) whose items (17) have labels, one active and one pending. The Head's press asks openUrl for an address of the worker's own. select [2] of Places calls demo::move, and its answer moves at to 2, changes the second Text in place, and gives the Crew another label (16) and other items.",
    host: { ns: 'demo', ...HOST },
    calls: { 'demo::move': () => ({}) },
    async run(h) {
      const output = { key: 'ACME-23', title: 'Gift cards at checkout', status: 'todo' }
      await h.mountMessage('ticket', [{ fn: 'demo::move', input: { key: 'ACME-23' }, output }])
      await h.press('head')
      await h.select('places', 2)
    },
  },
  {
    name: 'catalog10-context',
    app: 'catalog10-context',
    description:
      'Catalogue 10, a widget of the Context: ready carries the declaration of "order" (places ["context"], context {of, on, pip, reads}, catalog 10, no sizes nor size) while the app declares 1. The host mounts it with what the worker answered ([6, inst, "order", {known}, {kind: "context", w: 360, h: 420, session: "s1"}]): the root is a Widget (42) whose text (22) is the words, over one Band (7) with a stack of Blocks (79: size 3, columns as the default) and a Band that is pressed. Another answer is [11, inst, {known}], which changes the text and the blocks in place, and another width [10, inst, {w, h}]. By itself it calls demo::rates, which is in its reads, and is answered; a press opens an address of its own worker. A second one whose view throws is a Widget with its text and an empty body, after a reportError that isn\'t fatal.',
    host: { ns: 'demo', ...HOST },
    calls: { 'demo::rates': () => ({ days: 2 }) },
    async run(h) {
      const inst = await h.mountContext('order', { name: 'Mugs', done: 1, all: 3 })
      await h.setKnown(inst, { name: 'Mugs', done: 2, all: 3 })
      await h.resizeContext(inst, 280)
      await h.press('strip')
      await h.mountContext('order', { name: 'broken', done: 0, all: 1 })
    },
  },
  {
    name: 'catalog11-files',
    app: 'catalog11-files',
    description:
      'Catalogue 11, in an app that declares catalogue 1 and asks iii.env.catalog: a host that draws 11 does all of it for any app. filesPick (44, {accept, max, maxBytes, preview}) answers {files, refused}: a photo with its size in pixels and its small picture, a film and a document, then why three more were not taken; the names are the last part of a path. filesSend (45, {id, to: {fn, args}, offset}): the placeholders are still in args, the host fills them, and the script never gets a byte. The photo goes in one request, {sent, answer}. The film, of five pieces, 400 ms each, takes two: {sent} after a second, and the script asks again from there. The document is dropped (46, {id}) while it goes: its filesSend answers cancelled, then filesDrop null. The second time nothing is chosen, and both lists are empty. The third, the person is still choosing when Choose is pressed again: busy; then a file that changed since is unreadable, and its filesSend fails.',
    host: { ns: 'demo', ...HOST },
    calls: {
      'demo::add': ({ to, file, piece }) =>
        piece.more ? null : { path: `${to.room}/${to.upload}-${file.name}`, width: file.width ?? null },
    },
    async run(h) {
      const preview = `data:image/jpeg;base64,${Buffer.from('a small picture').toString('base64')}`
      await h.mount('root')
      h.files.next([
        { name: '/DCIM/Camera/IMG_0042.jpg', size: 700_000, width: 4032, height: 3024, preview },
        { name: 'first take.mp4', size: 4 * 786_432 + 100 },
        { name: 'notes.txt', size: 40 },
        { name: 'plan.pdf', size: 2_000_000 },
        { name: 'talk.mp4', size: 60_000_000 },
        { name: 'tickets.pdf', size: 1 },
      ])
      await h.press('choose')
      await h.press('send-1')
      h.files.pace = 400
      await h.press('send-2')
      await h.tick(2000)
      await h.press('send-3')
      await h.tick(400)
      await h.press('drop-3')
      await h.press('choose')
      let choose
      h.files.next(
        new Promise((done) => {
          choose = done
        }),
      )
      await h.press('choose')
      await h.press('choose')
      choose([{ name: 'cat.png', size: 10, width: 64, height: 64 }])
      await h.settle()
      h.files.change(4)
      await h.press('send-4')
    },
  },
  {
    name: 'catalog12-pieces',
    app: 'catalog12-pieces',
    description:
      'Catalogue 12: a Page with something right after its title (titleEnd, slot 5), a Mosaic (37) whose four items come by one listSplice, with its rules (17, 18), its words for what arrived (21) and three templates in slots 1, 2 and 3: a FileFace (69) bound to the item, a label on a black Band (ground, 19) and the buttons of the first piece; its empty and its footer in 4 and 5. A FileFace alone has no template around it. select ["orders.csv"] of the Mosaic sets lead (20) to it and sends no item; a press on Open in the actions of that item is an item event (3); open ["orders.csv"] says the same without a button; longPress [key] only writes a line in the log. One item more, before the others, is a listSplice of that item alone. Then a page with a FileView (63): file, name, mime, size and more (16 to 20), what stands for a file without a viewer in slot 0; step [1] gives it another file, which sets only what differs, and error is written under it.',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      await h.select('wall', 'orders.csv')
      await h.itemPress('wall', 'orders.csv', 'open')
      await h.emit('wall', 'open', ['kyoto.png'])
      await h.emit('wall', 'longPress', ['harbour.mp3'])
      await h.press('new')
      await h.mount('report')
      await h.emit('report', 'step', [1])
      await h.emit('report', 'error', ['unsupported: damaged'])
    },
  },
  {
    name: 'catalog13-field',
    app: 'catalog13-field',
    description:
      'Catalogue 13, where a message is written. A MessageField (60) says each change as the text entry with the caret, [4, node, count, text, [from, to]], and a move of the caret alone with the count it had. The script answers with the look for that text, [runs, count] (19), and with the keys that are its own while a list of names is open (20): arrowdown and enter come as shortcut (24), and the name goes in as a write with its caret, [text, count, [from, to]] (16), before the look that is for it. The person types while the script is busy: the look for the count before is dropped (host.droppedLooks), and the runs the host has move along. To replay the text entries: one with the count the host has moves the caret, one with a higher count is an edit to its text. Shift and Enter is a new line, Enter submits (4) with the text, and the script empties the field. Two files are pasted: drop (15) with [files, refused], as filesPick answers. In tree, value, caret and look of the field are what the host has at the end. The page has press on its title, a Card of kind raised (19), rows that are compact (33) with a title of another weight (34), Markdown with size (20) and names (21), and Text with fontWeight (25).',
    host: { ns: 'demo', ...HOST },
    async run(h) {
      await h.mount('root')
      const field = h.field('field')
      await field.type('ask @b about **it**')
      await field.select(6)
      await field.key('arrowdown')
      await field.key('enter')
      await field.type(', and')
      await field.key('enter', { shift: true })
      await field.type('@')
      await field.type('ca')
      await field.key('tab')
      h.typeWhileBusy('field', `so ${field.text} and \`x\``)
      await field.type(' 😀')
      await h.settle()
      await field.paste({
        text: 'plan.pdf\nfilm.mp4',
        files: [
          { name: 'plan.pdf', size: 2000 },
          { name: 'film.mp4', size: 200_000_000 },
        ],
      })
      await field.key('enter')
      await field.type('@Bia **a**')
      await field.select(0)
      await field.type('to ')
    },
  },
  {
    name: 'catalog13-pieces',
    app: 'catalog13-pieces',
    description:
      'Catalogue 13, what it gave the older pieces, most of it bound to the items of a List. A ListDetail with a listWidth (20), then without. Rooms: ListRow compact (33) with a bound titleWeight (34, an index of textWeight) and a solid Badge (20). Messages: a List with anchor bottom (23), whose one item stands at its bottom, a Card of a bound kind (19: plain 3, then quiet 1) with longPress, in it a solid Avatar (23), a Text with fontWeight (25), Markdown with a bound size (20) and names (21), a flush Card (20) around a picture, a flush Card around a Band with a bound fill (20), and a Chip with a bound count (22); in the Card a Box with a button in its slot hover (2). The long press opens an actionMenu (21) without an anchor, where the last action has a divider before it; Quote is taken, and the item changes. A press on the title of the Page (1) takes the width away. At its bottom a Box has a raised Card in its slot above (1), which comes with a press on the button in it and goes with its dismiss (7).',
    host: { ns: 'demo', ...HOST, env: { windowClass: 'wide' } },
    ui: { actionMenu: () => 1 },
    async run(h) {
      await h.mount('root')
      await h.itemLongPress('log', 1)
      await h.press('page')
      await h.press('plus')
      await h.emit('foot', 'dismiss', [])
    },
  },
]

/** JSON as biome formats it: objects expanded, arrays on one line when they fit in 120 columns, long ones of numbers in full lines. */
export function formatJson(value, indent = '') {
  const inner = `${indent}  `
  if (Array.isArray(value)) {
    if (value.length === 0) return '[]'
    if (isFlat(value)) {
      const line = oneLine(value)
      if (indent.length + line.length <= 116) return line
    }
    if (value.every((v) => typeof v === 'number')) return `[\n${filled(value, inner)}\n${indent}]`
    return `[\n${value.map((v) => inner + formatJson(v, inner)).join(',\n')}\n${indent}]`
  }
  if (value && typeof value === 'object') {
    const keys = Object.keys(value)
    if (!keys.length) return '{}'
    return `{\n${keys.map((k) => `${inner}${JSON.stringify(k)}: ${formatJson(value[k], inner)}`).join(',\n')}\n${indent}}`
  }
  return JSON.stringify(value)
}

/** Numbers one after another, as many as a line of 120 columns has room for. */
function filled(numbers, indent) {
  const lines = ['']
  numbers.forEach((n, i) => {
    const word = i < numbers.length - 1 ? `${n},` : `${n}`
    const line = lines[lines.length - 1]
    if (line && indent.length + line.length + 1 + word.length > 120) lines.push(word)
    else lines[lines.length - 1] = line ? `${line} ${word}` : word
  })
  return lines.map((line) => indent + line).join('\n')
}

const isFlat = (a) =>
  a.every((v) => v === null || typeof v !== 'object' || (Array.isArray(v) ? isFlat(v) : !Object.keys(v).length))
const oneLine = (v) => (Array.isArray(v) ? `[${v.map(oneLine).join(', ')}]` : JSON.stringify(v))

async function buildApps(names) {
  const dir = mkdtempSync(join(tmpdir(), 'native-ui-conformance-'))
  const bundles = new Map()
  try {
    for (const name of names) {
      const outfile = join(dir, `${name}.js`)
      const ns = FLOWS.find((f) => f.app === name).host.ns
      await buildNativeUi({ entry: join(root, 'conformance/apps', `${name}.tsx`), outfile, ns, smoke: false })
      bundles.set(name, readFileSync(outfile, 'utf8'))
    }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
  return bundles
}

/** Runs one flow; resolves with its conformance file content (an object). */
export async function runFlow(flow, bundle) {
  const host = await createTestHost({ bundle, ...flow.host, calls: flow.calls, ui: flow.ui })
  try {
    await flow.run(host)
    const tree = {}
    for (const card of host.deck) tree[card.inst] = host.tree(card.inst)
    for (const inst of host.widgetMounts.keys()) tree[inst] = host.tree(inst)
    const said = `[[23,{"sdk":${JSON.stringify(host.ready.sdk)}`
    const extra = {}
    if (host.droppedWrites.length) extra.droppedWrites = host.droppedWrites
    if (host.droppedLooks.length) extra.droppedLooks = host.droppedLooks
    if (host.toasts.length) extra.toasts = host.toasts
    if (host.menus.length) extra.menus = host.menus
    if (host.errors.length) extra.errors = host.errors
    const out = {
      name: flow.name,
      description: flow.description,
      catalog: host.ready.catalog,
      encoding: 'json-v0',
      app: `conformance/apps/${flow.app}.tsx`,
      ns: flow.host.ns,
      toVm: host.transcript.filter((t) => t.dir === 'toVm').map((t) => t.message),
      fromVm: host.transcript
        .filter((t) => t.dir === 'fromVm')
        .map((t) => (t.message.startsWith(said) ? RECORDED_SDK + t.message.slice(said.length) : t.message)),
      order: host.transcript.map((t) => t.dir),
      tree,
    }
    if (Object.keys(extra).length) out.host = extra
    if (flow.designExamples) out.designExamples = flow.designExamples
    return out
  } finally {
    host.dispose()
  }
}

/** design-examples.json: the §5.7 strings, each with its decoded form and the flow that reproduces it. */
export function designExamplesFile() {
  const decoders = new Map()
  const examples = DESIGN_EXAMPLES.map((e) => {
    const group = e.id.split('.')[0]
    if (!decoders.has(group)) decoders.set(group, createDecoder())
    const decoder = decoders.get(group)
    const flow = FLOWS.find((f) => f.designExamples?.includes(e.id))
    const out = { id: e.id, dir: e.dir, message: e.message }
    if (e.excerpt) out.excerpt = e.excerpt
    if (e.context) out.context = e.context
    out.decoded = decoder.decode(e.message, e.dir, e.context)
    out.flow = `${flow.name}.json`
    return out
  })
  return {
    name: 'design-examples',
    description:
      'The exact json-v0 strings of design §5.7 (the same as the host decoding tests), each with its decoded form (named ops; enum and event names under "readable") and the conformance flow that reproduces it byte for byte (an excerpt: as the prefix of a message).',
    catalog: 1,
    examples,
  }
}

/**
 * Every conformance file: [relative path, content as text].
 * @returns {Promise<[string, string][]>}
 */
export async function generateAll() {
  const bundles = await buildApps([...new Set(FLOWS.map((f) => f.app))])
  /** @type {[string, string][]} */
  const files = []
  for (const flow of FLOWS) {
    files.push([`conformance/${flow.name}.json`, `${formatJson(await runFlow(flow, bundles.get(flow.app)))}\n`])
  }
  files.push(['conformance/design-examples.json', `${formatJson(designExamplesFile())}\n`])
  return files
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const files = await generateAll()
  if (process.argv.includes('--check')) {
    const stale = files.filter(([rel, text]) => {
      try {
        return readFileSync(join(root, rel), 'utf8') !== text
      } catch {
        return true
      }
    })
    if (stale.length) {
      console.error(
        `stale conformance files (run node scripts/gen-conformance.mjs): ${stale.map(([r]) => r).join(', ')}`,
      )
      process.exit(1)
    }
  } else {
    for (const [rel, text] of files) writeFileSync(join(root, rel), text)
    console.log(`wrote ${files.length} conformance files`)
  }
}
