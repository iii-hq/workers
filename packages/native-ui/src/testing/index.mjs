/**
 * The test harness (design §10.5): a bundle in quickjs-emscripten with the
 * native VM's globals (fake-clock timers, console, performance.now, no
 * eval), its heap cap and step deadline, driven turn by turn like the app's
 * WorkerVm loop (deliver, timers, microtasks) and answered by a fake host
 * that keeps the tree, the requests, the subscriptions and the deck.
 */

import { Buffer } from 'node:buffer'
import { getQuickJS } from 'quickjs-emscripten'
import { MessageRule } from '../messages.mjs'
import { inOrder } from '../mosaic.mjs'
import { missing } from '../opens.mjs'
import { placeTiles } from '../parts.mjs'
import { inOrder as drawnIn } from '../rows.mjs'
import { nearest, placed, placedLabels, pressAt, resizeTo } from '../surface.mjs'
import { readWholeFile } from './files.mjs'
import { HostTree } from './host-tree.mjs'
import { Microphone, RATE, tone } from './microphone.mjs'
import { badAccept, PersonFiles } from './person-files.mjs'
import { PRELUDE } from './prelude.mjs'
import {
  catalog,
  eventsByName,
  eventsByTag,
  propByName,
  requestsByMethod,
  slotSpec,
  typesByName,
  typesByTag,
} from './protocol.mjs'

export { createDecoder, decodeMessage } from './protocol.mjs'
export { HostTree }

/** A failure a fake host answers a request with (`calls` handlers throw it). */
export class HostError extends Error {
  constructor(code, message) {
    super(message)
    this.name = 'HostError'
    this.code = code
  }
}

/** The VM stopped for good (deadline, memory, a fatal reportError). */
export class VmFailure extends Error {
  constructor(kind, message) {
    super(`${kind}: ${message}`)
    this.name = 'VmFailure'
    this.kind = kind
  }
}

export const DEFAULT_ENV = Object.freeze({
  windowClass: 'compact',
  posture: 'flat',
  platform: 'android',
  visible: true,
  theme: 'dark',
  locale: 'en-US',
  online: true,
  timeZone: 'UTC',
  // width and height (catalogue 5), hinge (catalogue 7) and sendsFiles (catalogue 12) only when a test gives them: an
  // app reads 0, null and false by default, as before a host has measured its pages, and the recorded flows stay as they were.
})

const LOG_LEVELS = ['debug', 'info', 'warn', 'error']

/**
 * What the catalogue's deadlines are multiplied by: `III_NATIVE_UI_BUDGET_SCALE`,
 * else 1. The deadlines are wall time, like the device's, and a shared CI
 * runner is several times slower and noisier than a phone or a workstation (a
 * 42 ms step took over 250 ms there); CI sets 4. A deadline a test passes is
 * never scaled.
 */
function budgetScale() {
  const scale = Number(globalThis.process?.env?.III_NATIVE_UI_BUDGET_SCALE)
  return Number.isFinite(scale) && scale > 0 ? scale : 1
}
const URL_SCHEMES = /^(https?|mailto):/i

const pointCount = (series) => {
  if (!Array.isArray(series)) return 0
  return Array.isArray(series[0]) ? Math.max(...series.map((s) => (Array.isArray(s) ? s.length : 0))) : series.length
}
const lineCount = (text) => (typeof text === 'string' ? text.split('\n').length : 1)

/**
 * Whether a widget's form shows parameter `key` at `size` with these
 * values (catalog.json widget.param): its `sizes`, when it has them,
 * include the size, and every parameter its `when` names is shown and
 * equals the value (a `many` contains it). `seen` stops a loop.
 */
function paramShown(decl, key, size, values, seen = new Set()) {
  const p = decl.params.find((x) => x.key === key)
  if (!p || seen.has(key)) return false
  if (Array.isArray(p.sizes) && !p.sizes.includes(size)) return false
  const next = new Set(seen).add(key)
  return Object.entries(p.when ?? {}).every(([k, want]) => {
    if (!paramShown(decl, k, size, values, next)) return false
    const v = values[k]
    return Array.isArray(v) ? v.includes(want) : v === want
  })
}

/**
 * What the person presses, holds or chooses, among the events: what lets a recording start (micStart). A choice is what
 * they leave chosen. What they type, its submit, a scroll and a focus are none, on these types not even by these names.
 */
const TOUCHES = new Set(
  [
    ...['press', 'longPress', 'hold', 'shortcut', 'select', 'change', 'commit', 'drop'],
    ...['link', 'open', 'play', 'sort', 'filter', 'check', 'end'],
  ].map((name) => eventsByName.get(name).tag),
)
/** What a field says of its words. On a page or a widget they are the person's as a touch is, for what it saves as it closes. */
const WRITES = new Set(['change', 'submit', 'edit'].map((name) => eventsByName.get(name).tag))
const NO_TOUCH = {
  change: new Set(['TextField', 'Slider', 'Dial']),
  select: new Set(['Scroll', 'Lanes']),
  end: new Set(['Countdown']),
}
/** The answers that are one too, as given: presses on words the script chose, as a button of its page is. */
const PRESSED = {
  confirm: (answer) => answer?.ok === true,
  actionMenu: (answer) => answer?.index >= 0,
  toast: (answer) => answer?.action === true,
}
/** How long after one it may, and a widget may open the app or its Chat. */
const TOUCH_MS = 5_000
/** How long after one a page may hand on a file, to the clipboard, another app or a folder: its worker may draw it first. */
const FILE_MS = 60_000

/** The requests that put something over the page until the person answers. */
const OVER_THE_PAGE = new Set(['actionMenu', 'confirm', 'prompt'])

const BY_ITSELF =
  'a message or a widget of the Context calls by itself only what its reads names; any other waits for a touch'
/** The pieces that ask for a file of the worker as they are drawn, and where they have it. */
const FILES_OF = {
  Image: (p) => [p.file],
  Compare: (p) => [p.before, p.after],
  Markdown: (p) => Object.values(p.images ?? {}).map((image) => image?.file),
  // One with a poster asks for nothing until it is played.
  Video: (p) => (p.poster ? [] : [p.src]),
}
/** The requests that ask the person something, which no widget may: some host asks before each. */
const QUESTIONS = new Set([...OVER_THE_PAGE, 'openUrl', 'share', 'saveFile', 'filesPick'])

/** What is wrong with a text for the Chat's field, or null. Control characters and U+FFFC go: one of nothing else is an empty one. */
function badChatText(value) {
  const text = typeof value === 'string' ? value : ''
  const most = catalog.limits.maxChatTextChars
  if (/[^\p{Cc}\uFFFC]|[\t\n\r]/u.test(text) && text.length <= most) return null
  return `text is a string of 1 to ${most} characters`
}

/** The first request method of catalogue 6: an app of an older one knows none from here to the storage's. */
const CATALOG_6_METHODS = new Set(['chatStart', 'chatOpen', 'micStart', 'micSend', 'micStop', 'micDone'])

/** Those of catalogue 11. */
const CATALOG_11_METHODS = new Set(['filesPick', 'filesSend', 'filesDrop'])

/** That of catalogue 14. */
const CATALOG_14_METHODS = new Set(['reveal'])

/** An address that brings a file of the worker's to the person's device (catalogue 14, openUrl). */
const BRINGS = /^iii:[^?]*\?(save=downloads|save=as|open=app)$/

/** The requests that take a file of the worker from catalogue 7 on. */
const TAKE_FILES = new Set(['clipboardWrite', 'share', 'saveFile'])

const MODIFIERS = ['mod', 'shift', 'alt']
const NAMED_KEYS = new Set([
  ...['enter', 'space', 'backspace', 'delete', 'arrowup', 'arrowdown', 'arrowleft', 'arrowright'],
  ...['home', 'end', 'pageup', 'pagedown'],
])

/** The keys of a shortcut in one form (`shift+mod+j` is `mod+shift+j`), or null when the host skips them (media.shortcuts). */
function readKeys(keys) {
  if (typeof keys !== 'string') return null
  const parts = keys.split('+')
  const key = parts.pop()
  if (!(/^[a-z0-9/.,;'[\]=-]$/.test(key) || NAMED_KEYS.has(key))) return null
  if (new Set(parts).size !== parts.length || !parts.every((m) => MODIFIERS.includes(m))) return null
  return [...MODIFIERS.filter((m) => parts.includes(m)), key].join('+')
}

/** What a Button held can do next (media.hold): `out` cancels, and the system can take the touch at any time. */
const HOLD_NEXT = {
  none: ['start'],
  start: ['out', 'release', 'cancel'],
  back: ['out', 'release', 'cancel'],
  out: ['back', 'cancel'],
}

/** The name a held button goes by: one of a List's template can be held in two rows. */
const holdOf = (id, row) => (row ? `${id}:${JSON.stringify(row.key)}` : String(id))

/** The slot of the template that draws `item` of a List. */
function templateSlot(list, item) {
  const kindField = list.props.get(17)
  return 1 + (kindField ? Number(item[kindField] ?? 0) : 0)
}

const UNTOUCHED = 'nobody pressed, held or chose something on a widget of this app in the last 5 seconds'
const NOTHING_TO_RECORD_FROM =
  'nobody pressed, held or chose something on this page in the last 5 seconds, or a recording started from it already'
const NOTHING_TO_CHOOSE_FROM =
  'nobody pressed, held or chose something on this page in the last 5 seconds, or something else came of it already'

const UNTOUCHED_PAGE = 'nobody pressed, held or chose something on a page of this app in the last 60 seconds'

const NOT_BROUGHT = 'nobody pressed, held or chose something on a page of this app in the last 5 seconds'

/** Mosaic.actions. */
const slotOfActions = 3

const ARROWS = ['left', 'right', 'up', 'down']
const isWhole = (v, min, max) => Number.isInteger(v) && v >= min && v <= max
const isFraction = (v) => typeof v === 'number' && v >= 0 && v <= 1

/** A picture in the script's hands (Image.src): nothing else is drawn, an address least of all. */
const DATA_PICTURE = /^data:image\/(png|jpeg|webp);base64,./

const ids = (list) => (Array.isArray(list) ? list.map((x) => x?.id) : [])
const isPoint = ([i], prop) =>
  Number.isInteger(i) && i >= 0 && i < pointCount(prop('series')) ? null : 'is not a point'

/**
 * The `select` of the data types (nothing shown optimistically): why `args`
 * are not ones the host would send, or null. `prop(name)` reads the node's
 * prop, `node` is the host's, `clock` its time, `catalogOfApp` what the app declares.
 */
const DATA_SELECT = {
  Chart: ([i], prop, _, clock, catalogOfApp) => {
    // A live chart moves on: the host dropped the first `gone` points and added as many after the last.
    const { at: began, every } = prop('live') ?? {}
    const gone = began > 0 && every > 0 ? Math.max(0, Math.floor((clock - began) / every)) : 0
    // What is ahead goes on after the last one: of the bars, and since catalogue 8 of a line and an area.
    const ahead = prop('kind') === 'bar' || catalogOfApp >= 8
    const points = pointCount(prop('series')) + (ahead ? pointCount(prop('ahead')) : 0)
    return Number.isInteger(i) && i >= gone && i < points + gone ? null : 'is not a point'
  },
  Stat: isPoint,
  Steps: ([i], prop) => (Number.isInteger(i) && i >= 0 && i < (prop('items') ?? []).length ? null : 'is not a step'),
  CodeView: ([line], prop) => {
    const start = prop('startLine') ?? 1
    return Number.isInteger(line) && line >= start && line < start + lineCount(prop('text')) ? null : 'is not a line'
  },
  Waveform: ([f], prop) => {
    if (prop('source') === 'mic') return 'is no place to go to: source is mic,'
    return isFraction(f) ? null : 'is not a fraction 0..1'
  },
  Scroll: ([i], prop, node) => {
    if (prop('snap') === 'none') return 'is no place to stop: there is no snap'
    return Number.isInteger(i) && i >= 0 && i < (node.slots.get(0) ?? []).length ? null : 'is not a child'
  },
  Meter: ([i], prop) =>
    Number.isInteger(i) && i >= 0 && i < Math.min((prop('values') ?? []).length, catalog.limits.maxMeterSegments)
      ? null
      : 'is not a segment',
  // The one it is in is no button.
  Places: ([i], prop) =>
    Number.isInteger(i) && i >= 0 && i < (prop('titles') ?? []).length && i !== prop('at') ? null : 'is no other place',
  Sentence: ([id], prop) => (typeof id === 'string' && ids(prop('parts')).includes(id) ? null : 'is not a slot'),
  DataGrid: ([key], _, node) => (node.items.some((row) => row.key === key) ? null : 'is not the key of a row'),
  List: ([key], prop, node) => {
    if (!prop('follow')) return 'is chosen by the arrows, and there is no follow,'
    return node.items.some((it) => it[prop('keyField') || 'key'] === key) ? null : 'is not the key of an item'
  },
  Mosaic: ([key], prop, node) => {
    const keys = node.items.map((it) => it[prop('keyField') || 'key'])
    if (!keys.includes(key)) return 'is not the key of an item'
    return inOrder(keys, prop('lead') ?? null)[0] === key ? 'is the first piece, which a press opens,' : null
  },
  Timeline: ([track, mark, ...item], prop) => {
    const found = (prop('tracks') ?? []).find((t) => t?.id === track)
    if (!found) return 'is not a track'
    if (!found.spans) {
      if (item.length) return 'has an item, and the track has no spans'
      return mark === null || ids(found.marks).includes(mark) ? null : 'is not a mark of the track'
    }
    // Catalogue 8: a span, a mark beside them, and a block of a span.
    const span = found.spans.find((s) => s?.id === mark)
    if (mark !== null && !span && !ids(found.marks).includes(mark)) return 'is not a span nor a mark of the track'
    return item[0] === null || ids(span?.items).includes(item[0]) ? null : 'is not an item of the span'
  },
  // Catalogue 8: null is the middle, or anywhere on a ring with no arcs.
  Ring: ([arc], prop) => (arc === null || ids(prop('arcs')).includes(arc) ? null : 'is not an arc'),
  Blocks: ([id], prop) =>
    typeof id === 'string' && ids(prop('items')).includes(id) ? null : 'is not the id of a block',
  Dial: ([id], prop) => (ids(prop('marks')).includes(id) ? null : 'is not a mark'),
  HeatGrid: ([r, c], prop) => {
    const inside = (i, labels) => Number.isInteger(i) && i >= 0 && i < (labels ?? []).length
    return inside(r, prop('rows')) && inside(c, prop('columns')) ? null : 'is not a cell'
  },
  Treemap: ([id], prop) => ((prop('items') ?? []).some((t) => t?.id === id && t.value > 0) ? null : 'is not a tile'),
  Flow: ([id], prop) => ((prop('columns') ?? []).some((c) => ids(c).includes(id)) ? null : 'is not a node'),
}

/** How many decimals a number is written with. */
const decimalsOf = (n) => (String(n).split('.')[1] ?? '').length

/** Whether a Slider can stop at `v`: inside min..max, on a step from min, or at max. */
function onSlider(v, prop) {
  const min = prop('min') ?? 0
  const max = prop('max') ?? 100
  if (!(typeof v === 'number' && v >= min && v <= max)) return false
  const step = prop('step')
  if (!(step > 0) || v === max) return true
  const decimals = Math.max(decimalsOf(min), decimalsOf(step))
  return Number((min + Math.round((v - min) / step) * step).toFixed(decimals)) === v
}

const TIME_FORM = {
  time: /^([01]\d|2[0-3]):[0-5]\d$/,
  date: /^\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])$/,
  datetime: /^\d{4}-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01])T([01]\d|2[0-3]):[0-5]\d$/,
}

const jsonType = (v) => (v === null ? 'null' : Array.isArray(v) ? 'list' : typeof v)

/** What `value` holds at `path`, as ValueView reads it (undefined: nothing there). */
function at(value, path) {
  let v = value
  for (const step of path) {
    if (v === null || typeof v !== 'object') return undefined
    v = Array.isArray(v) === (typeof step === 'number') && Object.hasOwn(v, step) ? v[step] : undefined
  }
  return v
}

/** The ValueView hint for the value at `path`: the fields of every one that matches, the later winning. */
function hintAt(hints, path) {
  const matches = (h) =>
    Array.isArray(h?.path) &&
    h.path.length === path.length &&
    h.path.every((s, i) => s === path[i] || (s === null && typeof path[i] === 'number'))
  return Object.assign({}, ...(Array.isArray(hints) ? hints : []).filter(matches))
}

/** The args of a press on an Image: where, or its middle. */
function pictureTap(x = 0.5, y = 0.5) {
  if (!isFraction(x) || !isFraction(y)) throw new Error(`press: ${x}, ${y} is not on the picture (fractions 0..1)`)
  return [x, y]
}

/** Creates a host, evaluates `bundle` and waits for its `ready`; `init` goes with the first action. */
export async function createTestHost(options) {
  const QuickJS = await getQuickJS()
  const host = new TestHost(QuickJS, options)
  host._load()
  return host
}

class TestHost {
  constructor(QuickJS, options) {
    const o = options ?? {}
    if (typeof o.bundle !== 'string') throw new Error('createTestHost needs the bundle source')
    this.options = o
    this.ns = o.ns ?? 'demo'
    this.appKey = o.appKey ?? `worker:${this.ns}`
    this.catalog = o.catalog ?? catalog.catalogVersion
    this.envState = { ...DEFAULT_ENV, ...(o.env ?? {}) }
    this.calls = o.calls ?? {}
    this.uiAnswers = o.ui ?? {}
    this.strict = o.strict ?? true
    this.clock = o.now ?? 0
    // A test that gives the time gives it to the script's Date too.
    this.dates = o.now !== undefined
    const scale = budgetScale()
    this.stepBudgetMs = o.stepBudgetMs ?? catalog.limits.stepBudgetMs * scale
    this.loadBudgetMs = o.loadBudgetMs ?? catalog.limits.loadBudgetMs * scale
    this.maxMessageBytes = o.maxMessageBytes ?? catalog.limits.maxMessageBytes
    this.logSink = o.log ?? null

    /** VM → host messages, json-v0. */
    this.messages = []
    /** Every VM → host entry, parsed, in order. */
    this.ops = []
    /** Host → VM messages delivered, json-v0. */
    this.toVm = []
    /** Both directions in order: `{ dir: 'toVm' | 'fromVm', message }`. */
    this.transcript = []
    /** Every request: `{ reqId, method, args }` (method by name). */
    this.requests = []
    this.logs = []
    /** `reportError` requests: `{ message, stack?, fatal? }`. */
    this.errors = []
    /** Uncaught errors in the VM (a turn, a timer, a microtask). */
    this.exceptions = []
    /** Broken protocol guarantees. */
    this.violations = []
    this.toasts = []
    this.clipboard = []
    /** What the host fetched for the clipboard (catalogue 7): `{ file, as, mime, size, bytes }`. */
    this.clipboardFiles = []
    this.menus = []
    this.dialogs = []
    this.shared = []
    this.saved = []
    this.opened = []
    /** What `iii.openUrl` brings to the person's device (catalogue 14): `{ url, as, files? }`. */
    this.brought = []
    this.focusRequests = []
    /** What `iii.ui.reveal` showed: `{ node, key }`, a null key for the start. */
    this.revealed = []
    /** What `iii.chat` asked: `{ text }` or `{ session }`. */
    this.chats = []
    /** sub → { fn, args, filters }: the observers the app holds. */
    this.subscriptions = new Map()
    this.storage = new Map(Object.entries(o.storage ?? {}))
    /** The cards: `{ inst, name, params, reqId }` (reqId of the navPush that made it, or null). */
    this.deck = []
    /** Widgets mounted outside the deck (widget.v1): inst → `{id, params, surface}`. */
    this.widgetMounts = new Map()
    /** Requests nobody answered yet: reqId → { method, args }. */
    this.pending = new Map()
    this.ready = null
    this.failed = null
    this.model = new HostTree((p) => this._violation(p))
    this.queue = []
    this.inflight = new Set()
    this.outbox = []
    this.busyEdits = []
    /** reqId → the fake-clock time a pending `call` fails with `timeout`. */
    this.callDeadlines = new Map()
    /** A Countdown (`id`, or `id:key` in a List item) → the `until` the host has and whether its `end` is still to come. */
    this.countdowns = new Map()
    this.unmountedRoots = []
    /** Buttons held now: node id → the phase they are in. */
    this.held = new Map()
    /** The row of a DataGrid, or the item of a List, marked or unmarked last, by node id: where a shift click starts. */
    this.lastChecked = new Map()
    /** The person's last touch, `{at, inst}`: what a recording may start from. */
    this.touch = null
    /** The last one on a widget, the end of a hold too: what it may open the app or the Chat from. */
    this.widgetTouch = null
    /** The last one on a page, whatever used it since: what a file may go on the clipboard from. */
    this.pageTouch = null
    /** Requests whose file is on its way: reqId → its method. */
    this.fetching = new Map()
    /** The touch the last hold began with. */
    this.startOfHold = null
    /** What may be called while messages are drawn (message.itself), and the files their pieces asked for: node → JSON. */
    this.rule = new MessageRule()
    this.askedFiles = new Map()
    this.microphone = new Microphone(this)
    /** The person is being asked for the microphone, and said yes: it is remembered (media.mic). */
    this.askingForMic = false
    /** The person's own files (`iii.files`): what a pick chooses, and what the app keeps. */
    this.files = new PersonFiles(this)
    this.micAllowed = o.micAllowed ?? false
    this.nextInst = 1
    this.deadline = Number.POSITIVE_INFINITY
    this.reported = { exceptions: 0, violations: 0 }

    this.rt = QuickJS.newRuntime()
    this.rt.setMemoryLimit(o.memoryLimit ?? catalog.limits.heapBytesDefault)
    this.rt.setMaxStackSize(o.stackSize ?? 1024 * 1024)
    // Like the device's VM (iiiui_deadline_passed), the interrupt leaves a
    // flag: QuickJS turns an interrupt inside a promise job (a `.then`, the
    // code after an `await`) into a rejection, which nothing would report.
    this.rt.setInterruptHandler(() => {
      if (Date.now() <= this.deadline) return false
      this.interrupted = true
      return true
    })
    this.ctx = this.rt.newContext()
  }

  // ── VM plumbing ───────────────────────────────────────────────────────────

  _load() {
    const ctx = this.ctx
    const fns = [
      ctx.newFunction('hostLog', (level, text) => {
        this._log(ctx.getNumber(level), ctx.getString(text))
      }),
      ctx.newFunction('hostNow', () => ctx.newNumber(this.clock)),
      ctx.newFunction('hostFail', (kind, text) => {
        const where = ctx.getString(kind)
        const message = ctx.getString(text)
        // The prelude's timers and microtasks catch what a callback throws;
        // running out of memory there stops the VM, as on the device.
        if (/^InternalError: out of memory/.test(message)) this.outOfMemory = `the VM ran out of memory (${where})`
        else this.exceptions.push({ where, message })
      }),
      ctx.newFunction('hostSend', (text) => {
        const s = ctx.getString(text)
        if (Buffer.byteLength(s, 'utf8') > this.maxMessageBytes) return ctx.newNumber(1)
        this.outbox.push(s)
        return ctx.newNumber(0)
      }),
      ctx.newNumber(64),
      ctx.newNumber(this.dates ? 1 : 0),
    ]
    const prelude = this._unwrap(ctx.evalCode(PRELUDE, 'iiiui-prelude.js', { type: 'global', strict: true }), 'prelude')
    const hooks = this._unwrap(ctx.callFunction(prelude, ctx.undefined, ...fns), 'prelude')
    prelude.dispose()
    for (const f of fns) f.dispose()
    this.runTimersFn = ctx.getProp(hooks, 'runTimers')
    this.nextTimerFn = ctx.getProp(hooks, 'nextTimer')
    hooks.dispose()

    if (this.options.rawRequests) {
      ctx.setProp(ctx.global, '__IIIUI_TEST_RAW__', ctx.true)
    }
    if (this.options.ids) {
      const seed = this._unwrap(
        ctx.evalCode(`(${JSON.stringify(this.options.ids)})`, 'seed.js', { type: 'global' }),
        'seed',
      )
      ctx.setProp(ctx.global, '__IIIUI_TEST_IDS__', seed)
      seed.dispose()
    }

    this._budget(this.loadBudgetMs, 'load', () => {
      const r = ctx.evalCode(this.options.bundle, 'native.js', { type: 'global' })
      const v = this._unwrap(r, 'load', true)
      v?.dispose()
      this._runJobs('load')
    })
    this._drainOutbox()
    if (!this.ready) {
      this._fail('load', "This bundle didn't call defineApp (no ready during the load)")
    }
    // The app's version handshake (design §5.6): it never mounts a bundle
    // that needs a newer catalogue, and shows "Needs a newer iii app".
    if (missing({ catalog: this.catalog, draws: this._draws() }, this.ready).length) {
      this._fail('catalog', `the bundle needs catalog ${this.ready.catalog}; this host renders ${this.catalog}`)
    }
    if (this.options.autoInit !== false) this._enqueue([1, this.initInfo()])
    this._report()
  }

  /** What it draws before its turn: never an older one's number, nor its own. */
  _draws() {
    return (this.envState.draws ?? []).filter((version) => version > this.catalog)
  }

  /** The `init` info this host sends (design §5.6). */
  initInfo() {
    const env = { ...this.envState }
    // An app of an older catalogue doesn't know the key.
    if (this.catalog < 5) {
      delete env.timeZone
      delete env.width
      delete env.height
    }
    if (this.catalog < 7) delete env.hinge
    if (this.catalog < 12) delete env.sendsFiles
    if (env.draws) env.draws = this._draws()
    return {
      catalog: this.catalog,
      features: [...catalog.features],
      host: this.options.host ?? 'android 0.1.0',
      engine: this.options.engine ?? 'quickjs-emscripten 0.31.0',
      app: { key: this.appKey, ns: this.ns },
      env,
    }
  }

  /**
   * Runs `fn` under a deadline of `ms`. Once the deadline passed the step
   * failed, whatever the script did with the interrupt (QuickJS turns one in
   * a promise job into a rejection): the device's VM reports
   * IIIUI_INTERRUPTED and drops the VM.
   */
  _budget(ms, where, fn) {
    this.deadline = Date.now() + ms
    this.interrupted = false
    this.outOfMemory = null
    try {
      return fn()
    } finally {
      this.deadline = Number.POSITIVE_INFINITY
      if (this.interrupted) {
        this.interrupted = false
        this._fail('watchdog', `a script ran for more than ${ms} ms (${where})`)
      }
      if (this.outOfMemory) this._fail('memory', this.outOfMemory)
    }
  }

  /** The value of a VM call result, or null after recording its error (fatal ones throw). */
  _unwrap(result, where, keep = false) {
    if (result.error) {
      const err = this.ctx.dump(result.error)
      result.error.dispose()
      const message = err && typeof err === 'object' ? `${err.name}: ${err.message}` : String(err)
      if (/interrupted/i.test(message)) {
        const ms = where === 'load' ? this.loadBudgetMs : this.stepBudgetMs
        this._fail('watchdog', `a script ran for more than ${ms} ms (${where})`)
      }
      if (/out of memory/i.test(message)) this._fail('memory', `the VM ran out of memory (${where})`)
      this.exceptions.push({ where, message, stack: err?.stack })
      if (where === 'prelude' || where === 'load') this._fail(where, message)
      return null
    }
    if (!keep) return result.value
    return result.value
  }

  _runJobs(where) {
    const r = this.rt.executePendingJobs(-1)
    if (r.error) {
      this._unwrap(r, where)
      return
    }
    r.dispose?.()
  }

  _fail(kind, message) {
    this.failed ??= { kind, message }
    throw new VmFailure(kind, message)
  }

  _violation(problem) {
    this.violations.push(problem)
  }

  _log(level, message) {
    const entry = { level: LOG_LEVELS[level] ?? 'info', message }
    this.logs.push(entry)
    this.logSink?.(entry.level, message)
  }

  _enqueue(entry, key) {
    // What is on screen changes with an entry that says so.
    this.rule.beside(this.deck.length + [...this.widgetMounts.values()].filter((m) => !m.chat).length, this.clock)
    if (entry[0] === 4 || (entry[0] === 2 && WRITES.has(entry[2]))) this._wrote(entry[1])
    if (entry[0] === 2) this._acted(entry[1], entry[1], entry[2], entry[3])
    else if (entry[0] === 3) this._acted(entry[1], entry[3], entry[4], entry[5])
    const text = JSON.stringify(entry)
    if (key) {
      const i = this.queue.findIndex((q) => q.key === key)
      if (i >= 0) {
        this.queue[i] = { text, key }
        return
      }
    }
    this.queue.push({ text, key })
  }

  /** The script is told `event` of node `id`, drawn where node `place` is (itself, or the List of its row): is it a touch? */
  _acted(place, id, event, args) {
    if (!TOUCHES.has(event)) return
    const { name } = eventsByTag.get(event)
    if (NO_TOUCH[name]?.has(typesByTag.get(this.model.nodes.get(id)?.type)?.name)) return
    const touch = { at: this.clock, inst: this._instanceOf(place) }
    const phase = name === 'hold' ? args?.[0] : null
    if (phase === 'out' || phase === 'back') return
    if (phase === 'release' || phase === 'cancel') {
      // No recording begins that nobody holds: the touch of the start goes with it.
      this._forgetStart()
      if (phase === 'cancel') return
      // Whoever talked for longer than a touch lasts still opens the Chat.
    } else {
      this.touch = touch
      if (this.deck.some((c) => c.inst === touch.inst)) this.pageTouch = touch
    }
    if (phase === 'start') this.startOfHold = touch
    if (this.widgetMounts.has(touch.inst)) this.widgetTouch = touch
    this.rule.press(this._inChat(touch.inst) ? touch.inst : 0, touch.at)
  }

  _wrote(id) {
    if (!this._inChat(this._instanceOf(id))) this.rule.press(0, this.clock)
  }

  /** The hold is over, or its button went: the touch of its start doesn't count any more, another one does. */
  _forgetStart() {
    if (this.startOfHold) this.rule.takeBack(this._inChat(this.startOfHold.inst) ? this.startOfHold.inst : 0)
    if (this.touch === this.startOfHold) this.touch = null
    if (this.widgetTouch === this.startOfHold) this.widgetTouch = null
    if (this.pageTouch === this.startOfHold) this.pageTouch = null
  }

  /** No touch counts any more: a recording was asked for with it, the person stopped one, or left the page. */
  _forgetTouch() {
    this.touch = null
    this.widgetTouch = null
  }

  _lately(touch, ms = TOUCH_MS) {
    return touch !== null && this.clock - touch.at <= ms
  }

  _timerDue() {
    const r = this.ctx.callFunction(this.nextTimerFn, this.ctx.undefined)
    const v = this._unwrap(r, 'nextTimer')
    const due = v ? this.ctx.getNumber(v) : -1
    v?.dispose()
    return due >= 0 && due <= this.clock ? true : due
  }

  /** One VM turn: deliver the queue, run due timers, run microtasks, then read what the VM sent. */
  _turn() {
    if (this.failed) throw new VmFailure(this.failed.kind, this.failed.message)
    const entries = this.queue.splice(0)
    const unmounted = this.unmountedRoots.splice(0)
    this._budget(this.stepBudgetMs, 'deliver', () => {
      if (entries.length) {
        const message = `[${entries.map((e) => e.text).join(',')}]`
        this.toVm.push(message)
        this.transcript.push({ dir: 'toVm', message })
        const receive = this.ctx.getProp(this.ctx.global, '__vm_receive')
        if (this.ctx.typeof(receive) !== 'function') {
          receive.dispose()
          this._fail('protocol', 'the bundle defines no __vm_receive')
        }
        const arg = this.ctx.newString(message)
        if (this.ctx.typeof(arg) !== 'string') {
          // No room for the message itself: the device's deliver fails the same way.
          arg.dispose()
          receive.dispose()
          this._fail('memory', 'the VM ran out of memory (deliver)')
        }
        this._unwrap(this.ctx.callFunction(receive, this.ctx.undefined, arg), 'deliver')?.dispose()
        arg.dispose()
        receive.dispose()
      }
    })
    this._budget(this.stepBudgetMs, 'timers', () => {
      this._unwrap(this.ctx.callFunction(this.runTimersFn, this.ctx.undefined), 'timers')?.dispose()
    })
    this._budget(this.stepBudgetMs, 'jobs', () => this._runJobs('jobs'))
    for (const id of unmounted) this.model.touched.add(id)
    this._drainOutbox()
    if (unmounted.length) this.model.endOfMessage()
  }

  _drainOutbox() {
    while (this.outbox.length) this._receive(this.outbox.shift())
  }

  _receive(message) {
    // Edits the person made while the VM ran reach the host before this message.
    for (const { id, text } of this.busyEdits.splice(0)) {
      this._enqueue([4, id, this.model.edit(id, text), text], `text:${id}`)
    }
    this.messages.push(message)
    this.transcript.push({ dir: 'fromVm', message })
    let entries
    try {
      entries = JSON.parse(message)
    } catch {
      return this._violation(`a message is not JSON: ${message.slice(0, 80)}`)
    }
    if (!Array.isArray(entries) || entries.length === 0)
      return this._violation(`a message must be a non-empty array: ${message}`)
    for (const e of entries) {
      this.ops.push(e)
      if (!Array.isArray(e)) {
        this._violation(`an entry is not an array: ${JSON.stringify(e)}`)
        continue
      }
      if (e[0] === 20) this._request(e[1], e[2], e[3] ?? {})
      else if (e[0] === 23) {
        if (this.ready) this._violation('ready came twice')
        this.ready = e[1]
        const ofContext = (e[1]?.widgets ?? []).filter((w) => w.context)
        this.rule = new MessageRule(
          e[1]?.messages,
          ofContext.map(({ id, context }) => ({ id, reads: context.reads })),
        )
      } else this.model.apply(e)
    }
    this.model.endOfMessage()
    this._filesOfMessages()
    this._watchCountdowns()
    this._holds()
  }

  /**
   * Every Countdown on a page, one per item inside a List template: `end`
   * is owed once per `until`, unless it was past when the host got it.
   */
  _watchCountdowns() {
    if (!this.model.countdowns.size && !this.countdowns.size) return
    const seen = new Map()
    const see = (id, key, until, event) => {
      const name = key === undefined ? String(id) : `${id}:${JSON.stringify(key)}`
      const had = this.countdowns.get(name)
      if (typeof until !== 'number') return
      seen.set(name, had?.until === until ? had : { id, until, owed: until > this.clock, event })
    }
    const end = eventsByName.get('end').tag
    for (const n of this.model.walk()) {
      if (this.model.countdowns.has(n.id)) see(n.id, undefined, n.props.get(16), [2, n.id, end, []])
      if (!n.items) continue
      for (const [slot, list] of n.slots) {
        if (!slotSpec(n.type, slot)?.template) continue
        for (const c of list.flatMap((id) => [...this._subtree(id)])) {
          if (!this.model.countdowns.has(c.id)) continue
          const until = c.props.get(16)
          for (const item of n.items) {
            if (templateSlot(n, item) !== slot) continue
            const path = until?.[catalog.binding.key]
            const key = item[this.model.keyField(n)]
            see(c.id, key, path ? at(item, path.split('.')) : until, [3, n.id, key, c.id, end, []])
          }
        }
      }
    }
    this.countdowns = seen
  }

  /** Sends the `end` of every Countdown that got to zero, while the app is in front. */
  _endCountdowns() {
    if (!this.envState.visible) return
    for (const c of this.countdowns.values()) {
      if (!c.owed || c.until > this.clock) continue
      c.owed = false
      if ((this.model.nodes.get(c.id)?.props.get(2) ?? 0) & (1 << eventsByName.get('end').tag)) this._enqueue(c.event)
    }
  }

  /** When the next Countdown gets to zero, on the fake clock. */
  _nextCountdown() {
    let next = Number.POSITIVE_INFINITY
    for (const c of this.countdowns.values()) if (c.owed && c.until > this.clock) next = Math.min(next, c.until)
    return next
  }

  /** Throws the problems of the last action in strict mode. */
  _report() {
    if (!this.strict) return
    const exceptions = this.exceptions.slice(this.reported.exceptions)
    const violations = this.violations.slice(this.reported.violations)
    this.reported = { exceptions: this.exceptions.length, violations: this.violations.length }
    const problems = [
      ...exceptions.map((e) => `uncaught in ${e.where}: ${e.message}`),
      ...violations.map((v) => `protocol: ${v}`),
    ]
    if (problems.length) throw new Error(`native-ui test host:\n  ${problems.join('\n  ')}`)
  }

  // ── Requests ──────────────────────────────────────────────────────────────

  /** The host's policy: calls and observers name functions `<ns>::…`; never `iii::` or `engine::`. */
  _allowed(id) {
    return typeof id === 'string' && id.startsWith(`${this.ns}::`) && !/^(iii|engine)::/.test(id)
  }

  _respond(reqId, ok, value) {
    this.callDeadlines.delete(reqId)
    const asked = this.pending.get(reqId)
    if (!this.pending.delete(reqId)) return
    if (ok && PRESSED[asked.method]?.(value)) {
      this.touch = { at: this.clock, inst: this.deck.at(-1)?.inst }
      // With no page open the toast is a widget's.
      if (this._fromWidget()) this.widgetTouch = this.touch
      else this.pageTouch = this.touch
      this.rule.press(0, this.clock)
    }
    this._enqueue([8, reqId, ok ? 1 : 0, ok ? (value === undefined ? null : value) : value])
  }

  _error(reqId, code, message) {
    this._respond(reqId, false, { code, message })
  }

  /** Answers with `value`, or later when it is a promise (or a function returning one). */
  _answer(reqId, value, map = (v) => v) {
    const settle = (v) => this._respond(reqId, true, map(v))
    const failed = (e) =>
      this._error(reqId, typeof e?.code === 'string' ? e.code : 'invocation_failed', e?.message ?? String(e))
    if (typeof value === 'function' || (value && typeof value.then === 'function')) {
      this._track(
        Promise.resolve()
          .then(() => (typeof value === 'function' ? value() : value))
          .then(settle, failed),
      )
      return
    }
    settle(value)
  }

  /** `settle` waits for `promise` when it is about to be done. */
  _track(promise) {
    this.inflight.add(promise)
    promise.finally(() => this.inflight.delete(promise))
  }

  /** Calls `fn` of `calls` with `payload`, as the host calls the worker: its answer, or a promise of it. */
  _invoke(fn, payload) {
    if (!this._allowed(fn)) throw new HostError('forbidden', `${this.ns} may only call ${this.ns}::… functions`)
    const handler = this.calls[fn]
    if (handler === undefined) throw new HostError('function_not_found', `Function ${fn} not found`)
    return typeof handler === 'function' ? handler(payload, this) : handler
  }

  _request(reqId, method, args) {
    const name = requestsByMethod.get(method)?.name
    this.requests.push({ reqId, method: name ?? method, args })
    this.pending.set(reqId, { method: name ?? method, args })
    const ns = this.ns
    const ui = this.uiAnswers
    const since = CATALOG_6_METHODS.has(name)
      ? 6
      : CATALOG_11_METHODS.has(name)
        ? 11
        : CATALOG_14_METHODS.has(name)
          ? 14
          : 1
    if (this.catalog < since && !this._draws().includes(since)) {
      return this._error(reqId, 'unsupported', `unknown request method ${method}`)
    }
    // An older host reads no file: the SDK refuses it before this.
    if (TAKE_FILES.has(name) && args.file !== undefined && this.catalog < 7) {
      return this._error(reqId, 'unsupported', `${name} takes a file from catalogue 7 on`)
    }
    // Home draws no question: with no page open one would wait, and come up out of its place when the app opens.
    const own = name === 'openUrl' && this._ownAddress(args.url)
    // The Chat has where to ask, for a message somebody has just touched.
    const link = name === 'openUrl' && this._lately(this.widgetTouch) && this._inChat(this.widgetTouch.inst)
    if (QUESTIONS.has(name) && !own && !link && !this.deck.length) {
      return this._error(reqId, 'forbidden', "a widget can't ask: open a page, or ask on the button itself")
    }
    switch (name) {
      case 'call': {
        if (!this._allowed(args.fn)) return this._error(reqId, 'forbidden', `${ns} may only call ${ns}::… functions`)
        if (!this.rule.mayCall(args.fn, this.clock)) {
          return this._error(reqId, 'forbidden', `${args.fn}: ${BY_ITSELF}`)
        }
        // Like the device host: the call fails after its timeoutMs (default
        // limits.callTimeoutMsDefault, at most callTimeoutMsMax) on the fake clock.
        const limits = catalog.limits
        const asked = Number.isInteger(args.timeoutMs) ? args.timeoutMs : limits.callTimeoutMsDefault
        this.callDeadlines.set(reqId, this.clock + Math.min(Math.max(asked, 1), limits.callTimeoutMsMax))
        return this._answer(reqId, () => this._invoke(args.fn, args.payload ?? null))
      }
      case 'on':
        if (!this._allowed(args.fn)) return this._error(reqId, 'forbidden', `${ns} may only observe ${ns}::… functions`)
        this.subscriptions.set(args.sub, { fn: args.fn, args: args.args ?? {}, filters: args.filters ?? {} })
        return this._respond(reqId, true, null)
      case 'off':
        this.subscriptions.delete(args.sub)
        return this._respond(reqId, true, null)
      case 'navPush': {
        if (!this.ready?.pages.some((p) => p.name === args.page)) {
          return this._error(reqId, 'invalid', `"${args.page}" is not a page of this app`)
        }
        const params = args.params ?? {}
        // From a widget, with the app closed: it opens at its root, and the page goes on top.
        if (this._fromWidget() && this.catalog >= 6) {
          if (!this._lately(this.widgetTouch)) return this._error(reqId, 'forbidden', UNTOUCHED)
          this._forgetTouch()
          const root = this.nextInst++
          this.deck.push({ inst: root, name: 'root', params: {}, reqId: null })
          this._enqueue([6, root, 'root', {}])
        }
        const top = this.deck.at(-1)
        if (top && top.name === args.page && JSON.stringify(top.params) === JSON.stringify(params)) {
          return this._respond(reqId, true, { result: null })
        }
        const inst = this.nextInst++
        this._forgetTouch()
        this.deck.push({ inst, name: args.page, params, reqId })
        this._otherPage()
        return this._enqueue([6, inst, args.page, params])
      }
      case 'navPop': {
        const top = this.deck.at(-1)
        if (!top || top.inst !== args.page || top.reqId === null) {
          return this._error(reqId, 'invalid', `page ${args.page} is not the top card`)
        }
        this._popTop(args.result ?? null)
        return this._respond(reqId, true, null)
      }
      case 'navReplace': {
        const card = this.deck.find((c) => c.inst === args.page)
        if (!card) return this._error(reqId, 'invalid', `page ${args.page} is not on the deck`)
        if (!this.ready?.pages.some((p) => p.name === args.name)) {
          return this._error(reqId, 'invalid', `"${args.name}" is not a page of this app`)
        }
        if (card === this.deck.at(-1)) {
          this._forgetTouch()
          this._otherPage()
        }
        this._unmountCard(card.inst)
        card.inst = this.nextInst++
        card.name = args.name
        card.params = args.params ?? {}
        this._enqueue([6, card.inst, card.name, card.params])
        return this._respond(reqId, true, null)
      }
      case 'navPopToRoot':
        while (this.deck.at(-1)?.reqId != null) this._popTop(null)
        return this._respond(reqId, true, null)
      case 'toast': {
        const toast = { text: args.text, kind: catalog.enums.toastKind[args.kind ?? 0] }
        if (typeof args.action !== 'string') {
          this.toasts.push(toast)
          return this._respond(reqId, true, null)
        }
        this.toasts.push({ ...toast, action: args.action })
        return this._answer(reqId, ui.toast ? () => ui.toast(args, this) : false, (tapped) => ({
          action: tapped === true,
        }))
      }
      case 'actionMenu':
        this.menus.push(args)
        return this._answer(reqId, ui.actionMenu ? () => ui.actionMenu(args, this) : -1, (index) => ({ index }))
      case 'confirm':
        this.dialogs.push({ kind: 'confirm', ...args })
        return this._answer(reqId, ui.confirm ? () => ui.confirm(args, this) : false, (ok) => ({ ok: ok === true }))
      case 'prompt':
        this.dialogs.push({ kind: 'prompt', ...args })
        return this._answer(reqId, ui.prompt ? () => ui.prompt(args, this) : null, (text) => ({ text: text ?? null }))
      case 'focus':
        this.focusRequests.push(args)
        return this._respond(reqId, true, null)
      case 'reveal': {
        const n = this.model.nodes.get(args.node)
        if (!n?.items || n.type === typesByName.get('DataGrid').tag) {
          return this._error(reqId, 'invalid', `node ${args.node} is not a List nor a Mosaic`)
        }
        const keyField = this.model.keyField(n)
        const shown = args.key === undefined || n.items.some((it) => it[keyField] === args.key)
        if (shown) this.revealed.push({ node: args.node, key: args.key ?? null })
        return this._respond(reqId, true, { shown })
      }
      case 'clipboardWrite':
        return this._copy(reqId, args)
      case 'openUrl':
        if (own && (args.files !== undefined || BRINGS.test(args.url))) return this._bring(reqId, args)
        if (own) {
          // An address of the worker's own (catalogue 10): the app opens it, and asks nobody.
          if (this._fromWidget() && !this._lately(this.widgetTouch)) return this._error(reqId, 'forbidden', UNTOUCHED)
          this.opened.push(args.url)
          return this._respond(reqId, true, { opened: true })
        }
        if (!URL_SCHEMES.test(String(args.url))) return this._error(reqId, 'forbidden', 'only http, https and mailto')
        this.opened.push(args.url)
        return this._answer(reqId, ui.openUrl ? () => ui.openUrl(args.url, this) : true, (opened) => ({
          opened: opened === true,
        }))
      case 'share':
        if (args.file !== undefined) return this._handOver(reqId, name, args, this.shared, null)
        if (args.text === undefined && args.data === undefined) {
          return this._error(reqId, 'invalid', 'share takes text, data or a file')
        }
        this.shared.push(args)
        return this._respond(reqId, true, null)
      case 'saveFile': {
        const saved = { path: `Downloads/iii/${args.filename}` }
        if (args.file !== undefined) return this._handOver(reqId, name, args, this.saved, saved)
        if (args.data === undefined) return this._error(reqId, 'invalid', 'saveFile takes data or a file')
        this.saved.push(args)
        return this._respond(reqId, true, saved)
      }
      case 'chatStart': {
        const why = badChatText(args.text)
        return why ? this._error(reqId, 'invalid', why) : this._openChat(reqId, args)
      }
      case 'chatOpen': {
        if (typeof args.session !== 'string' || !args.session) {
          return this._error(reqId, 'invalid', 'session is the id of a conversation')
        }
        // An app of an older catalogue doesn't know the text: it opens the conversation without it.
        if (this.catalog < 9) return this._openChat(reqId, { session: args.session })
        const why = args.text === undefined || args.text === null ? null : badChatText(args.text)
        return why ? this._error(reqId, 'invalid', why) : this._openChat(reqId, args)
      }
      case 'micStart':
        return this._startMic(reqId, args)
      case 'micSend': {
        const { id, to } = args
        if (!to || typeof to.fn !== 'string') return this._error(reqId, 'invalid', 'to is {fn, args}')
        if (!this._allowed(to.fn)) return this._error(reqId, 'forbidden', `${ns} may only call ${ns}::… functions`)
        const why = this.microphone.sendTo(id, to)
        return why ? this._error(reqId, 'invalid', why) : this._respond(reqId, true, null)
      }
      case 'micStop':
        if (this.microphone.running?.id === args.id) this.microphone.end('stopped')
        return this.microphone.whenOver(args.id, () => this._respond(reqId, true, null))
      case 'micDone':
        return this.microphone.whenOver(args.id, (ended) => {
          if (ended) this._respond(reqId, true, ended)
          else this._error(reqId, 'invalid', `there is no recording ${args.id}`)
        })
      case 'filesPick':
        return this._pickFiles(reqId, args)
      case 'filesSend':
        return this.files._send(reqId, args, BY_ITSELF)
      case 'filesDrop':
        return this.files._drop(reqId, args.id)
      case 'storageGet':
        return this._respond(reqId, true, { value: this.storage.has(args.key) ? this.storage.get(args.key) : null })
      case 'storageSet': {
        const size = Buffer.byteLength(JSON.stringify(args.value ?? null), 'utf8')
        let total = size
        for (const [k, v] of this.storage) if (k !== args.key) total += Buffer.byteLength(JSON.stringify(v), 'utf8')
        if (size > catalog.limits.maxStorageValueBytes || total > catalog.limits.maxStorageBytesPerWorker) {
          return this._error(reqId, 'quota', 'storage is full')
        }
        this.storage.set(args.key, args.value ?? null)
        return this._respond(reqId, true, null)
      }
      case 'storageRemove':
        this.storage.delete(args.key)
        return this._respond(reqId, true, null)
      case 'storageKeys':
        return this._respond(reqId, true, { keys: [...this.storage.keys()] })
      case 'reportError':
        this.errors.push(args)
        if (args.fatal) this.failed ??= { kind: 'reported', message: args.message }
        return this._respond(reqId, true, null)
      default:
        return this._error(reqId, 'unsupported', `unknown request method ${method}`)
    }
  }

  /** An address of the app's own worker, `iii://<ns>/…`, in an app that opens them (catalogue 10). */
  _ownAddress(url) {
    return this.catalog >= 10 && String(url).startsWith(`iii://${this.ns}/`)
  }

  /** `openUrl` of an address that brings files to the person's device (catalogue 14): in `brought`, once it was asked. */
  _bring(reqId, { url, files }) {
    const [address, asks] = url.split('?')
    const most = catalog.limits.maxFilesSaved
    const names = (list) => list.length <= most && list.every((f) => typeof f === 'string' && f && !f.includes('/'))
    const several = files !== undefined
    if (
      several !== address.endsWith('/') ||
      (several && !(asks === 'save=downloads' && files.length && names(files)))
    ) {
      return this._error(
        reqId,
        'invalid',
        `${url} with files: a folder's address, ?save=downloads and 1 to ${most} names`,
      )
    }
    if (!this.deck.length || !this._lately(this.pageTouch)) return this._error(reqId, 'forbidden', NOT_BROUGHT)
    this.brought.push({ url: address, as: asks, ...(several ? { files } : {}) })
    return this._respond(reqId, true, { opened: true })
  }

  /** A request comes from a widget: one is on screen, and none of the app's pages. It doesn't say which. */
  _fromWidget() {
    return !this.deck.length && this.widgetMounts.size > 0
  }

  /** A message of the Chat, or a widget beside it: there because somebody opened a conversation. */
  _inChat(inst) {
    return this.widgetMounts.get(inst)?.chat !== undefined
  }

  /** What a violation calls the message, or the widget of the Context, `inst`. */
  _nameInChat(inst) {
    const { id, chat } = this.widgetMounts.get(inst)
    return chat === 'context' ? `the widget "${id}" of the Context` : `the message "${id}"`
  }

  /**
   * What the pieces of the messages, and of the widgets of the Context, ask for as they are drawn (message.itself): a
   * file that waits for a press, and a RemoteScreen, are drawn as a failure in the iii app, so a test hears of them.
   */
  _filesOfMessages() {
    for (const [inst, root] of this.model.roots) {
      if (!this._inChat(inst)) continue
      const where = this._nameInChat(inst)
      for (const { id } of this._subtree(root)) {
        const { type, props = {} } = this.model.view(id)
        if (type === 'RemoteScreen' && !this.askedFiles.has(id)) {
          this.askedFiles.set(id, type)
          if (!this.rule.mayStream(inst)) this._violation(`RemoteScreen ${id} is in ${where}: it is in none`)
        }
        const files = (FILES_OF[type]?.(props) ?? []).filter((file) => typeof file?.fn === 'string')
        const asked = JSON.stringify(files)
        if (!files.length || this.askedFiles.get(id) === asked) continue
        this.askedFiles.set(id, asked)
        for (const { fn } of files) {
          if (this.rule.mayRead(inst, fn, this.clock)) continue
          this._violation(`${type} ${id} of ${where} shows a file of ${fn}: ${BY_ITSELF}`)
        }
      }
    }
  }

  /** `clipboardWrite`: words, or a file (catalogue 7) for a page somebody touched. */
  _copy(reqId, { text, file, as }) {
    if ((text === undefined) === (file === undefined)) {
      return this._error(reqId, 'invalid', 'the clipboard takes text or a file, one of them')
    }
    if (file === undefined) {
      if (!this.rule.mayAct(this.clock)) {
        return this._error(
          reqId,
          'forbidden',
          'a message or a widget of the Context copies nothing by itself: it waits for a touch',
        )
      }
      this._giveUp('clipboardWrite', 'something else was copied')
      this.clipboard.push(text)
      return this._respond(reqId, true, null)
    }
    if (as !== 'image' && as !== 'text') return this._error(reqId, 'invalid', 'as is "image" or "text"')
    if (!this.deck.length) return this._error(reqId, 'forbidden', "a widget can't put a file on the clipboard")
    if (!this._lately(this.pageTouch, FILE_MS)) return this._error(reqId, 'forbidden', UNTOUCHED_PAGE)
    this._fetchFor(reqId, 'clipboardWrite', file, as === 'image' ? 'picture' : 'text', ({ bytes, size, mime }) => {
      this.clipboardFiles.push({ file, as, mime, size, bytes })
      if (as === 'text') this.clipboard.push(new TextDecoder().decode(bytes))
      return null
    })
  }

  /** `share` and `saveFile` with a file (catalogue 7), for a page somebody touched: in `list` with its type and size, once all of it came. */
  _handOver(reqId, name, args, list, answer) {
    const { file, data, filename } = args
    if (data !== undefined) return this._error(reqId, 'invalid', `${name} takes data or a file, one of them`)
    if (typeof filename !== 'string' || !filename) return this._error(reqId, 'invalid', 'a file needs a filename')
    if (!this._lately(this.pageTouch, FILE_MS)) return this._error(reqId, 'forbidden', UNTOUCHED_PAGE)
    this._fetchFor(reqId, name, file, undefined, ({ size, mime }) => {
      list.push({ mime, ...args, size })
      return answer
    })
  }

  /**
   * Fetches `file` for a request, as the host does for a node (media.file), and answers with what `done` makes of it.
   * `type`: what takes it (files.mjs). A newer copy, or the page or the app that goes, gives it up (`_giveUp`).
   */
  _fetchFor(reqId, name, file, type, done) {
    if (!this._isFile(file)) {
      return this._error(reqId, 'forbidden', `a file is one of ${this.ns}: its fn is ${this.ns}::…`)
    }
    if (name === 'clipboardWrite') this._giveUp(name, 'something else was copied')
    this.fetching.set(reqId, name)
    this._answer(reqId, async () => {
      try {
        const read = await readWholeFile(file, async (payload) => this._invoke(file.fn, payload), { type })
        // Given up meanwhile: it was answered, and nothing comes of the file.
        return this.pending.has(reqId) ? done(read) : null
      } finally {
        this.fetching.delete(reqId)
      }
    })
  }

  /** The requests of `method` whose file isn't there yet end here. */
  _giveUp(method, why) {
    for (const [reqId, name] of this.fetching) {
      if (name !== method) continue
      this.fetching.delete(reqId)
      this._error(reqId, 'cancelled', why)
    }
  }

  /** Another page is on top, or none: nothing is shared any more; with none the app is closed. */
  _otherPage() {
    this._giveUp('share', 'the page was left')
    this.files._left()
    if (this.deck.length) return
    this._giveUp('clipboardWrite', 'the app was closed')
    this._giveUp('saveFile', 'the app was closed')
  }

  _openChat(reqId, args) {
    if (this._fromWidget() && !this._lately(this.widgetTouch)) return this._error(reqId, 'forbidden', UNTOUCHED)
    const { chat } = this.uiAnswers
    this.chats.push(args)
    this._answer(reqId, chat ? () => chat(args, this) : true, (opened) => ({ opened: opened === true }))
  }

  /**
   * `micStart`: who may record, then what the person (or the system) says, `ui.mic`: asked until it is yes. The
   * question takes the touch, so it ends a hold (media.hold); without a microphone, a `ui.mic` that throws, none comes.
   */
  _startMic(reqId, args) {
    const onScreen = this.envState.visible !== false && (this.deck.length > 0 || this.widgetMounts.size > 0)
    if (!onScreen) return this._error(reqId, 'forbidden', 'nothing of this app is on screen')
    if (!this._lately(this.touch)) return this._error(reqId, 'forbidden', NOTHING_TO_RECORD_FROM)
    if (this.askingForMic || this.microphone.running) return this._error(reqId, 'busy', 'a recording runs already')
    // One touch starts one recording at most, and a no uses it up as well: only `busy` leaves it.
    this._forgetTouch()
    this.askingForMic = true
    this._answer(reqId, async () => {
      try {
        if (!this.micAllowed) {
          const { mic } = this.uiAnswers
          const says = mic ? mic(args, this) : true
          this._endHolds()
          this.micAllowed = (await says) === true
        }
        if (!this.micAllowed) throw new HostError('denied', 'The microphone is not allowed')
        return this.microphone.start(args)
      } finally {
        this.askingForMic = false
      }
    })
  }

  /** `filesPick`: who may ask for files, then what the test says the person chose (`files.next`). */
  _pickFiles(reqId, args) {
    const why = badAccept(args.accept)
    if (why) return this._error(reqId, 'invalid', why)
    // One on a widget doesn't count, with a page of the app behind it either.
    const onPage = this._lately(this.touch) && this.deck.some((c) => c.inst === this.touch.inst)
    if (!onPage) return this._error(reqId, 'forbidden', NOTHING_TO_CHOOSE_FROM)
    if (this.files.open) return this._error(reqId, 'busy', 'the person is choosing files already')
    // What opens uses the touch up, whatever comes of it: only `busy` leaves it.
    this._forgetTouch()
    this._endHolds()
    this.files._pick(reqId, args)
  }

  _popTop(result) {
    this._forgetTouch()
    const card = this.deck.pop()
    this._otherPage()
    this._unmountCard(card.inst)
    if (card.reqId != null) this._respond(card.reqId, true, { result })
  }

  /** The card left the deck: the host forgets its root (the script destroys it) and sends `unmount`. */
  _unmountCard(inst) {
    if (this.touch?.inst === inst) this.touch = null
    if (this.widgetTouch?.inst === inst) this.widgetTouch = null
    const rootId = this.model.roots.get(inst)
    this.model.roots.delete(inst)
    // Checked once the script got the unmount: by then it must have destroyed the root.
    if (rootId !== undefined) this.unmountedRoots.push(rootId)
    this._enqueue([7, inst])
  }

  // ── Driving ───────────────────────────────────────────────────────────────

  /**
   * Runs turns until nothing is left to do now: queued entries, due timers,
   * microtasks and the answers of `calls` handlers that already settled.
   */
  async settle() {
    for (let guard = 0; guard < 10_000; guard++) {
      if (this.failed) break
      this.microphone.look()
      // Handlers that settle at once answer in the same delivery as the
      // synchronous answers (the app answers an `on` before the engine
      // answers a call, design §5.7).
      if (this.inflight.size) await new Promise((r) => setImmediate(r))
      this._endCountdowns()
      if (this.queue.length || this._timerDue() === true || this.rt.hasPendingJob()) {
        this._turn()
        continue
      }
      break
    }
    this._report()
    if (this.failed) throw new VmFailure(this.failed.kind, this.failed.message)
  }

  /** Mounts page `name` as a new card; resolves with its page instance id. */
  async mount(name = 'root', params = {}) {
    const inst = this.nextInst++
    this._forgetTouch()
    this.deck.push({ inst, name, params, reqId: null })
    this._otherPage()
    this._enqueue([6, inst, name, params])
    await this.settle()
    return inst
  }

  async unmount(inst) {
    const top = this.deck.at(-1)
    this.deck = this.deck.filter((c) => c.inst !== inst)
    if (top !== this.deck.at(-1)) this._otherPage()
    this._unmountCard(inst)
    await this.settle()
  }

  /**
   * Mounts widget `id` (a declared widget, widget.v1) in a cell, outside the
   * deck, as a Home grid does; resolves with its instance id. `surface` is
   * the cell: its size and the body's box in dp.
   */
  async mountWidget(id, params = {}, surface = { size: 'M', w: 358, h: 120 }) {
    const inst = this.nextInst++
    this.widgetMounts.set(inst, { id, params, surface: { ...surface } })
    this._enqueue([6, inst, id, params, { kind: 'widget', ...surface }])
    await this.settle()
    return inst
  }

  /** The cell of a mounted widget changed (edit mode, a rotation): `surface`, no remount. */
  async resizeWidget(inst, surface) {
    const w = this.widgetMounts.get(inst)
    if (!w) throw new Error(`resizeWidget: ${inst} is not a mounted widget`)
    w.surface = { ...surface }
    this._enqueue([10, inst, w.surface])
    await this.settle()
  }

  /** The form saved new parameters for a mounted widget: `params`, no remount. */
  async setWidgetParams(inst, params) {
    const w = this.widgetMounts.get(inst)
    if (!w) throw new Error(`setWidgetParams: ${inst} is not a mounted widget`)
    w.params = params
    this._enqueue([11, inst, params])
    await this.settle()
  }

  /**
   * The keys of the parameters the host's form shows for widget `id` (a
   * declared one) at `size`, one of its sizes, with these values (missing
   * keys at their defaults), in declaration order: a parameter shows while
   * its `sizes` include the size and its `when` holds, and a `when` naming
   * a hidden parameter does not. The form keeps a hidden one's value.
   */
  widgetForm(id, size, params = {}) {
    const decl = this.ready?.widgets?.find((w) => w.id === id)
    if (!decl) throw new Error(`widgetForm: the bundle declares no widget "${id}"`)
    if (!decl.sizes?.includes(size)) {
      throw new Error(`widgetForm: widget "${id}" has no size ${size} (its sizes: ${decl.sizes?.join(' ') ?? 'none'})`)
    }
    const values = {}
    for (const p of decl.params) values[p.key] = params[p.key] !== undefined ? params[p.key] : p.default
    return decl.params.filter((p) => paramShown(decl, p.key, size, values)).map((p) => p.key)
  }

  /** The widget's cell left the screen: `unmount`. */
  async unmountWidget(inst) {
    if (!this.widgetMounts.delete(inst)) throw new Error(`unmountWidget: ${inst} is not a mounted widget`)
    this._unmountCard(inst)
    await this.settle()
  }

  /**
   * Mounts message `id` (a declared one, catalogue 10) as the Chat does, for
   * `calls` of its functions: `{fn, input?, output?, state?}`, `done` when
   * nothing is said. As a host does, a string longer than
   * `limits.maxMessageValueChars` in one is cut, a call that isn't of the
   * message is refused, and a started one of a message that waits for the end
   * isn't given. Resolves with its instance id.
   */
  async mountMessage(id, calls, surface = {}) {
    const decl = this._messageOf(id)
    const inst = this.nextInst++
    const box = { w: 660, h: catalog.limits.maxMessageHeight, session: 's1', ...surface }
    this.widgetMounts.set(inst, { id, chat: 'message', params: { calls: this._callsOf(decl, calls) }, surface: box })
    this.rule.mount(inst, id)
    this._enqueue([6, inst, id, this.widgetMounts.get(inst).params, { kind: 'message', ...box }])
    await this.settle()
    return inst
  }

  /** The answer went on: the calls of a mounted message as they are now, no remount. */
  async setMessageCalls(inst, calls) {
    const m = this._mountedMessage(inst)
    m.params = { calls: this._callsOf(this._messageOf(m.id), calls) }
    this._enqueue([11, inst, m.params])
    await this.settle()
  }

  /** The conversation has another width: `surface`, no remount. */
  async resizeMessage(inst, w) {
    const m = this._mountedMessage(inst)
    m.surface = { ...m.surface, w }
    this._enqueue([10, inst, { w, h: m.surface.h }])
    await this.settle()
  }

  /** The message left the screen: `unmount`. */
  async unmountMessage(inst) {
    this._mountedMessage(inst)
    this.widgetMounts.delete(inst)
    this.rule.unmount(inst)
    this._unmountCard(inst)
    await this.settle()
  }

  /**
   * What the Chat shows for a mounted message: `view` when its body has
   * something, else `text`, else `rows` (the calls as they are without a
   * declaration), with the words in `text` (null: none) and in `left` the
   * calls that keep their rows beside it, by their index.
   */
  messageShows(inst) {
    this._mountedMessage(inst)
    const root = this.roots.get(inst) ? this.tree(inst) : null
    const text = root?.props?.text ?? null
    const drawn = (root?.slots?.body ?? []).length > 0
    return { shows: drawn ? 'view' : text ? 'text' : 'rows', text, left: root?.props?.left ?? [] }
  }

  _messageOf(id) {
    const decl = this.ready?.messages?.find((m) => m.id === id)
    if (!decl) throw new Error(`the bundle declares no message "${id}"`)
    return decl
  }

  _mountedMessage(inst) {
    const m = this.widgetMounts.get(inst)
    if (m?.chat !== 'message') throw new Error(`${inst} is not a mounted message`)
    return m
  }

  /**
   * Mounts widget `id` in the Context of a conversation (catalogue 10), with
   * `known`: the `params` its `context.of` would answer. Resolves with its
   * instance id.
   */
  async mountContext(id, known = {}, surface = {}) {
    const decl = this.ready?.widgets?.find((w) => w.id === id)
    if (!decl?.context) throw new Error(`the bundle declares no widget "${id}" of the Context`)
    const inst = this.nextInst++
    const box = { w: 360, h: catalog.limits.maxContextHeight, session: 's1', ...surface }
    this.widgetMounts.set(inst, { id, chat: 'context', params: { known }, surface: box })
    this.rule.mount(inst, id, 'context')
    this._enqueue([6, inst, id, { known }, { kind: 'context', ...box }])
    await this.settle()
    return inst
  }

  /** The worker answered another thing for the conversation: `params`, no remount. */
  async setKnown(inst, known) {
    this._mountedContext(inst).params = { known }
    this._enqueue([11, inst, { known }])
    await this.settle()
  }

  /** The pane has another width: `surface`, no remount. */
  async resizeContext(inst, w) {
    const m = this._mountedContext(inst)
    m.surface = { ...m.surface, w }
    this._enqueue([10, inst, { w, h: m.surface.h }])
    await this.settle()
  }

  /** The widget left the pane: `unmount`. */
  async unmountContext(inst) {
    this._mountedContext(inst)
    this.widgetMounts.delete(inst)
    this.rule.unmount(inst)
    this._unmountCard(inst)
    await this.settle()
  }

  /** What the pane shows for one: `view` when its body has something, else its `text` (null: its line stands for it). */
  contextShows(inst) {
    this._mountedContext(inst)
    const root = this.roots.get(inst) ? this.tree(inst) : null
    return { shows: (root?.slots?.body ?? []).length > 0 ? 'view' : 'text', text: root?.props?.text ?? null }
  }

  _mountedContext(inst) {
    const m = this.widgetMounts.get(inst)
    if (m?.chat !== 'context') throw new Error(`${inst} is not a mounted widget of the Context`)
    return m
  }

  _callsOf(decl, calls) {
    const max = catalog.limits.maxMessageValueChars
    const cut = (value) => {
      if (typeof value === 'string') return value.slice(0, max)
      if (Array.isArray(value)) return value.map(cut)
      if (value && typeof value === 'object') {
        return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, cut(v)]))
      }
      return value
    }
    return calls
      .map(({ fn, input = {}, output = null, state = 'done' }) => {
        if (!decl.of.includes(fn))
          throw new Error(`message "${decl.id}" is not of ${fn} (its of: ${decl.of.join(', ')})`)
        return { fn, input: cut(input), output: cut(output), state }
      })
      .filter((c) => c.state !== 'started' || decl.when === 'started')
      .slice(0, catalog.limits.maxMessageCalls)
  }

  /** Back on the top card: unmounts it and answers its navPush with `{result: null}`. */
  async back() {
    const top = this.deck.at(-1)
    if (!top || top.reqId == null) throw new Error('back: the top card was not pushed by the app')
    this._popTop(null)
    await this.settle()
  }

  /** Moves the fake clock `ms` forward, running each timer and ending each Countdown when it falls due. */
  async tick(ms = 0) {
    const target = this.clock + ms
    for (;;) {
      await this.settle()
      const due = this._timerDue()
      if (due === true) continue
      const next = Math.min(
        due < 0 ? Number.POSITIVE_INFINITY : due,
        ...this.callDeadlines.values(),
        this._nextCountdown(),
        this.microphone.next(),
        this.files._nextAlarm(),
      )
      if (next > target) break
      this.clock = Math.max(this.clock, next)
      this.microphone.hear()
      this.files._ring()
      this._expireCalls()
    }
    this.clock = target
    this.microphone.hear()
    this.files._ring()
    this._expireCalls()
    await this.settle()
  }

  /**
   * Fails every pending call whose deadline passed, with what the device
   * host sends (its withTimeout → `timeout`); a later answer is dropped.
   */
  _expireCalls() {
    for (const [reqId, due] of this.callDeadlines) {
      if (due <= this.clock) this._error(reqId, 'timeout', "The engine didn't answer in time")
    }
  }

  /** Sends host → VM entries as they are (the conformance flows). */
  async deliver(entries) {
    for (const e of entries) this._enqueue(e)
    await this.settle()
  }

  /** Answers a pending request by hand. */
  async respond(reqId, value) {
    this._respond(reqId, true, value)
    await this.settle()
  }

  async fail(reqId, code, message) {
    this._error(reqId, code, message)
    await this.settle()
  }

  async env(changes) {
    const diff = {}
    for (const [k, v] of Object.entries(changes)) {
      if (JSON.stringify(this.envState[k]) !== JSON.stringify(v)) diff[k] = v
    }
    Object.assign(this.envState, diff)
    // The app leaves the screen: the system takes the touch, and none before counts when it is back.
    if (diff.visible === false) {
      this._endHolds()
      this._forgetTouch()
    }
    if (Object.keys(diff).length) this._enqueue([5, diff])
    await this.settle()
  }

  /**
   * A call of `fn` whose output is `payload`: delivers it to every observer
   * of `fn` the app holds (their args and filters are recorded, not
   * evaluated); resolves with how many got it.
   */
  async emitObserved(fn, payload) {
    let n = 0
    for (const [sub, s] of this.subscriptions) {
      if (s.fn !== fn) continue
      this._enqueue([9, sub, payload ?? null])
      n++
    }
    await this.settle()
    return n
  }

  // ── Nodes ─────────────────────────────────────────────────────────────────

  /**
   * A node attached under a page root (List templates excluded): `target`
   * is a testTag, a node id, or `{ type, ...props }` (prop values in the
   * readable form of `tree()`).
   */
  find(target) {
    const all = this.findAll(target)
    if (!all.length) throw new Error(`no node matches ${JSON.stringify(target)}`)
    if (all.length > 1) throw new Error(`${all.length} nodes match ${JSON.stringify(target)}`)
    return all[0]
  }

  findAll(target, { templates = false, within } = {}) {
    const nodes = within ? [...this._subtree(within)] : [...this.model.walk({ templates })]
    return nodes.filter((n) => this._matches(n, target)).map((n) => this.model.view(n.id))
  }

  *_subtree(id) {
    const n = this.model.nodes.get(id)
    if (!n) return
    yield n
    for (const list of n.slots.values()) for (const c of list) yield* this._subtree(c)
  }

  _matches(n, target) {
    if (typeof target === 'number') return n.id === target
    if (typeof target === 'string') return n.props.get(3) === target
    const view = this.model.view(n.id)
    for (const [k, v] of Object.entries(target)) {
      if (k === 'type') {
        if (view.type !== v) return false
      } else if (JSON.stringify(view.props?.[k]) !== JSON.stringify(v)) return false
    }
    return true
  }

  /** The named tree of a page instance (default: the top card). */
  tree(page) {
    const inst = page ?? this.deck.at(-1)?.inst
    const id = this.model.roots.get(inst)
    return id === undefined ? null : this.model.view(id)
  }

  /** page instance → root node id. */
  get roots() {
    return this.model.roots
  }

  get droppedWrites() {
    return this.model.droppedWrites
  }

  _subscribed(id, event) {
    const n = this.model.nodes.get(id)
    const mask = n?.props.get(2) ?? 0
    const tag = eventsByName.get(event)?.tag
    if (tag === undefined) throw new Error(`unknown event ${event}`)
    if (!(mask & (1 << tag))) {
      throw new Error(`${typesByTag.get(n?.type)?.name ?? 'node'} ${id} is not subscribed to ${event}`)
    }
    return tag
  }

  /** The page or widget instance node `id` is drawn in (null: in none). */
  _instanceOf(id) {
    let n = this.model.nodes.get(id)
    while (n?.parent) n = this.model.nodes.get(n.parent.id)
    for (const [inst, root] of this.model.roots) if (root === n?.id) return inst
    return null
  }

  _inWidget(id) {
    return this.widgetMounts.has(this._instanceOf(id))
  }

  /**
   * Throws when the person could not do `what` to node `id`, for a host
   * sends nothing then: it isn't drawn (it, or what holds it, is hidden), it
   * is off or busy, it is held, or it is an Image without a picture. In a `row` the target is the node as that row draws
   * it (`_templateNode`). Only for an app of catalogue 6 on: the tests of an
   * older one keep what they had.
   */
  _touchable(what, target, row) {
    if (this.ready.catalog < 6) return
    const { id, type, props } = row ? target : this.find(target)
    if (!this._drawn(id, row)) throw new Error(`${what}: ${type} ${id} is hidden`)
    if (props?.enabled === false || props?.loading === true) throw new Error(`${what}: ${type} ${id} is not enabled`)
    if (this._holds().has(holdOf(id, row))) throw new Error(`${what}: ${type} ${id} is held`)
    if (type !== 'Image') return
    if (!DATA_PICTURE.test(props?.src) && !this._isFile(props?.file)) {
      throw new Error(`${what}: Image ${id} has no picture: a press there sends nothing`)
    }
  }

  /** Whether `file` is a HostFile the host would ask for. */
  _isFile(file) {
    return this._allowed(file?.fn)
  }

  /** Sends event `event` of the node `target` with `args`, as the host does for a subscribed event. */
  async emit(target, event, args = []) {
    const { id } = this.find(target)
    const tag = this._subscribed(id, event)
    this._enqueue([2, id, tag, args])
    await this.settle()
  }

  /**
   * A tap. On an Image (catalogue 6) also where, in fractions of the whole picture; not said: its middle. On a Canvas
   * (catalogue 7) a board and where on it, or null and a place in the world.
   */
  async press(target, ...where) {
    const node = this.find(target)
    const { id, type } = node
    if (type === 'Canvas') return this.emit(id, 'press', this._tapped('press', node, where))
    if (type !== 'Image' && where.some((v) => v !== undefined))
      throw new Error('press: only an Image or a Canvas is pressed at a place')
    this._touchable('press', id)
    return this.emit(id, 'press', type === 'Image' ? pictureTap(...where) : [])
  }

  /** A long press: on a RemoteScreen `[x, y]`, on a Canvas where, as `press`. */
  async longPress(target, ...where) {
    const args = Array.isArray(where[0]) ? where[0] : where
    const node = this.find(target)
    if (node.type === 'Canvas') return this.emit(node.id, 'longPress', this._tapped('longPress', node, args))
    this._touchable('longPress', node.id)
    return this.emit(node.id, 'longPress', args)
  }

  /** The person types: each string of `texts` is one edit; the edits of one turn coalesce into one `text` entry. */
  async type(target, texts) {
    const { id, type } = this.find(target)
    if (type !== 'TextField') throw new Error(`type: node ${id} is a ${type}`)
    this._touchable('type', id)
    this._subscribed(id, 'change')
    for (const text of Array.isArray(texts) ? texts : [texts]) {
      const count = this.model.edit(id, text)
      this._enqueue([4, id, count, text], `text:${id}`)
    }
    await this.settle()
  }

  /**
   * The person types `text` while the VM runs its next turn: the edit
   * reaches the host before the message of that turn (so a write in it
   * carries an old count and is dropped), and its `text` entry goes in the
   * turn after. Drive the turn with the next action (an observed call, a tick).
   */
  typeWhileBusy(target, text) {
    const { id, type } = this.find(target)
    if (type !== 'TextField') throw new Error(`typeWhileBusy: node ${id} is a ${type}`)
    this._subscribed(id, 'change')
    this.busyEdits.push({ id, text })
  }

  /** The IME action (or Enter) on a TextField: `submit` with the host's text. */
  async submit(target) {
    const node = this.find(target)
    this._touchable('submit', node.id)
    await this.emit(node.id, 'submit', [node.props?.value ?? ''])
  }

  /**
   * The person flips a Switch or a Checkbox: the host shows the new value at
   * once, then sends `change`. An indeterminate Checkbox turns checked.
   */
  async toggle(target) {
    const { id, type } = this.find(target)
    if (type !== 'Switch' && type !== 'Checkbox') throw new Error(`toggle: node ${id} is a ${type}`)
    this._touchable('toggle', id)
    const n = this.model.nodes.get(id)
    const indeterminate = type === 'Checkbox' && n.props.get(propByName(n.type, 'indeterminate').tag) === true
    const checked = indeterminate || !(n.props.get(16) ?? false)
    this._subscribed(id, 'change')
    n.props.set(16, checked)
    this._enqueue([2, id, eventsByName.get('change').tag, [checked]])
    await this.settle()
  }

  /**
   * The person picks option `index` of a Segmented, or settles on lane
   * `index` of a Lanes (one lane per page): shown at once, then `select`.
   * On a data type, what the event carries: a point's index, a HeatGrid's
   * row and column, a Timeline's track and mark (or, of a track with spans,
   * track, span and item), a Ring's arc or null… A Scroll with snap: the
   * child its content came to rest at (the last one where several rest at
   * the end of the content: this host has no sizes to tell).
   */
  async select(target, ...args) {
    const node = this.find(target)
    const { id, type } = node
    const n = this.model.nodes.get(id)
    const index = args[0]
    if (type === 'Canvas') {
      const { boards, labels } = this._surface('select', node)
      if (![...boards, ...labels].some((b) => b.id === index)) {
        throw new Error(`select: ${JSON.stringify(index)} is no board with a place nor label of Canvas ${id}`)
      }
      return this.emit(id, 'select', [index])
    }
    if (Object.hasOwn(DATA_SELECT, type)) {
      if (type === 'Timeline') {
        args[1] ??= null
        if (this._reader(n)('tracks')?.find((t) => t?.id === index)?.spans) args[2] ??= null
      }
      const why =
        type === 'Scroll' && this._plainScroll(n)
          ? 'is no place to stop: there is no snap in a widget nor inside another Scroll,'
          : DATA_SELECT[type](args, this._reader(n), n, this.clock, this.ready.catalog)
      if (why) throw new Error(`select: ${args.map((a) => JSON.stringify(a)).join(', ')} ${why} of ${type} ${id}`)
      this._subscribed(id, 'select')
      this._enqueue([2, id, eventsByName.get('select').tag, args])
      await this.settle()
      return
    }
    const selected = propByName(n.type, 'selected')
    if (type !== 'Segmented' && type !== 'Lanes') throw new Error(`select: node ${id} is a ${type}`)
    const count = (n.props.get(propByName(n.type, type === 'Lanes' ? 'titles' : 'options').tag) ?? []).length
    if (!(Number.isInteger(index) && index >= 0 && index < count)) {
      throw new Error(`select: ${index} is not one of the ${count} ${type === 'Lanes' ? 'lanes' : 'options'} of ${id}`)
    }
    this._subscribed(id, 'select')
    n.props.set(selected.tag, index)
    this._enqueue([2, id, eventsByName.get('select').tag, [index]])
    await this.settle()
  }

  /** The person taps the minus (`by` -1) or the plus (1) of the slot `slot` of a Sentence (catalogue 8): `change [slot, by]`. */
  async step(target, slot, by) {
    const node = this.find(target)
    const { id, type } = node
    if (type !== 'Sentence') throw new Error(`step: node ${id} is a ${type}`)
    this._touchable('step', id)
    const part = (node.props.parts ?? []).find((p) => typeof slot === 'string' && p?.id === slot)
    if (!part?.step) throw new Error(`step: ${JSON.stringify(slot)} is not a slot of Sentence ${id} that steps`)
    if (by !== -1 && by !== 1) throw new Error(`step: ${by} is neither -1 nor 1`)
    if (by < 0 ? part.min : part.max) throw new Error(`step: ${slot} goes no ${by < 0 ? 'lower' : 'higher'}`)
    await this.emit(id, 'change', [slot, by])
  }

  /** A Scroll whose `snap` the host ignores: in a widget, or inside another on the same axis. */
  _plainScroll(n) {
    if (this._inWidget(n.id)) return true
    const axis = this._reader(n)('axis')
    for (let p = n.parent; p; p = this.model.nodes.get(p.id).parent) {
      const around = this.model.nodes.get(p.id)
      if (around.type === n.type && this._reader(around)('axis') === axis) return true
    }
    return false
  }

  /** Reads the props of a host node by name (an enum as its name, null when not set). */
  _reader(n) {
    return (name) => {
      const spec = propByName(n.type, name)
      const value = n.props.get(spec.tag)
      if (spec.type !== 'enum') return value ?? null
      return catalog.enums[spec.enum][value ?? spec.default]
    }
  }

  /**
   * The person drags a Slider's thumb or a Dial's hand over `values` (one,
   * or each it passed) and lets go: `change` for each, then `commit` with
   * the last; whichever of the two the node subscribes to.
   */
  async slide(target, values) {
    const { id, type } = this.find(target)
    if (type !== 'Slider' && type !== 'Dial') throw new Error(`slide: node ${id} is a ${type}`)
    const n = this.model.nodes.get(id)
    const prop = this._reader(n)
    if (type === 'Slider' && prop('enabled') === false) {
      throw new Error(`slide: ${type} ${id} is not enabled`)
    }
    const all = Array.isArray(values) ? values : [values]
    for (const v of all) {
      const ok = type === 'Slider' ? onSlider(v, prop) : Number.isInteger(v) && v >= 0 && v < 1440 && v % 5 === 0
      if (!ok) throw new Error(`slide: ${type} ${id} can't stop at ${JSON.stringify(v)}`)
    }
    const listens = (event) => Boolean((n.props.get(2) ?? 0) & (1 << eventsByName.get(event).tag))
    if (!listens('change') && !listens('commit')) {
      throw new Error(`${type} ${id} is subscribed to neither change nor commit`)
    }
    for (const v of all) {
      n.props.set(16, v)
      if (!listens('change')) continue
      this._enqueue([2, id, eventsByName.get('change').tag, [v]])
      await this.settle()
    }
    // What the finger left is what the host shows, whatever the script set while it was down.
    n.props.set(16, all.at(-1))
    if (listens('commit')) this._enqueue([2, id, eventsByName.get('commit').tag, [all.at(-1)]])
    await this.settle()
  }

  /** The person settles a TimePicker on `value`, in its kind's form (`09:30`): shown at once, then `change`. */
  async pick(target, value) {
    const { id, type } = this.find(target)
    if (type !== 'TimePicker') throw new Error(`pick: node ${id} is a ${type}`)
    const n = this.model.nodes.get(id)
    const prop = this._reader(n)
    const kind = prop('kind')
    const form = TIME_FORM[kind]
    if (prop('enabled') === false) throw new Error(`pick: TimePicker ${id} is not enabled`)
    if (typeof value !== 'string' || !form.test(value))
      throw new Error(`pick: ${JSON.stringify(value)} is not a ${kind}`)
    const bound = (name) => (form.test(prop(name) ?? '') ? prop(name) : null)
    if ((bound('min') ?? value) > value || (bound('max') ?? value) < value) {
      throw new Error(`pick: ${value} is out of ${bound('min') ?? ''}..${bound('max') ?? ''}`)
    }
    const step = prop('step') ?? 1
    if (kind !== 'date' && 60 % step === 0 && Number(value.slice(-2)) % step) {
      throw new Error(`pick: ${value} is off the step of ${step} minutes`)
    }
    this._subscribed(id, 'change')
    n.props.set(16, value)
    this._enqueue([2, id, eventsByName.get('change').tag, [value]])
    await this.settle()
  }

  /**
   * The person gives the field at `path` of an editable ValueView the value
   * `value`, with the control it has: shown at once, then `edit [path,
   * value]`. It must be one the host could send: the field's JSON type, one
   * of a choice's options.
   */
  async edit(target, path, value) {
    const { id, type } = this.find(target)
    if (type !== 'ValueView') throw new Error(`edit: node ${id} is a ${type}`)
    const n = this.model.nodes.get(id)
    const prop = this._reader(n)
    const name = JSON.stringify(path)
    if (prop('editable') !== true || prop('dense') === true) throw new Error(`edit: ValueView ${id} is not editable`)
    if (path.length >= catalog.limits.maxValueDepth) throw new Error(`edit: ${name} is too deep to be edited`)
    const box = structuredClone(prop('value'))
    const now = box ? at(box[0], path) : undefined
    if (now === undefined) throw new Error(`edit: ValueView ${id} has nothing at ${name}`)
    if (now !== null && typeof now === 'object')
      throw new Error(`edit: ${name} is ${jsonType(now)}: only scalars are edited`)
    const hint = hintAt(prop('hints'), path)
    const options = hint.options?.map((o) => (o !== null && typeof o === 'object' ? o.value : o))
    if (options) {
      if (!options.includes(value)) throw new Error(`edit: ${JSON.stringify(value)} is not an option of ${name}`)
    } else if (now === null && !hint.kind) {
      throw new Error(`edit: ${name} is null and no hint gives its kind: the host has no control for it`)
    } else if (now !== null && jsonType(now) !== jsonType(value)) {
      throw new Error(`edit: ${name} is a ${jsonType(now)}, not ${JSON.stringify(value)}`)
    }
    this._subscribed(id, 'edit')
    if (path.length) at(box[0], path.slice(0, -1))[path.at(-1)] = value
    else box[0] = value
    n.props.set(16, box)
    this._enqueue([2, id, eventsByName.get('edit').tag, [path, value]])
    await this.settle()
  }

  /** The column of a DataGrid whose header the person can see: a compact window draws rows as cards, without one. */
  _gridColumn(target, column, what) {
    const { id, type } = this.find(target)
    if (type !== 'DataGrid') throw new Error(`${what}: node ${id} is a ${type}`)
    if (this.envState.windowClass !== 'wide') throw new Error(`${what}: a DataGrid has no header in a compact window`)
    const found = (this._reader(this.model.nodes.get(id))('columns') ?? []).find((c) => c?.id === column)
    if (!found) throw new Error(`${what}: DataGrid ${id} has no column ${JSON.stringify(column)}`)
    return { id, column: found }
  }

  /** The person taps the title of a DataGrid's column (wide window): `sort [column]`. */
  async sort(target, column) {
    const { id, column: c } = this._gridColumn(target, column, 'sort')
    if (c.sortable === false) throw new Error(`sort: the column ${JSON.stringify(column)} is not sortable`)
    await this.emit(id, 'sort', [column])
  }

  /** The person taps a part of a column's summary (wide window): `filter [column, value]`, value the part's `filter`, else its label. */
  async filter(target, column, value) {
    const { id, column: c } = this._gridColumn(target, column, 'filter')
    const values = (c.summary?.parts ?? []).map((p) => (p.filter === undefined ? p.label : p.filter))
    if (!values.some((v) => JSON.stringify(v) === JSON.stringify(value))) {
      throw new Error(`filter: no part of ${JSON.stringify(column)} stands for ${JSON.stringify(value)}`)
    }
    await this.emit(id, 'filter', [column, value])
  }

  /**
   * The person opens a tile of a Treemap (a tap on the selected one): `open
   * [id]`. A picture of a Markdown (catalogue 6), by its address in the
   * text: `open [address]`. A pin of a Canvas (catalogue 7): `open [id]`.
   */
  async open(target, tile) {
    const node = this.find(target)
    const { id, type, props } = node
    if (type === 'Canvas') return this.emit(id, 'open', [this._pinned(node, tile)])
    if (type === 'Markdown') {
      // Past the limit, or with a picture the host can't use, it is its alt text.
      const image = Object.entries(props?.images ?? {})
        .slice(0, catalog.limits.maxMarkdownImages)
        .find(([address]) => address === tile)?.[1]
      const given = image?.src !== undefined || image?.file !== undefined
      if (!image || (given && !DATA_PICTURE.test(image.src) && !this._isFile(image.file))) {
        throw new Error(`open: images of Markdown ${id} has no ${JSON.stringify(tile)}: the text shows its alt there`)
      }
      if (
        !String(props.text ?? '')
          .slice(0, catalog.limits.maxMarkdownChars)
          .includes(tile)
      ) {
        throw new Error(`open: the text of Markdown ${id} has no picture ${JSON.stringify(tile)}`)
      }
      return this.emit(id, 'open', [tile])
    }
    if (type !== 'Treemap') throw new Error(`open: node ${id} is a ${type}`)
    const n = this.model.nodes.get(id)
    if (DATA_SELECT.Treemap([tile], this._reader(n))) throw new Error(`open: ${JSON.stringify(tile)} is not a tile`)
    await this.emit(id, 'open', [tile])
  }

  /**
   * The person taps a link of a Markdown: `link [href]`. `href` must be in
   * its text, before `limits.maxMarkdownChars` (the host draws no further).
   * Of an HtmlView (catalogue 6): in its `html`, when it has one. Of the page that plays on a Canvas (catalogue 7).
   */
  async link(target, href) {
    const node = this.find(target)
    this._followable(node, href)
    await this.emit(node.id, 'link', [href])
  }

  /** Throws when `node` (of a `row`) has no link to `href`. */
  _followable(node, href, row) {
    if (node.type === 'HtmlView' || node.type === 'Canvas') return this._onPage(node, href, row)
    if (node.type !== 'Markdown') throw new Error(`link: node ${node.id} is a ${node.type}`)
    const text = typeof node.props?.text === 'string' ? node.props.text : ''
    const at = text.indexOf(href)
    if (at < 0) throw new Error(`link: the text of Markdown ${node.id} has no ${JSON.stringify(href)}`)
    if (at >= catalog.limits.maxMarkdownChars) {
      throw new Error(`link: ${JSON.stringify(href)} is past limits.maxMarkdownChars, which the host does not draw`)
    }
  }

  _onPage(node, href, row) {
    const { id, type, props } = node
    this._page('link', node, row)
    if (/^\s*(#|javascript:)/i.test(href)) {
      throw new Error(`link: ${JSON.stringify(href)} stays in the page of ${type} ${id}: nothing is sent`)
    }
    const { html } = props
    if (typeof html === 'string' && !html.includes(href) && !html.includes(href.replaceAll('&', '&amp;'))) {
      throw new Error(`link: the page of ${type} ${id} has no ${JSON.stringify(href)}`)
    }
  }

  /** Throws when `node` (of a `row`) shows no page for `what` to come from. */
  _page(what, node, row) {
    const { id, type, props } = node
    if (type === 'Canvas') {
      if (!this._surface(what, node, row).playing) throw new Error(`${what}: no page plays on Canvas ${id}`)
      return
    }
    if (type !== 'HtmlView') throw new Error(`${what}: node ${id} is a ${type}`)
    const { html, src } = props ?? {}
    const page = typeof html === 'string' ? html.length <= catalog.limits.maxHtmlChars : this._isFile(src)
    if (!page || row || this._inWidget(id)) throw new Error(`${what}: HtmlView ${id} shows no page`)
  }

  // ── Catalogue 6 ───────────────────────────────────────────────────────────

  /**
   * The person holds a Button or an IconButton: `phases`, one or several of
   * `start`, `out`, `back`, `release` and `cancel`, in an order a finger can
   * make (`start` first; let go after `out` is `cancel`). A hold goes on
   * between calls until `release` or `cancel`, or until the button goes,
   * hides or stops listening: the SDK says that `cancel` to the script by
   * itself.
   */
  async hold(target, phases) {
    const node = this.find(target)
    for (const phase of Array.isArray(phases) ? phases : [phases]) {
      this._holdable(node, phase)
      const tag = this._subscribed(node.id, 'hold')
      this._nowHeld(node.id, phase)
      this._enqueue([2, node.id, tag, [phase]])
      await this.settle()
    }
  }

  /** Throws when a finger could not make `phase` on `node` (of a `row`) now. */
  _holdable({ id, type, props }, phase, row) {
    if (type !== 'Button' && type !== 'IconButton') throw new Error(`hold: node ${id} is a ${type}`)
    const now = this._holds().get(holdOf(id, row))?.phase ?? 'none'
    if (!HOLD_NEXT[now].includes(phase)) {
      throw new Error(`hold: ${phase} can't come ${now === 'none' ? 'before start' : `after ${now}`} on ${type} ${id}`)
    }
    if (phase !== 'start') return
    if (!this._drawn(id, row)) throw new Error(`hold: ${type} ${id} is hidden`)
    if (props?.enabled === false || props?.loading === true) throw new Error(`hold: ${type} ${id} is not enabled`)
    if (this.held.size) throw new Error('hold: another button is held')
  }

  _nowHeld(id, phase, row) {
    if (phase === 'release' || phase === 'cancel') this.held.delete(holdOf(id, row))
    else this.held.set(holdOf(id, row), { id, phase, row })
  }

  /** The buttons held now, without those that went, hid or stopped listening: the SDK ends their hold (media.hold). */
  _holds() {
    const bit = 1 << eventsByName.get('hold').tag
    for (const [name, { id, row }] of this.held) {
      if ((this.model.nodes.get(id)?.props.get(2) ?? 0) & bit && this._drawn(id, row)) continue
      this.held.delete(name)
      this._forgetStart()
    }
    return this.held
  }

  /** Whether node `id` is drawn: neither it nor what holds it is hidden and, in a `row`, that is there and of its template. */
  _drawn(id, row) {
    const list = row && this.model.nodes.get(row.list)
    const item = list && this._itemOf(list, row.key)
    if (row && !item) return false
    for (let n = this.model.nodes.get(id); n; n = this.model.nodes.get(n.parent?.id)) {
      const visible = n.props.get(propByName(n.type, 'visible').tag)
      const path = visible?.[catalog.binding.key]
      if ((path ? at(item, path.split('.')) : visible) === false) return false
      if (!list || n.parent?.id !== list.id) continue
      if (typesByTag.get(list.type).name !== 'Mosaic') {
        if (n.parent.slot !== templateSlot(list, item)) return false
      } else if (n.parent.slot === slotOfActions && this._firstPiece(list) !== row.key) return false
    }
    return true
  }

  /** The key of the item in a Mosaic's first place, whose buttons are drawn. */
  _firstPiece(n) {
    const keys = n.items.map((it) => it[this.model.keyField(n)])
    return inOrder(keys, n.props.get(propByName(n.type, 'lead').tag) ?? null)[0]
  }

  /** The touch is taken away: the button held is canceled. */
  _endHolds() {
    const tag = eventsByName.get('hold').tag
    for (const { id, row } of this._holds().values()) {
      this._enqueue(row ? [3, row.list, row.key, id, tag, ['cancel']] : [2, id, tag, ['cancel']])
    }
    this.held.clear()
  }

  /**
   * The person presses `keys` (`j`, `mod+enter`): `shortcut [id]` on the
   * Page on screen that has them, a detail's before the one around it.
   * Throws when none has, as nothing would happen, or when a Sheet, a menu
   * or a dialog is over the page.
   */
  async shortcut(keys) {
    const wanted = readKeys(keys)
    if (!wanted) throw new Error(`shortcut: ${JSON.stringify(keys)} is not a key with its modifiers`)
    const { pages, bodies, sheet } = this._pagesOnTop()
    if (sheet) throw new Error('shortcut: a Sheet is over the page')
    if (this.askingForMic || [...this.pending.values()].some((r) => OVER_THE_PAGE.has(r.method))) {
      throw new Error('shortcut: a menu or a dialog is over the page')
    }
    const shortcutOf = (page) => {
      const all = this._reader(page)('shortcuts')
      return (Array.isArray(all) ? all : [])
        .slice(0, catalog.limits.maxPageShortcuts)
        .find((s) => typeof s?.id === 'string' && typeof s.label === 'string' && readKeys(s.keys) === wanted)
    }
    for (const page of pages) {
      const found = shortcutOf(page)
      if (!found) continue
      this._enqueue([2, page.id, this._subscribed(page.id, 'shortcut'), [found.id]])
      return this.settle()
    }
    const body = bodies.find(shortcutOf)
    if (body) {
      throw new Error(
        `shortcut: Page ${body.id} has ${JSON.stringify(keys)}, and only its body is drawn: a Page is a page as the root of one or as a ListDetail's detail`,
      )
    }
    throw new Error(`shortcut: no Page on screen has ${JSON.stringify(keys)}`)
  }

  /**
   * The top card: the Pages whose keys work now, a ListDetail's detail
   * before the one around it; the ones that are no page (a Page is one as
   * the card's root or as a ListDetail's detail); and whether a Sheet is
   * open over them.
   */
  _pagesOnTop() {
    let pages = []
    const bodies = []
    let sheet = false
    const wide = this.envState.windowClass === 'wide'
    const visit = (id, isPage) => {
      const n = this.model.nodes.get(id)
      const type = typesByTag.get(n?.type)?.name
      if (!type) return
      if (type === 'Page') (isPage ? pages : bodies).unshift(n)
      if (type === 'Sheet') {
        sheet ||= this._reader(n)('open') === true
        return
      }
      if (type === 'ListDetail') {
        const detail = this._reader(n)('showDetail') === true
        if (wide || !detail) for (const c of n.slots.get(1) ?? []) visit(c, false)
        // On a phone the detail is the top card.
        if (detail && !wide) pages = []
        if (detail || wide) for (const c of n.slots.get(detail ? 2 : 3) ?? []) visit(c, detail)
        return
      }
      for (const [slot, list] of [...n.slots].sort((a, b) => a[0] - b[0])) {
        if (!slotSpec(n.type, slot)?.template) for (const c of list) visit(c, false)
      }
    }
    visit(this.model.roots.get(this.deck.at(-1)?.inst), true)
    return { pages, bodies, sheet }
  }

  /**
   * The person moved or enlarged the picture of an Image or a RemoteScreen with `zoom`: `region`, what is in view now. A
   * Canvas (catalogue 7) came to rest: the part of the world in its free area, and the zoom.
   */
  async region(target, region) {
    const node = this.find(target)
    this._movable(node, region)
    await this.emit(node.id, 'region', region.slice())
  }

  /** One finger scrolls the page of a RemoteScreen (catalogue 9), `up` or `down`: once per gesture, and at each turn in it. */
  async drag(target, way) {
    const { id, type, props } = this.find(target)
    if (type !== 'RemoteScreen') throw new Error(`drag: node ${id} is a ${type}`)
    if (!catalog.enums.dragWay.includes(way)) throw new Error(`drag: ${JSON.stringify(way)} is not up or down`)
    if (props?.mode === 'view')
      throw new Error(`drag: RemoteScreen ${id} is only shown (mode view): no finger scrolls it`)
    this._touchable('drag', id)
    await this.emit(id, 'drag', [way])
  }

  /** Throws when the person could not bring `region` of the picture of `node` (of a `row`) in view. */
  _movable(node, region, row) {
    const { id, type, props } = node
    if (type === 'Canvas') {
      this._surface('region', node, row)
      const [, , w, h, zoom] = region
      const fits = region.length === 5 && region.every(Number.isFinite) && w > 0 && h > 0
      if (fits && zoom > 0 && zoom <= catalog.limits.maxCanvasZoom) return
      throw new Error(
        `region: ${JSON.stringify(region)} is not [x, y, w, h, zoom], a part of the world of Canvas ${id}`,
      )
    }
    if (type !== 'Image' && type !== 'RemoteScreen') throw new Error(`region: node ${id} is a ${type}`)
    if (props?.zoom !== true || (type === 'Image' && (row || this._inWidget(id)))) {
      throw new Error(`region: ${type} ${id} has no zoom: the person can't move its picture`)
    }
    if (type === 'Image') this._touchable('region', id)
    const [x, y, w, h] = region
    const near = 1e-6
    const least = 1 / catalog.limits.maxZoom - near
    const inside = isFraction(x) && isFraction(y) && x + w <= 1 + near && y + h <= 1 + near
    if (region.length !== 4 || !inside || !(w >= least && h >= least)) {
      throw new Error(`region: ${JSON.stringify(region)} is not a part of the picture that can be in view`)
    }
  }

  /**
   * The person taps the box of row `key` of a DataGrid with `checked`:
   * shown at once, then `check [keys]`. With `{shift: true}`, a shift click:
   * every row from the last one marked to this one is marked. An item of a
   * List with `checked` (catalogue 14): a click with Ctrl, or with Shift,
   * which leaves no other marked and may begin where a press was.
   */
  async check(target, key, { shift = false } = {}) {
    const { n, marked } = this._boxes(target, 'check')
    const rows = this._shownKeys(n)
    const at = rows.indexOf(key)
    const list = n.type === typesByName.get('List').tag
    if (at < 0) {
      throw new Error(
        `check: ${JSON.stringify(key)} is not the key of ${list ? 'an item of List' : 'a row of DataGrid'} ${n.id}`,
      )
    }
    const from = shift ? rows.indexOf(this.lastChecked.get(n.id)) : -1
    if (from >= 0) {
      if (list) marked.clear()
      for (const k of rows.slice(Math.min(from, at), Math.max(from, at) + 1)) marked.add(k)
      // Shift goes on from where it began.
      if (list) return this._mark(n, marked)
    } else if (marked.has(key)) marked.delete(key)
    else marked.add(key)
    this.lastChecked.set(n.id, key)
    await this._mark(n, marked)
  }

  /**
   * The person taps the box in a DataGrid's header (wide window): marks every row, or none when all of them are. In a
   * List (catalogue 14), Ctrl or Cmd with A: every item.
   */
  async checkAll(target) {
    const { n, marked } = this._boxes(target, 'checkAll')
    const list = n.type === typesByName.get('List').tag
    if (!list && this.envState.windowClass !== 'wide') {
      throw new Error('checkAll: a DataGrid has no header in a compact window')
    }
    const rows = this._shownKeys(n)
    const all = !list && rows.every((k) => marked.has(k))
    for (const k of rows) {
      if (all) marked.delete(k)
      else marked.add(k)
    }
    await this._mark(n, marked)
  }

  /** Escape on a List with something marked (catalogue 14): `check [[]]`. */
  async checkNone(target) {
    const { n, marked } = this._boxes(target, 'checkNone')
    if (n.type !== typesByName.get('List').tag) throw new Error(`checkNone: node ${n.id} is not a List`)
    if (!marked.size) throw new Error(`checkNone: nothing is marked in List ${n.id}, and Escape goes on`)
    await this._mark(n, new Set())
  }

  _boxes(target, what) {
    const { id, type } = this.find(target)
    if (type !== 'DataGrid' && type !== 'List') throw new Error(`${what}: node ${id} is a ${type}`)
    const n = this.model.nodes.get(id)
    const checked = this._reader(n)('checked')
    if (!Array.isArray(checked)) throw new Error(`${what}: ${type} ${id} has no boxes: checked is not an array`)
    this._subscribed(id, 'check')
    return { n, marked: new Set(checked) }
  }

  /** The keys marked, in the order of the rows, then those of rows a filter hides, in the order they had. */
  async _mark(n, marked) {
    const rows = this._shownKeys(n)
    const keys = [...rows.filter((k) => marked.has(k)), ...[...marked].filter((k) => !rows.includes(k))]
    n.props.set(propByName(n.type, 'checked').tag, keys)
    this._enqueue([2, n.id, eventsByName.get('check').tag, [keys]])
    await this.settle()
  }

  /** A Video got to `seconds`, playing or not: `time`. */
  async time(target, seconds, playing = true) {
    const node = this.find(target)
    this._playable(node, seconds)
    await this.emit(node.id, 'time', [seconds, playing])
  }

  /** Throws when the video of `node` (of a `row`) can't be at `seconds`. */
  _playable({ id, type, props }, seconds, row) {
    if (type !== 'Video') throw new Error(`time: node ${id} is a ${type}`)
    const still = this._inWidget(id) && this.widgetMounts.get(this._instanceOf(id)).chat !== 'message'
    if (row || !this._isFile(props?.src) || still) throw new Error(`time: Video ${id} plays nothing`)
    if (!(typeof seconds === 'number' && seconds >= 0)) throw new Error(`time: ${seconds} is not a moment of a video`)
  }

  /** The recordings the app made (`iii.mic`), the last one maybe still running (`ended` null). */
  get recordings() {
    return this.microphone.recordings
  }

  /**
   * The person speaks while a recording runs: `sound` is for how many ms (a
   * steady tone) or 16-bit samples at 16,000 a second. It takes as long as
   * it lasts on the fake clock; while `tick` moves it, silence is recorded.
   */
  async speak(sound) {
    if (!this.microphone.running) throw new Error('speak: no recording runs')
    const samples = typeof sound === 'number' ? tone(sound) : sound
    this.microphone.voice.push(samples)
    await this.tick((samples.length * 1000) / RATE)
  }

  /** A recording ends from outside the script: `stopped` by the app's own Stop, `interrupted` by a call, or another micEnd. */
  async endRecording(reason = 'stopped', message) {
    if (!catalog.enums.micEnd.includes(reason)) throw new Error(`endRecording: ${reason} is not a micEnd`)
    if (!this.microphone.running) throw new Error('endRecording: no recording runs')
    if (reason === 'stopped') this._forgetTouch()
    this.microphone.end(reason, message)
    await this.settle()
  }

  /**
   * Reads a file as the app does, in parts through `calls`, and checks every
   * answer: `file` is a HostFile, or the Image, Video or HtmlView that has
   * one. `as` says what takes a HostFile: a `picture` (of a board, a
   * Compare, the clipboard) or a `page`. Resolves with `{bytes, size, mime,
   * calls}`; throws at an answer the app could not use.
   */
  async readFile(file, { as, ...options } = {}) {
    const given = file !== null && typeof file === 'object' && typeof file.fn === 'string'
    const node = given ? null : this.find(file)
    const read = given ? file : (node.props?.file ?? node.props?.src)
    if (typeof read?.fn !== 'string') throw new Error(`readFile: ${node?.type} ${node?.id} has no file`)
    const type = as === 'page' ? 'HtmlView' : (as ?? node?.type)
    const inst = node && this._instanceOf(node.id)
    if (node && this._inChat(inst) && !this.rule.mayRead(inst, read.fn, this.clock)) {
      throw new HostError('forbidden', `readFile: ${read.fn}: ${BY_ITSELF}`)
    }
    return readWholeFile(read, async (payload) => this._invoke(read.fn, payload), { type, ...options })
  }

  // ── Catalogue 7 ───────────────────────────────────────────────────────────

  /**
   * A Canvas as the person finds it: its boards and labels that have a place, its pins, and the board on which a page
   * plays. Throws where a host sends nothing for `what`: in a widget and in a `row` it is its label, and it may be hidden.
   */
  _surface(what, { id, props }, row) {
    if (row || this._inWidget(id)) {
      throw new Error(`${what}: Canvas ${id} is only its label in a ${row ? 'List row' : 'widget'}`)
    }
    this._touchable(what, id)
    const { maxCanvasBoards, maxCanvasLabels, maxCanvasPins } = catalog.limits
    const boards = placed((props?.boards ?? []).slice(0, maxCanvasBoards))
    const { board, src } = props?.playing ?? {}
    return {
      boards,
      labels: placedLabels((props?.labels ?? []).slice(0, maxCanvasLabels)),
      pins: (props?.pins ?? []).slice(0, maxCanvasPins),
      playing: this._isFile(src) ? (boards.find((b) => b.id === board && b.state !== 'planned') ?? null) : null,
    }
  }

  /** The args of a tap on a Canvas (surface.press): `[board, x, y]`, its middle when not said, or `[null, x, y]` in the world. */
  _tapped(what, node, [id = null, x, y]) {
    const { boards, playing } = this._surface(what, node)
    const on = `Canvas ${node.id}`
    const board = boards.find((b) => b.id === id)
    if (id !== null && !board) throw new Error(`${what}: ${JSON.stringify(id)} is no board with a place on ${on}`)
    if (board) {
      x ??= 0.5
      y ??= 0.5
      if (!isFraction(x) || !isFraction(y)) throw new Error(`${what}: ${x}, ${y} is not on ${id} (fractions 0..1)`)
    } else if (!Number.isFinite(x) || !Number.isFinite(y)) {
      throw new Error(`${what}: beside the boards of ${on} it needs a place in the world, not ${x}, ${y}`)
    }
    const at = board ? [board.x + x * board.w, board.y + y * board.h] : [x, y]
    const hit = (list) => pressAt({ x: 0, y: 0, zoom: 1 }, list, at)[0]
    if (playing && hit([playing]) !== null) {
      throw new Error(`${what}: a page plays on ${playing.id} of ${on}: what is done there is the page's`)
    }
    const over = hit(boards)
    if (over !== id) throw new Error(`${what}: ${over} is what ${on} draws there, not ${id ?? 'nothing'}`)
    return [id, x, y]
  }

  /** The arrow in the title of a playable board of a Canvas tapped (catalogue 7): `play [board]`. */
  async play(target, board) {
    const node = this.find(target)
    if (node.type !== 'Canvas') throw new Error(`play: node ${node.id} is a ${node.type}`)
    const there = this._surface('play', node).boards.find((b) => b.id === board)
    if (!there?.playable) {
      throw new Error(`play: ${JSON.stringify(board)} is no playable board with a place of Canvas ${node.id}`)
    }
    await this.emit(node.id, 'play', [board])
  }

  /** `pin`, when the person can tap it: it is there, on a board that is, with no page over it. */
  _pinned(node, pin) {
    const { boards, pins, playing } = this._surface('open', node)
    const board = pins.find((p) => p?.id === pin)?.board
    if (!boards.some((b) => b.id === board)) {
      throw new Error(`open: ${JSON.stringify(pin)} is no pin on a board of Canvas ${node.id}`)
    }
    if (playing?.id === board) throw new Error(`open: a page plays on ${board}: no pin is drawn there`)
    return pin
  }

  /**
   * An arrow key (`left`, `right`, `up`, `down`) on a Canvas with the focus: `select` with the board nearest that way
   * from the selected one (surface.nearest). Resolves with its id, or null: with none that way nothing is sent.
   */
  async arrow(target, way) {
    const node = this.find(target)
    if (node.type !== 'Canvas') throw new Error(`arrow: node ${node.id} is a ${node.type}`)
    if (!ARROWS.includes(way)) throw new Error(`arrow: ${JSON.stringify(way)} is not one of ${ARROWS.join(', ')}`)
    const { boards } = this._surface('arrow', node)
    const selected = [node.props.selected ?? []].flat().filter((id) => boards.some((b) => b.id === id))
    if (!selected.length) {
      throw new Error(`arrow: nothing is selected on Canvas ${node.id}: which one is first hangs on what is in view`)
    }
    this._subscribed(node.id, 'select')
    const id = nearest(boards, selected, way)
    if (id !== null) await this.emit(node.id, 'select', [id])
    return id
  }

  /** Escape on a Canvas while a page plays: `dismiss`. The script stops the page. */
  async escape(target) {
    const node = this.find(target)
    if (node.type !== 'Canvas') throw new Error(`escape: node ${node.id} is a ${node.type}`)
    // In mode point the person stops pointing; else it is the page's that plays.
    if (node.props?.mode === 'point') this._surface('escape', node)
    else this._page('escape', node)
    await this.emit(node.id, 'dismiss')
  }

  /**
   * What the page of an HtmlView, or the one that plays on a Canvas, comes to: `ready`, `error` with its words
   * (`not_found: …`), and of an HtmlView with `page` the size it is laid out at, `frame` with w, h and scale.
   */
  async pageSays(target, event, ...args) {
    const node = this.find(target)
    this._said(event, node, args)
    await this.emit(node.id, event, args)
  }

  /** Throws when the page of `node` (of a `row`) could not say `event`. */
  _said(event, node, args, row) {
    const { id, type, props } = node
    this._page(event, node, row)
    if (event === 'ready' && !args.length) return
    if (event === 'error' && args.length === 1 && typeof args[0] === 'string') return
    if (event !== 'frame') throw new Error(`pageSays: a page says ready, error with its words, or frame, not ${event}`)
    if (type !== 'HtmlView' || !(props.page?.w > 0)) throw new Error(`frame: ${type} ${id} has no page of its own size`)
    const { minPageWidth, maxPageWidth, minPageHeight, maxPageHeight } = catalog.limits
    const [w, h, scale] = args
    const size = isWhole(w, minPageWidth, maxPageWidth) && isWhole(h, minPageHeight, maxPageHeight)
    if (!size || !(scale > 0 && scale <= 1) || args.length !== 3) {
      throw new Error(`frame: ${args.join(', ')} is not a page's w and h in whole dp and its scale, over 0 and up to 1`)
    }
  }

  /**
   * The person drags a handle of an HtmlView with `page` and `resize` until its page is `w` wide, and lets go: held
   * within `min` and `max`, caught by a stop close to it (surface.resize). The last `frame` of the drag, then `end`. `h`
   * for a page with no height, which only the box gives; `scale` how large it is drawn (1). Resolves with the size, `[w, h]`.
   */
  async resize(target, w, { h, scale = 1 } = {}) {
    const node = this.find(target)
    const { id, props } = node
    this._page('resize', node)
    if (node.type !== 'HtmlView' || !(props.page?.w > 0) || !props.resize) {
      throw new Error(`resize: ${node.type} ${id} has no handles: they come with page and resize`)
    }
    this._touchable('resize', id)
    if (!(scale > 0 && scale <= 1)) throw new Error(`resize: ${scale} is no scale of a page: over 0 and up to 1`)
    // The handle goes half of what the page grows, as large as it is drawn.
    const to = resizeTo(props.page, scale, ((w - props.page.w) * scale) / 2, props.resize)
    const size = [to.w, to.h ?? h]
    if (size[1] === undefined) throw new Error(`resize: HtmlView ${id} has a page with no height: say h`)
    const listens = (event) => (this.model.nodes.get(id).props.get(2) ?? 0) & (1 << eventsByName.get(event).tag)
    if (listens('frame')) await this.pageSays(id, 'frame', ...size, scale)
    if (listens('end') || !listens('frame')) await this.emit(id, 'end', size)
    return size
  }

  /**
   * The person drags item `key` out of the List `source` (default: the
   * target, a reorder) and drops it on the List `target` at `index`, its
   * position among the target's items once it is out of its old place:
   * `drop [key, index, source id]` on the target. Both Lists need the same
   * `dragGroup`. Like the device host, the lists show what the script
   * leaves: a script that does not splice them puts the item back.
   */
  async drop(target, key, index, source = target) {
    const { to, from } = this._dragged(target, key, source)
    if (this._reader(to)('dropField') != null) {
      throw new Error(`drop: List ${to.id} has a dropField, so nothing goes between two items: dropOnto`)
    }
    const max = to.items.length - (to === from ? 1 : 0)
    if (!(Number.isInteger(index) && index >= 0 && index <= max)) {
      throw new Error(`drop: index ${index} is out of 0..${max} in List ${to.id}`)
    }
    const tag = this._subscribed(to.id, 'drop')
    this._enqueue([2, to.id, tag, [key, index, from.id]])
    await this.settle()
  }

  /**
   * The person drags item `key` of the List `source` (default: the target) onto the item `onto` of the List `target`,
   * which has a `dropField`, or with null onto the List itself: `drop [key, -1, source id, {keys, key, copy}]`. All
   * that is marked in the source goes when `key` is; `copy`: Alt is held.
   */
  async dropOnto(target, onto, key, { copy = false, source = target } = {}) {
    const { to, from } = this._dragged(target, key, source)
    const field = this._reader(to)('dropField')
    if (field == null) throw new Error(`dropOnto: List ${to.id} has no dropField`)
    const checked = this._reader(from)('checked')
    const keys = checked?.includes(key) ? this._shownKeys(from).filter((k) => checked.includes(k)) : [key]
    if (onto === null && to === from) throw new Error(`dropOnto: what is dragged is in List ${to.id} already`)
    if (onto !== null) {
      const item = to.items.find((it) => it[this.model.keyField(to)] === onto)
      if (item?.[field] !== true)
        throw new Error(`dropOnto: nothing goes onto ${JSON.stringify(onto)} of List ${to.id}`)
      if (to === from && keys.includes(onto)) throw new Error(`dropOnto: ${JSON.stringify(onto)} is what is dragged`)
    }
    const tag = this._subscribed(to.id, 'drop')
    this._enqueue([2, to.id, tag, [key, -1, from.id, { keys, key: onto, copy }]])
    await this.settle()
  }

  /** The Lists of a drag of item `key`: both in one drag group, and the item there. */
  _dragged(target, key, source) {
    const to = this._list(target, 'drop')
    const from = this._list(source, 'drop')
    const group = to.props.get(propByName(to.type, 'dragGroup').tag)
    if (group == null) throw new Error(`drop: List ${to.id} has no dragGroup`)
    if (from.props.get(propByName(from.type, 'dragGroup').tag) !== group) {
      throw new Error(`drop: List ${from.id} is not in the drag group ${JSON.stringify(group)}`)
    }
    const keyField = this.model.keyField(from)
    if (!from.items.some((it) => it[keyField] === key)) {
      throw new Error(`drop: List ${from.id} has no item ${JSON.stringify(key)}`)
    }
    return { to, from }
  }

  _list(target, what) {
    const { id, type } = this.find(target)
    if (type !== 'List') throw new Error(`${what}: node ${id} is a ${type}, not a List`)
    return this.model.nodes.get(id)
  }

  /** A List's items, or a DataGrid's rows (`{key, cells}`), as the host holds them. */
  items(target) {
    return this._rows(target, 'items').items
  }

  /** The keys as they are drawn: of a List with `order` (catalogue 14), in that order. */
  drawn(target) {
    return this._shownKeys(this._rows(target, 'drawn'))
  }

  _shownKeys(n) {
    const keyField = this.model.keyField(n)
    const order = n.type === typesByName.get('List').tag ? this._reader(n)('order') : null
    return drawnIn(n.items, order).map((it) => it[keyField])
  }

  /** The keys of a List's items, or of a DataGrid's rows, in order. */
  keys(target) {
    const n = this._rows(target, 'keys')
    const keyField = this.model.keyField(n)
    return n.items.map((it) => it[keyField])
  }

  _rows(target, what) {
    const { id, type } = this.find(target)
    const n = this.model.nodes.get(id)
    if (!n.items) throw new Error(`${what}: node ${id} is a ${type}, not a List, a Mosaic or a DataGrid`)
    return n
  }

  /** A Lanes as the host draws it: `titles`, `counts` (null entries for none), `selected`, `folded` and its lanes' nodes. */
  lanes(target) {
    const node = this.find(target)
    if (node.type !== 'Lanes') throw new Error(`lanes: node ${node.id} is a ${node.type}`)
    const titles = node.props?.titles ?? []
    const counts = node.props?.counts ?? []
    return {
      titles,
      counts: titles.map((_, i) => counts[i] ?? null),
      selected: node.props?.selected ?? 0,
      folded: titles.map((_, i) => node.props?.folded?.[i] === true),
      lanes: node.slots?.lanes ?? [],
    }
  }

  /**
   * The tiles of a Tiles in a box `width` dp wide (catalogue 8), by the rules of `parts.tiles` and `parts.heights`: the
   * ones its layout there draws, in its order, with their place and their node. This host has no sizes of its own:
   * `heights` says how tall each is by itself (0), `height` the node's own.
   */
  tiles(target, width, { heights = {}, height = null } = {}) {
    const node = this.find(target)
    if (node.type !== 'Tiles') throw new Error(`tiles: node ${node.id} is a ${node.type}`)
    if (!(width > 0)) throw new Error(`tiles: ${width} is no width`)
    const { ids: names = [], layouts, gap } = node.props ?? {}
    const children = new Map()
    ;(node.slots?.tiles ?? []).forEach((child, i) => {
      if (typeof names[i] === 'string' && !children.has(names[i])) children.set(names[i], child)
    })
    const there = (id) => children.get(id).props?.visible !== false
    const placed = placeTiles(
      width,
      { ids: [...children.keys()], layouts, gap, height, there },
      (id) => heights[id] ?? 0,
    )
    return placed.tiles.map((t) => ({ ...t, node: children.get(t.id) }))
  }

  /**
   * An event of a List row: `node` is a testTag (or a matcher) inside the
   * item's template; without it, the template's root. For an app of
   * catalogue 6 on it throws where the page's own `press`, `hold`, `link`,
   * `region` and `time` do: a hold is one phase a call.
   */
  async itemEmit(listTarget, key, node, event, args = []) {
    const { list, drawn } = this._templateNode(listTarget, key, node)
    const row = { list: list.id, key }
    if (this.ready.catalog >= 6) this._possible(event, drawn, args, row)
    const tag = this._subscribed(drawn.id, event)
    if (event === 'hold') this._nowHeld(drawn.id, args[0], row)
    this._enqueue([3, list.id, key, drawn.id, tag, args])
    await this.settle()
  }

  _possible(event, node, args, row) {
    if (node.type === 'Canvas') this._surface(event, node, row)
    else if (event === 'press' || event === 'longPress') this._touchable(event, node, row)
    else if (event === 'hold') this._holdable(node, args[0], row)
    else if (event === 'link') this._followable(node, args[0], row)
    else if (event === 'region') this._movable(node, args, row)
    else if (event === 'time') this._playable(node, args[0], row)
    else if (node.type === 'HtmlView') this._page(event, node, row)
  }

  _itemOf(list, key) {
    return list.items.find((it) => it[this.model.keyField(list)] === key)
  }

  /** The List, and the node of the template of its item `key`, as that row draws it. */
  _templateNode(listTarget, key, node) {
    const list = this.model.nodes.get(this.find(listTarget).id)
    const { name } = typesByTag.get(list.type)
    if (name !== 'List' && name !== 'Mosaic') throw new Error('itemEmit: not a List nor a Mosaic')
    const item = this._itemOf(list, key)
    if (!item) throw new Error(`itemEmit: no item with key ${JSON.stringify(key)}`)
    // A piece of a Mosaic has three templates: a node is looked for in all of them.
    const slots = name === 'Mosaic' ? (node === undefined ? [1] : [1, 2, 3]) : [templateSlot(list, item)]
    const templates = slots.flatMap((slot) => list.slots.get(slot)?.slice(0, 1) ?? [])
    if (!templates.length) throw new Error(`itemEmit: the ${name} has no template ${slots[0] - 1}`)
    const { id, type, props } = this.model.view(node === undefined ? templates[0] : this._findIn(templates, node))
    const read = ([name, value]) => {
      const path = value?.[catalog.binding.key]
      return [name, path ? at(item, path.split('.')) : value]
    }
    return { list, drawn: { id, type, props: Object.fromEntries(Object.entries(props ?? {}).map(read)) } }
  }

  _findIn(roots, target) {
    const all = roots.flatMap((root) => [...this._subtree(root)]).filter((n) => this._matches(n, target))
    if (all.length !== 1) throw new Error(`${all.length} template nodes match ${JSON.stringify(target)}`)
    return all[0].id
  }

  async itemPress(listTarget, key, node) {
    const { type } = this._templateNode(listTarget, key, node).drawn
    // Shift marks from here on.
    if (node === undefined) this.lastChecked.set(this.find(listTarget).id, key)
    return this.itemEmit(listTarget, key, node, 'press', type === 'Image' ? pictureTap() : [])
  }

  itemLongPress(listTarget, key, node) {
    return this.itemEmit(listTarget, key, node, 'longPress')
  }

  /** What a prop of a node holds now, readable (`find(t).props[name]`). */
  prop(target, name) {
    const node = this.find(target)
    const spec = propByName(typesByName.get(node.type)?.tag, name)
    if (!spec) throw new Error(`${node.type} has no prop ${name}`)
    return node.props?.[name]
  }

  /** The engine's heap use (`JSMemoryUsage` subset). */
  memory() {
    const handle = this.rt.computeMemoryUsage()
    const usage = this.ctx.dump(handle)
    handle.dispose()
    return usage
  }

  dispose() {
    this.files._end()
    try {
      this.runTimersFn?.dispose()
      this.nextTimerFn?.dispose()
      this.ctx.dispose()
      this.rt.dispose()
    } catch {
      // A failed VM may hold handles the runtime frees with it.
    }
  }
}
