/**
 * The browser host of a native-ui bundle: the host side of the protocol
 * (design §5) over a {@link VmTransport}. It sends `init` and mounts the
 * root page, keeps the tree ({@link HostTree}) and the deck of page cards,
 * sends the person's events (only the subscribed ones), the TextField text
 * handshake and `env` changes, and answers the bundle's requests: calls and
 * observers through caller-provided fakes, toasts (with an action), action
 * menus, confirm and prompt dialogs, the clipboard, openUrl after the
 * person's click, storage in memory, navigation, focus and reportError.
 *
 * With `widget`, it mounts one of the app's widgets in a cell instead of the
 * root page (mount with a surface, widget.v1): `resizeWidget` and
 * `setWidgetParams` change it in place, and a tap on it pushes the page it
 * opens, whose Back comes back to the widget.
 *
 * The renderer reads it through `subscribe`/`getState` (the deck, the
 * overlays, the status) and `subscribeNode`/`node` (one node and its version).
 */

import type { Field, TextSaid } from '@iii-dev/native-ui/field'
import { type Asked, badAccept } from '@iii-dev/native-ui/files'
import { catalog, eventsByName, type Json, type JsonObject, propByName, requestsByMethod, typesByTag } from './catalog'
import { asPng, FileError, type FileUse, fileId, type HostFile, isFile, type ReadFile, readFile, textOf } from './files'
import { openDialog as openFileDialog, PersonFiles } from './person-files'
import { HostTree } from './tree'
import { createWorkerVm, type VmFactory, type VmMessage, type VmTransport } from './vm'

export interface Env {
  windowClass: 'compact' | 'wide'
  posture: 'flat' | 'tabletop' | 'book'
  platform: 'android' | 'ios' | 'ipados' | 'macos' | 'web'
  visible: boolean
  theme: 'dark' | 'light'
  locale: string
  online: boolean
  timeZone?: string
  /** The box the pages are drawn in, in px. NativeUiPreview measures its own; 0 for a host that says none. */
  width?: number
  height?: number
  /** Where the screen bends, for a preview of a foldable (with `posture: 'book'`). */
  hinge?: { at: number; size: number } | null
}

export type WidgetSize = 'S' | 'M' | 'L' | 'XL'

/**
 * A cell of each size in px, as the iii app's Home lays them out on a phone: 170 px columns and rows, 12 px
 * apart (XL takes four columns).
 */
export const WIDGET_BOX: Record<WidgetSize, { w: number; h: number }> = {
  S: { w: 170, h: 170 },
  M: { w: 352, h: 170 },
  L: { w: 352, h: 352 },
  XL: { w: 716, h: 352 },
}

/**
 * What `mount` and `surface` say of a cell of `w` × `h`: the body under the header (catalog.json › mount). The frame is
 * the iii app's: 16 at each side, 14 above and below, a header of 20 and 10 under it (base.css › .nui-widget).
 */
const bodyBox = (w: number, h: number): { w: number; h: number } => ({
  w: Math.max(0, Math.round(w - 32)),
  h: Math.max(0, Math.round(h - 58)),
})

/** The widget a host mounts instead of the root page: its id, its parameters, and the cell. */
export interface WidgetMount {
  id: string
  params?: JsonObject
  /** Default: the declaration's `size`. */
  size?: WidgetSize
  /** The cell in px (default {@link WIDGET_BOX} of the size). */
  w?: number
  h?: number
}

/** A widget's declaration, as `ready.widgets` and the descriptor carry it (catalog.json › widget.declaration). */
export interface WidgetDeclaration {
  id: string
  title: string
  icon: string
  blurb?: string
  sizes: WidgetSize[]
  size: WidgetSize
  catalog: number
  params: (JsonObject & { key: string; kind: string; label: string })[]
}

/** The mounted widget: its page instance, the declaration, the cell and the parameters it got. */
export interface MountedWidget {
  inst: number
  declaration: WidgetDeclaration
  size: WidgetSize
  w: number
  h: number
  params: JsonObject
}

/** A fake engine function: the call's payload in, its result out (or a promise of it). Throw a {@link HostError} to fail. */
export type CallHandler = (payload: Json, context: { host: WebHost; ns: string }) => unknown

/**
 * A fake observed function: called when the bundle observes it (`iii.on`); `emit` delivers one event (the
 * function's output). Return a cleanup for `off`.
 */
export type ObserverHandler = (
  emit: (payload: Json) => void,
  source: { args: JsonObject; filters: JsonObject },
) => (() => void) | undefined

export interface WebHostOptions {
  /** The bundle: the exact output of `buildNativeUi`. */
  bundle: string
  /** The app's namespace (what the bundle was built with): calls and observers must be `<ns>::…`. */
  ns: string
  /** The page the first card mounts (default `root`) and its params. */
  page?: string
  params?: JsonObject
  /** Mount this widget in a cell instead of the page (the bundle must declare it). */
  widget?: WidgetMount
  /** Env values over the defaults (`platform: 'web'`, the browser's locale, compact, dark). */
  env?: Partial<Env>
  /** Fake engine functions by id (`docs::weather`). A call to another fails with `function_not_found`. */
  calls?: Record<string, CallHandler>
  /** Fake observed functions by id. */
  observers?: Record<string, ObserverHandler>
  /** The storage's initial content (kept in memory). */
  storage?: Record<string, Json>
  /**
   * The moment the app lives in as it starts, epoch ms (default: the real one): its `Date` and the times the
   * host draws go on from there. For an app over data of a fixed day.
   */
  now?: number
  /**
   * Whoever runs this host wrote the HTML the app shows (an HtmlView's page, a Canvas's `playing`). Without it an
   * HtmlView is its label, and a Canvas keeps the board's picture.
   */
  ownPages?: boolean
  /** Where the bundle runs (default: a Web Worker). */
  vm?: VmFactory
  /** `init.host` (default `web <version>`). */
  host?: string
  /** A VM that does not answer a liveness ping within this many ms is stopped (default 4000; 0 turns it off). */
  watchdogMs?: number
  /** Overrides the dialog `openUrl` shows (resolve true when the address was opened). */
  openUrl?: (url: string) => boolean | Promise<boolean>
  /** Every console line of the VM and every host note. */
  onLog?: (entry: LogEntry) => void
}

export interface LogEntry {
  level: 'debug' | 'info' | 'warn' | 'error'
  text: string
  /** `vm`: the bundle's console; `host`: this host (a refused request, a protocol problem). */
  source: 'vm' | 'host'
}

export interface WireEntry {
  dir: 'toVm' | 'fromVm'
  text: string
  seq: number
}

export interface Card {
  inst: number
  name: string
  params: JsonObject
  /** Pushed by the app (has a Back); the first card is not. */
  pushed: boolean
  modal: boolean
  fullScreen: boolean
}

export interface Toast {
  id: number
  text: string
  kind: 'info' | 'success' | 'error'
  action?: string
}

export interface MenuAction {
  label: string
  icon?: string
  destructive?: boolean
  hint?: string
  checked?: boolean
  divider?: boolean
}

export type Dialog =
  | { id: number; kind: 'menu'; anchor: number | null; title?: string; subtitle?: string; actions: MenuAction[] }
  | { id: number; kind: 'confirm'; title: string; message?: string; confirm: string; destructive?: boolean }
  | {
      id: number
      kind: 'prompt'
      title: string
      message?: string
      initial?: string
      placeholder?: string
      confirm: string
      keyboard?: string
      mono?: boolean
    }
  | { id: number; kind: 'openUrl'; url: string }

export interface ReadyInfo {
  sdk: string
  catalog: number
  features: string[]
  pages: { name: string; modal: boolean; fullScreen: boolean }[]
  /** The app's widgets (absent when it declares none). */
  widgets?: WidgetDeclaration[]
}

export interface HostState {
  status: 'loading' | 'running' | 'failed'
  failure: { kind: string; message: string } | null
  ready: ReadyInfo | null
  deck: readonly Card[]
  /** Page instance → root node id (a new object whenever a root changes). */
  roots: ReadonlyMap<number, number>
  /** With `options.widget`: the widget in its cell (shown while the deck is empty). */
  widget: MountedWidget | null
  toast: Toast | null
  dialog: Dialog | null
  env: Env
  /** Bumped by `restart`: the renderer remounts everything. */
  generation: number
}

/** A failure a fake call handler throws: answered as `{code, message}`. */
export class HostError extends Error {
  readonly code: string
  constructor(code: string, message: string) {
    super(message)
    this.name = 'HostError'
    this.code = code
  }
}

export const HOST_VERSION = '0.1.0'
/**
 * The catalogue this host runs, which `init` says: catalog.json may be newer. A bundle that needs more
 * fails to load as on an older iii app ("Needs a newer iii app"). A preview doesn't draw all of it, and says so once
 * for each thing (node.tsx).
 */
export const HOST_CATALOG = 13
const LEVELS = ['debug', 'info', 'warn', 'error'] as const
const URL_SCHEMES = /^(https?|mailto):/i
/** The requests that ask the person something: Home draws none, so no widget may (catalog.json › confirm). */
const QUESTIONS = new Set(['actionMenu', 'confirm', 'prompt', 'openUrl', 'share', 'saveFile', 'filesPick'])
const TOAST_MS = 4000
const TOAST_ACTION_MS = 6000

/**
 * What the person presses or chooses, among the events: what lets a file go out within {@link FILE_MS} (clipboardWrite,
 * surface.touch). Not on these types: typing, a drag that goes on, a scroll, a count that ends.
 */
const TOUCHES = new Set([
  ...['press', 'longPress', 'shortcut', 'select', 'change', 'commit', 'drop'],
  ...['link', 'open', 'play', 'sort', 'filter', 'check', 'end'],
])
const NO_TOUCH: Record<string, string[]> = {
  // Nothing a MessageField says is a touch: files come into it by a paste too, and its keys are typed.
  change: ['TextField', 'Slider', 'Dial'],
  drop: ['MessageField'],
  shortcut: ['MessageField'],
  select: ['Scroll', 'Lanes'],
  end: ['Countdown'],
}
/** The answers that are one too: a yes, an item of a menu, a toast's button. */
const PRESSED: Record<string, (answer: JsonObject | null) => boolean> = {
  confirm: (answer) => answer?.ok === true,
  actionMenu: (answer) => Number(answer?.index ?? -1) >= 0,
  // A toast with no button is answered with null, at once.
  toast: (answer) => answer?.action === true,
}
const FILE_MS = 60_000
const TOUCH_MS = 5_000

const messageOf = (err: unknown): string => (err instanceof Error ? err.message : String(err))

/** On the clipboard, or fails: a script that says "Copied" says it when it is there. */
async function toClipboard(what: string | Blob): Promise<null> {
  const clip = typeof navigator === 'undefined' ? undefined : navigator.clipboard
  // A page that isn't https has none.
  if (!clip || (typeof what !== 'string' && typeof ClipboardItem === 'undefined')) {
    throw new FileError('unsupported', 'this browser has no clipboard for this page')
  }
  try {
    if (typeof what === 'string') await clip.writeText(what)
    else await clip.write([new ClipboardItem({ [what.type]: what })])
  } catch (err) {
    throw new FileError('denied', `the browser refused the clipboard: ${messageOf(err)}`)
  }
  return null
}

/** Through the browser's share sheet, or fails: one that the person closed is cancelled. */
async function toShareSheet(what: ShareData): Promise<null> {
  const nav = typeof navigator === 'undefined' ? undefined : navigator
  if (!nav?.share || (what.files && !nav.canShare?.(what))) {
    throw new FileError('unsupported', `this browser can't share ${what.files ? 'this file' : 'text'}`)
  }
  try {
    await nav.share(what)
  } catch (err) {
    const name = (err as { name?: unknown } | null)?.name
    if (name === 'AbortError') throw new FileError('cancelled', 'the share sheet was closed')
    throw new FileError(name === 'NotAllowedError' ? 'denied' : 'unsupported', messageOf(err))
  }
  return null
}

/** The bytes a script gave as base64. */
function given(args: JsonObject): File {
  const type = typeof args.mime === 'string' ? args.mime : 'application/octet-stream'
  try {
    const bytes = Uint8Array.from(atob(String(args.data)), (c) => c.charCodeAt(0))
    return new File([bytes], String(args.filename ?? 'file'), { type })
  } catch {
    throw new FileError('invalid', 'data is not base64')
  }
}

export function defaultEnv(overrides?: Partial<Env>): Env {
  const nav = typeof navigator === 'undefined' ? null : navigator
  return {
    windowClass: 'compact',
    posture: 'flat',
    platform: 'web',
    visible: true,
    theme: 'dark',
    locale: nav?.language || 'en-US',
    online: nav ? nav.onLine !== false : true,
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    ...overrides,
  }
}

interface Pending {
  method: string
  args: JsonObject
}

export class WebHost {
  readonly ns: string
  readonly options: WebHostOptions
  tree: HostTree
  /** The last 400 messages both ways (json-v0), for a wire view. */
  readonly wire: WireEntry[] = []
  readonly logs: LogEntry[] = []

  private state: HostState
  private vm: VmTransport | null = null
  /** From the real clock to the app's, ms. */
  private readonly shift: number
  private queue: { text: string; key?: string }[] = []
  private flushScheduled = false
  private pending = new Map<number, Pending>()
  private callTimers = new Map<number, ReturnType<typeof setTimeout>>()
  private observers = new Map<number, { fn: string; cleanup?: () => void }>()
  private storage: Map<string, Json>
  private nextInst = 1
  /** reqId of the navPush that made each pushed card. */
  private cardReq = new Map<number, number>()
  private dialogs: Dialog[] = []
  private dialogReq = new Map<number, number>()
  private toastTimer: ReturnType<typeof setTimeout> | null = null
  private toastReq = new Map<number, number>()
  private nextUiId = 1
  private listeners = new Set<() => void>()
  private nodeListeners = new Map<number, Set<() => void>>()
  private wireListeners = new Set<() => void>()
  private wireSeq = 0
  private pingTimer: ReturnType<typeof setInterval> | null = null
  private pingSeq = 0
  private awaiting: { seq: number; at: number } | null = null
  private loggedOnce = new Set<string>()
  /** TextFields asked to take (true) or drop (false) the focus by `ui.focus`. */
  readonly focusRequests = new Map<number, boolean>()
  private disposed = false

  constructor(options: WebHostOptions) {
    this.options = options
    this.ns = options.ns
    this.shift = options.now === undefined ? 0 : options.now - Date.now()
    this.storage = new Map(Object.entries(options.storage ?? {}))
    this.tree = new HostTree((p) => this.log('warn', `protocol: ${p}`))
    this.state = {
      status: 'loading',
      failure: null,
      ready: null,
      deck: [],
      roots: new Map(),
      widget: null,
      toast: null,
      dialog: null,
      env: defaultEnv(options.env),
      generation: 0,
    }
  }

  // ── State for the renderer ───────────────────────────────────────────────

  getState = (): HostState => this.state

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  subscribeNode(id: number, listener: () => void): () => void {
    let set = this.nodeListeners.get(id)
    if (!set) {
      set = new Set()
      this.nodeListeners.set(id, set)
    }
    set.add(listener)
    return () => {
      set.delete(listener)
      if (!set.size) this.nodeListeners.delete(id)
    }
  }

  subscribeWire(listener: () => void): () => void {
    this.wireListeners.add(listener)
    return () => this.wireListeners.delete(listener)
  }

  private setState(patch: Partial<HostState>): void {
    this.state = { ...this.state, ...patch }
    for (const l of [...this.listeners]) l()
  }

  private notifyNodes(ids: Iterable<number>): void {
    for (const id of ids) {
      const set = this.nodeListeners.get(id)
      if (set) for (const l of [...set]) l()
    }
  }

  /** What time it is for the app (WebHostOptions.now). */
  clock(): number {
    return Date.now() + this.shift
  }

  // ── Lifecycle ────────────────────────────────────────────────────────────

  /** Starts the VM, loads the bundle, and (after its `ready`) sends `init` and mounts the first page. */
  start(): void {
    if (this.vm || this.disposed) return
    const factory = this.options.vm ?? createWorkerVm
    try {
      this.vm = factory(this.options.bundle, (m) => this.onVm(m), {
        maxMessageBytes: catalog.limits.maxMessageBytes,
        clockShift: this.shift,
      })
    } catch (err) {
      this.fail('load', err instanceof Error ? err.message : String(err))
      return
    }
    const watchdog = this.options.watchdogMs ?? 4000
    if (watchdog > 0 && typeof setInterval === 'function') {
      this.pingTimer = setInterval(() => this.checkAlive(watchdog), Math.max(500, watchdog / 3))
    }
  }

  /** Stops the VM and starts the app again from scratch (the failure screen's Restart). */
  restart(): void {
    this.stopVm()
    this.tree = new HostTree((p) => this.log('warn', `protocol: ${p}`))
    this.queue = []
    this.pending.clear()
    this.observers.clear()
    this.cardReq.clear()
    this.dialogs = []
    this.dialogReq.clear()
    this.toastReq.clear()
    this.focusRequests.clear()
    this.files.clear()
    this.person.clear()
    this.nextInst = 1
    this.setState({
      status: 'loading',
      failure: null,
      ready: null,
      deck: [],
      roots: new Map(),
      widget: null,
      toast: null,
      dialog: null,
      generation: this.state.generation + 1,
    })
    this.start()
  }

  dispose(): void {
    this.disposed = true
    this.stopVm()
    this.listeners.clear()
    this.nodeListeners.clear()
    this.wireListeners.clear()
  }

  private stopVm(): void {
    if (this.pingTimer) clearInterval(this.pingTimer)
    this.pingTimer = null
    this.awaiting = null
    if (this.toastTimer) clearTimeout(this.toastTimer)
    this.toastTimer = null
    for (const t of this.callTimers.values()) clearTimeout(t)
    this.callTimers.clear()
    for (const o of this.observers.values()) o.cleanup?.()
    this.vm?.terminate()
    this.vm = null
  }

  private checkAlive(limit: number): void {
    if (this.state.status === 'failed' || !this.vm) return
    if (typeof document !== 'undefined' && document.hidden) {
      this.awaiting = null
      return
    }
    const now = Date.now()
    if (this.awaiting) {
      if (now - this.awaiting.at > limit) this.fail('watchdog', `The app stopped responding (no answer in ${limit} ms)`)
      return
    }
    this.awaiting = { seq: ++this.pingSeq, at: now }
    this.vm.ping(this.pingSeq)
  }

  private fail(kind: string, message: string): void {
    if (this.state.status === 'failed') return
    this.log('error', `${kind}: ${message}`)
    this.stopVm()
    this.setState({ status: 'failed', failure: { kind, message } })
  }

  // ── VM → host ────────────────────────────────────────────────────────────

  private onVm(m: VmMessage): void {
    if (this.disposed || !this.vm) return
    switch (m.t) {
      case 'send':
        this.receive(m.text)
        return
      case 'log':
        this.log(LEVELS[m.level] ?? 'info', m.text, 'vm')
        return
      case 'exception':
        this.log('error', `uncaught in ${m.where}: ${m.message}`, 'vm')
        return
      case 'pong':
        if (this.awaiting?.seq === m.seq) this.awaiting = null
        return
      case 'fail':
        this.fail(m.kind, m.message)
        return
      case 'loaded': {
        const ready = this.state.ready
        if (!ready) {
          this.fail('load', "This bundle didn't call defineApp (no ready during the load)")
          return
        }
        if (ready.catalog > HOST_CATALOG) {
          this.fail('catalog', `Needs a newer iii app: the bundle needs catalogue ${ready.catalog}`)
          return
        }
        this.enqueue([1, this.initInfo()])
        if (this.options.widget) {
          this.mountWidget(ready, this.options.widget)
          return
        }
        const inst = this.nextInst++
        const name = this.options.page ?? catalog.protocol.rootPage
        const page = ready.pages.find((p) => p.name === name)
        this.setState({
          status: 'running',
          deck: [
            {
              inst,
              name,
              params: this.options.params ?? {},
              pushed: false,
              modal: page?.modal ?? false,
              fullScreen: page?.fullScreen ?? false,
            },
          ],
        })
        this.enqueue([6, inst, name, this.options.params ?? {}])
        return
      }
    }
  }

  /** The `init` info this host sends (design §5.6). */
  initInfo(): JsonObject {
    return {
      catalog: HOST_CATALOG,
      features: [...catalog.features],
      host: this.options.host ?? `web ${HOST_VERSION}`,
      engine: 'browser-worker',
      app: { key: `worker:${this.ns}`, ns: this.ns },
      env: { ...this.state.env },
    }
  }

  private receive(text: string): void {
    this.record('fromVm', text)
    let entries: unknown
    try {
      entries = JSON.parse(text)
    } catch {
      this.log('warn', `protocol: a message is not JSON: ${text.slice(0, 80)}`)
      return
    }
    if (!Array.isArray(entries) || entries.length === 0) {
      this.log('warn', 'protocol: a message must be a non-empty array')
      return
    }
    const requests: [number, number, JsonObject][] = []
    for (const e of entries as Json[][]) {
      if (!Array.isArray(e)) continue
      if (e[0] === 20) requests.push([e[1] as number, e[2] as number, (e[3] ?? {}) as JsonObject])
      else if (e[0] === 23) this.setState({ ready: e[1] as unknown as ReadyInfo })
      else this.tree.apply(e)
    }
    this.tree.endOfMessage()
    const changed = this.tree.takeChanged()
    if (changed.roots) this.setState({ roots: new Map(this.tree.roots) })
    this.notifyNodes(changed.nodes)
    // The overlays open after the batch's ops (design §6.6).
    for (const [reqId, method, args] of requests) this.request(reqId, method, args)
  }

  // ── Host → VM ────────────────────────────────────────────────────────────

  private enqueue(entry: Json[], key?: string): void {
    const text = JSON.stringify(entry)
    if (key) {
      const i = this.queue.findIndex((q) => q.key === key)
      if (i >= 0) {
        this.queue[i] = { text, key }
        this.scheduleFlush()
        return
      }
    }
    this.queue.push({ text, key })
    this.scheduleFlush()
  }

  private scheduleFlush(): void {
    if (this.flushScheduled) return
    this.flushScheduled = true
    queueMicrotask(() => {
      this.flushScheduled = false
      this.flush()
    })
  }

  private flush(): void {
    if (!this.queue.length || !this.vm || this.state.status === 'failed') return
    const message = `[${this.queue.map((q) => q.text).join(',')}]`
    this.queue = []
    this.record('toVm', message)
    this.vm.deliver(message)
  }

  private record(dir: WireEntry['dir'], text: string): void {
    this.wire.push({ dir, text, seq: ++this.wireSeq })
    if (this.wire.length > 400) this.wire.splice(0, this.wire.length - 400)
    for (const l of [...this.wireListeners]) l()
  }

  private log(level: LogEntry['level'], text: string, source: LogEntry['source'] = 'host'): void {
    const entry = { level, text, source }
    this.logs.push(entry)
    if (this.logs.length > 400) this.logs.splice(0, this.logs.length - 400)
    this.options.onLog?.(entry)
  }

  /** Logs `text` once per `key` (an unknown icon, a placeholder in a template). */
  logOnce(key: string, text: string): void {
    if (this.loggedOnce.has(key)) return
    this.loggedOnce.add(key)
    this.log('warn', text)
  }

  // ── Events from the renderer ─────────────────────────────────────────────

  /** Whether the node subscribed `event` (its `events` mask). */
  subscribed(id: number, event: string): boolean {
    const n = this.tree.nodes.get(id)
    const tag = eventsByName.get(event)?.tag
    if (!n || tag === undefined) return false
    const mask = n.props.get(2)
    return typeof mask === 'number' && (mask & (1 << tag)) !== 0
  }

  /** A subscribed event of a node: `[2, node, event, args]`. */
  emit(id: number, event: string, args: Json[] = []): void {
    if (!this.subscribed(id, event)) return
    this.acted(id, event, args)
    this.enqueue([2, id, eventsByName.get(event)!.tag, args])
  }

  /** An event of a template node, for the item with `key`: `[3, list, key, node, event, args]`. */
  emitItem(listId: number, key: Json, id: number, event: string, args: Json[] = []): void {
    if (!this.subscribed(id, event)) return
    this.acted(id, event, args)
    this.enqueue([3, listId, key, id, eventsByName.get(event)!.tag, args])
  }

  /** When the person last touched a page of the app, by {@link TOUCHES} and {@link PRESSED}. */
  private pageTouch = Number.NEGATIVE_INFINITY

  /** That of the hold that goes on, and its button: its end takes it away (micStart, clipboardWrite). */
  private heldTouch = { at: Number.NEGATIVE_INFINITY, node: -1 }

  private acted(id: number, event: string, args: Json[]): void {
    const node = this.tree.nodes.get(id)
    if (node?.field) {
      this.inField(id, (field) => field.composed())
      // What was typed is told before what is done with it: no later text takes the place of that one.
      for (const q of this.queue) if (q.key === `text:${id}`) q.key = undefined
    } else if (TOUCHES.has(event) || event === 'hold') {
      // A press on something else ends what is being composed, and keeps it.
      for (const n of this.tree.nodes.values()) if (n.field?.composing) this.inField(n.id, (field) => field.composed())
    }
    const type = this.typeName(node?.type ?? -1)
    // With no page open it is a widget's.
    if (!this.state.deck.length) return
    if (event === 'hold' && args[0] === 'start') {
      this.pageTouch = Date.now()
      this.heldTouch = { at: this.pageTouch, node: id }
    } else if (event === 'hold' && (args[0] === 'release' || args[0] === 'cancel')) this.letGo()
    else if (TOUCHES.has(event) && !NO_TOUCH[event]?.includes(type)) this.pageTouch = Date.now()
  }

  private letGo(): void {
    if (this.pageTouch === this.heldTouch.at) this.pageTouch = Number.NEGATIVE_INFINITY
  }

  /** Refuses a file for clipboardWrite, share and saveFile when nobody touched a page of late. */
  private untouched(reqId: number): boolean {
    // A button destroyed while it is held has no end to send.
    if (!this.tree.nodes.has(this.heldTouch.node)) this.letGo()
    if (Date.now() - this.pageTouch <= FILE_MS) return false
    this.error(reqId, 'forbidden', "no touch of the person on this worker's pages in the last minute")
    return true
  }

  /** The person edited a TextField: its count goes up, and (if it subscribed `change`) a `text` entry goes out. */
  textEdited(id: number, text: string): void {
    const count = this.tree.edit(id, text)
    this.notifyNodes(this.tree.takeChanged().nodes)
    if (this.subscribed(id, 'change')) this.enqueue([4, id, count, text], `text:${id}`)
  }

  /** Something the person did in a MessageField, by its rules: the text entry they ask for goes out. */
  inField(id: number, act: (field: Field) => TextSaid | null): void {
    const field = this.tree.nodes.get(id)?.field
    if (!field) return
    const said = act(field)
    this.tree.touch(id)
    this.notifyNodes(this.tree.takeChanged().nodes)
    if (said && this.subscribed(id, 'change')) {
      this.enqueue([4, id, said.count, said.text, said.caret], `text:${id}`)
    }
  }

  /** Files that were pasted into a MessageField or dropped on it: the script is told of them once they were looked at. */
  async filesInto(id: number, asked: Asked & { preview?: boolean }, files: readonly File[]): Promise<void> {
    const { files: taken, refused } = await this.person.come(asked, files)
    this.emit(id, 'drop', [taken as unknown as Json, refused])
  }

  /** IME composition: the script's writes into this field are dropped meanwhile. */
  setComposing(id: number, composing: boolean): void {
    const n = this.tree.nodes.get(id)
    if (n) n.composing = composing
  }

  /** Shows a change at once (a Switch, a Checkbox, a Segmented, a Lanes' page) before the script confirms it. */
  setLocal(id: number, propName: string, value: Json): void {
    const n = this.tree.nodes.get(id)
    if (!n) return
    const prop = propByName(n.type, propName)
    if (!prop) return
    this.tree.setLocal(id, prop.tag, value)
    this.notifyNodes(this.tree.takeChanged().nodes)
  }

  /** Env changes (only what differs goes out). */
  setEnv(changes: Partial<Env>): void {
    const diff: Partial<Env> = {}
    const env = this.state.env as unknown as Record<string, unknown>
    for (const [k, v] of Object.entries(changes))
      if (v !== undefined && env[k] !== v) (diff as Record<string, unknown>)[k] = v
    if (!Object.keys(diff).length) return
    this.setState({ env: { ...this.state.env, ...diff } })
    if (this.state.ready) this.enqueue([5, diff as JsonObject])
  }

  // ── Widgets (widget.v1) ──────────────────────────────────────────────────

  private mountWidget(ready: ReadyInfo, mount: WidgetMount): void {
    const declaration = ready.widgets?.find((w) => w.id === mount.id)
    if (!declaration) {
      this.fail('load', `This bundle declares no widget "${mount.id}"`)
      return
    }
    const size = mount.size ?? declaration.size
    const box = WIDGET_BOX[size] ?? WIDGET_BOX.M
    const widget: MountedWidget = {
      inst: this.nextInst++,
      declaration,
      size,
      w: mount.w ?? box.w,
      h: mount.h ?? box.h,
      params: mount.params ?? {},
    }
    this.setState({ status: 'running', widget })
    this.enqueue([
      6,
      widget.inst,
      declaration.id,
      widget.params,
      { kind: 'widget', size, ...bodyBox(widget.w, widget.h) },
    ])
  }

  /** The widget's cell changed (another size, or the same size in another box): `surface`, no remount. */
  resizeWidget(size: WidgetSize, w?: number, h?: number): void {
    const widget = this.state.widget
    if (!widget) return
    const box = WIDGET_BOX[size] ?? WIDGET_BOX.M
    const next = { ...widget, size, w: w ?? box.w, h: h ?? box.h }
    this.setState({ widget: next })
    this.enqueue([10, widget.inst, { size, ...bodyBox(next.w, next.h) }], `surface:${widget.inst}`)
  }

  /** The person saved the widget's form: `params`, no remount. */
  setWidgetParams(params: JsonObject): void {
    const widget = this.state.widget
    if (!widget) return
    this.setState({ widget: { ...widget, params } })
    this.enqueue([11, widget.inst, params], `params:${widget.inst}`)
  }

  /**
   * A tap on the widget: its `open` page goes on the deck (with a Back to the widget), as the app opens the
   * worker's page from Home.
   */
  openFromWidget(page: string, params: JsonObject): void {
    const ready = this.state.ready
    if (!this.state.widget || !ready || this.state.deck.length) return
    const spec = ready.pages.find((p) => p.name === page)
    if (!spec) {
      this.log('warn', `the widget opens page "${page}", which defineApp did not declare`)
      return
    }
    const inst = this.nextInst++
    this.setState({
      deck: [{ inst, name: page, params, pushed: true, modal: spec.modal, fullScreen: spec.fullScreen }],
    })
    this.enqueue([6, inst, page, params])
  }

  /** Back on the top card: it leaves and its navPush answers `{result: null}`. */
  back(): void {
    const top = this.state.deck.at(-1)
    if (!top?.pushed) return
    this.popTop(null)
  }

  // ── Requests ─────────────────────────────────────────────────────────────

  private allowed(fn: unknown): boolean {
    return typeof fn === 'string' && fn.startsWith(`${this.ns}::`) && !/^(iii|engine)::/.test(fn)
  }

  private respond(reqId: number, ok: boolean, value: Json | undefined): void {
    const timer = this.callTimers.get(reqId)
    if (timer) clearTimeout(timer)
    this.callTimers.delete(reqId)
    const asked = this.pending.get(reqId)
    if (!this.pending.delete(reqId)) return
    if (ok && asked && PRESSED[asked.method]?.(value as JsonObject | null) && this.state.deck.length)
      this.pageTouch = Date.now()
    this.enqueue([8, reqId, ok ? 1 : 0, value === undefined ? null : value])
  }

  private error(reqId: number, code: string, message: string): void {
    this.respond(reqId, false, { code, message })
  }

  /** Answers with `value`, or later when it is a promise (or a function returning one). */
  private answer(reqId: number, value: unknown, map: (v: unknown) => Json = (v) => v as Json): void {
    const settle = (v: unknown) => this.respond(reqId, true, map(v))
    const failed = (e: unknown) => {
      const err = e as { code?: unknown; message?: unknown }
      this.error(
        reqId,
        typeof err?.code === 'string' ? err.code : 'invocation_failed',
        typeof err?.message === 'string' ? err.message : String(e),
      )
    }
    if (typeof value === 'function' || (value && typeof (value as Promise<unknown>).then === 'function')) {
      Promise.resolve()
        .then(() => (typeof value === 'function' ? value() : value))
        .then(settle, failed)
      return
    }
    settle(value)
  }

  private request(reqId: number, method: number, args: JsonObject): void {
    const name = requestsByMethod.get(method)?.name
    this.pending.set(reqId, { method: name ?? String(method), args })
    const ns = this.ns
    if (name && QUESTIONS.has(name) && !this.state.deck.length) {
      this.error(reqId, 'forbidden', "a widget can't ask: open a page, or ask on the button itself")
      return
    }
    switch (name) {
      case 'call': {
        if (!this.allowed(args.fn)) {
          this.log('warn', `refused a call of ${String(args.fn)}: outside ${ns}::`)
          this.error(reqId, 'forbidden', `${ns} may only call ${ns}::… functions`)
          return
        }
        const limits = catalog.limits
        const asked = Number.isInteger(args.timeoutMs) ? (args.timeoutMs as number) : limits.callTimeoutMsDefault
        const ms = Math.min(Math.max(asked, 1), limits.callTimeoutMsMax)
        this.callTimers.set(
          reqId,
          setTimeout(() => this.error(reqId, 'timeout', "The engine didn't answer in time"), ms),
        )
        this.answer(reqId, () => this.invoke(args.fn as string, (args.payload ?? null) as Json))
        return
      }
      case 'on': {
        if (!this.allowed(args.fn)) {
          this.error(reqId, 'forbidden', `${ns} may only observe ${ns}::… functions`)
          return
        }
        const sub = args.sub as number
        const entry: { fn: string; cleanup?: () => void } = { fn: args.fn as string }
        this.observers.set(sub, entry)
        this.respond(reqId, true, null)
        const handler = this.options.observers?.[entry.fn]
        if (handler) {
          const emit = (payload: Json) => {
            if (this.observers.get(sub) === entry) this.enqueue([9, sub, payload ?? null])
          }
          const cleanup = handler(emit, {
            args: (args.args ?? {}) as JsonObject,
            filters: (args.filters ?? {}) as JsonObject,
          })
          if (typeof cleanup === 'function') entry.cleanup = cleanup
        }
        return
      }
      case 'off': {
        const entry = this.observers.get(args.sub as number)
        entry?.cleanup?.()
        this.observers.delete(args.sub as number)
        this.respond(reqId, true, null)
        return
      }
      case 'navPush': {
        const page = this.state.ready?.pages.find((p) => p.name === args.page)
        if (!page) {
          this.error(reqId, 'invalid', `"${args.page}" is not a page of this app`)
          return
        }
        const params = (args.params ?? {}) as JsonObject
        const top = this.state.deck.at(-1)
        if (top && top.name === args.page && JSON.stringify(top.params) === JSON.stringify(params)) {
          this.respond(reqId, true, { result: null })
          return
        }
        const inst = this.nextInst++
        this.cardReq.set(inst, reqId)
        this.setState({
          deck: [
            ...this.state.deck,
            { inst, name: page.name, params, pushed: true, modal: page.modal, fullScreen: page.fullScreen },
          ],
        })
        this.enqueue([6, inst, page.name, params])
        return
      }
      case 'navPop': {
        const top = this.state.deck.at(-1)
        if (!top || top.inst !== args.page || !top.pushed) {
          this.error(reqId, 'invalid', `page ${args.page} is not the top card`)
          return
        }
        this.popTop((args.result ?? null) as Json)
        this.respond(reqId, true, null)
        return
      }
      case 'navReplace': {
        const card = this.state.deck.find((c) => c.inst === args.page)
        if (!card) {
          this.error(reqId, 'invalid', `page ${args.page} is not on the deck`)
          return
        }
        const page = this.state.ready?.pages.find((p) => p.name === args.name)
        if (!page) {
          this.error(reqId, 'invalid', `"${args.name}" is not a page of this app`)
          return
        }
        this.unmountCard(card.inst)
        const inst = this.nextInst++
        const req = this.cardReq.get(card.inst)
        this.cardReq.delete(card.inst)
        if (req !== undefined) this.cardReq.set(inst, req)
        const params = (args.params ?? {}) as JsonObject
        this.setState({
          deck: this.state.deck.map((c) =>
            c === card ? { ...c, inst, name: page.name, params, modal: page.modal, fullScreen: page.fullScreen } : c,
          ),
        })
        this.enqueue([6, inst, page.name, params])
        this.respond(reqId, true, null)
        return
      }
      case 'navPopToRoot':
        while (this.state.deck.at(-1)?.pushed) this.popTop(null)
        this.respond(reqId, true, null)
        return
      case 'toast':
        this.showToast(reqId, args)
        return
      case 'actionMenu':
        this.openDialog(reqId, {
          id: this.nextUiId++,
          kind: 'menu',
          anchor: typeof args.anchor === 'number' ? args.anchor : null,
          title: typeof args.title === 'string' ? args.title : undefined,
          subtitle: typeof args.subtitle === 'string' ? args.subtitle : undefined,
          actions: Array.isArray(args.actions) ? (args.actions as unknown as MenuAction[]) : [],
        })
        return
      case 'confirm':
        this.openDialog(reqId, {
          id: this.nextUiId++,
          kind: 'confirm',
          title: String(args.title ?? ''),
          message: typeof args.message === 'string' ? args.message : undefined,
          confirm: String(args.confirm ?? 'OK'),
          destructive: args.destructive === true,
        })
        return
      case 'prompt':
        this.openDialog(reqId, {
          id: this.nextUiId++,
          kind: 'prompt',
          title: String(args.title ?? ''),
          message: typeof args.message === 'string' ? args.message : undefined,
          initial: typeof args.initial === 'string' ? args.initial : undefined,
          placeholder: typeof args.placeholder === 'string' ? args.placeholder : undefined,
          confirm: String(args.confirm ?? 'OK'),
          keyboard: typeof args.keyboard === 'number' ? catalog.enums.keyboardType[args.keyboard as number] : undefined,
          mono: args.mono === true,
        })
        return
      case 'focus': {
        const id = args.node as number
        this.focusRequests.set(id, args.focused !== false)
        this.notifyNodes([id])
        this.respond(reqId, true, null)
        return
      }
      case 'clipboardWrite': {
        if (args.file !== undefined) {
          this.copyFile(reqId, args)
          return
        }
        const { text } = args
        if (typeof text !== 'string') {
          this.error(reqId, 'invalid', 'clipboardWrite takes text or a file')
          return
        }
        this.copying?.()
        this.log('info', `clipboard: ${text}`)
        this.answer(reqId, () => toClipboard(text))
        return
      }
      case 'openUrl': {
        const url = String(args.url ?? '')
        if (!URL_SCHEMES.test(url)) {
          this.error(reqId, 'forbidden', 'only http, https and mailto')
          return
        }
        if (this.options.openUrl) {
          const opener = this.options.openUrl
          this.answer(
            reqId,
            () => opener(url),
            (opened) => ({ opened: opened === true }),
          )
          return
        }
        this.openDialog(reqId, { id: this.nextUiId++, kind: 'openUrl', url })
        return
      }
      case 'share': {
        const { text, data } = args
        const title = typeof args.title === 'string' ? args.title : undefined
        if (args.file !== undefined) {
          this.sendFile(reqId, args, (file) => toShareSheet({ files: [file], title }))
          return
        }
        if (typeof text !== 'string' && typeof data !== 'string') {
          this.error(reqId, 'invalid', 'share takes text, data or a file')
          return
        }
        this.log('info', `share: ${typeof text === 'string' ? text : (args.filename ?? '')}`)
        this.answer(reqId, async () =>
          toShareSheet(typeof data === 'string' ? { files: [given(args)], title } : { text: text as string, title }),
        )
        return
      }
      case 'saveFile': {
        if (args.file !== undefined) {
          this.sendFile(reqId, args, (file) => this.save(file))
          return
        }
        if (typeof args.data !== 'string') {
          this.error(reqId, 'invalid', 'saveFile takes data or a file')
          return
        }
        this.answer(reqId, async () => this.save(given(args)))
        return
      }
      case 'filesPick': {
        const why = badAccept(args.accept)
        if (why) this.error(reqId, 'invalid', why)
        else if (Date.now() - this.pageTouch > TOUCH_MS) {
          this.error(reqId, 'forbidden', 'the person chooses files right after a press on a page of the app')
        } else this.answer(reqId, this.pickFiles(args as Asked))
        return
      }
      case 'filesSend':
        this.answer(reqId, this.person.send(args))
        return
      case 'filesDrop':
        this.person.drop(args.id as number)
        this.respond(reqId, true, null)
        return
      case 'storageGet':
        this.respond(reqId, true, {
          value: this.storage.has(args.key as string) ? (this.storage.get(args.key as string) ?? null) : null,
        })
        return
      case 'storageSet': {
        const key = String(args.key ?? '')
        const value = (args.value ?? null) as Json
        const size = JSON.stringify(value).length
        let total = size
        for (const [k, v] of this.storage) if (k !== key) total += JSON.stringify(v).length
        if (
          key.length > catalog.limits.maxStorageKeyChars ||
          size > catalog.limits.maxStorageValueBytes ||
          total > catalog.limits.maxStorageBytesPerWorker
        ) {
          this.error(reqId, 'quota', 'storage is full')
          return
        }
        this.storage.set(key, value)
        this.respond(reqId, true, null)
        return
      }
      case 'storageRemove':
        this.storage.delete(String(args.key ?? ''))
        this.respond(reqId, true, null)
        return
      case 'storageKeys':
        this.respond(reqId, true, { keys: [...this.storage.keys()] })
        return
      case 'reportError': {
        const message = String(args.message ?? 'error')
        this.log('error', `reportError${args.fatal ? ' (fatal)' : ''}: ${message}`, 'vm')
        this.respond(reqId, true, null)
        if (args.fatal) this.fail('reported', message)
        return
      }
      default:
        this.error(reqId, 'unsupported', `unknown request method ${method}`)
        return
    }
  }

  /** A function of the caller's, as the worker's own would answer. */
  private async invoke(fn: string, payload: Json): Promise<unknown> {
    const handler = this.options.calls?.[fn]
    if (handler === undefined) throw new HostError('function_not_found', `Function ${fn} not found`)
    return handler(payload, { host: this, ns: this.ns })
  }

  private async pickFiles(asked: Asked): Promise<Json> {
    const answer = await this.person.take(asked, await openFileDialog(asked))
    if (!answer) throw new HostError('quota', 'the app keeps too many files of this worker: send or drop them')
    return answer as unknown as Json
  }

  /** What the storage holds now. */
  storageSnapshot(): Record<string, Json> {
    return Object.fromEntries(this.storage)
  }

  /** A download of the browser's, which says no more than that it began. */
  private save(file: File): JsonObject {
    if (typeof document === 'undefined' || typeof URL.createObjectURL !== 'function') {
      throw new FileError('unsupported', 'nothing can be saved here')
    }
    const url = URL.createObjectURL(file)
    const a = document.createElement('a')
    a.href = url
    a.download = file.name
    a.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
    return { path: `Downloads/${file.name}` }
  }

  // ── Files of the worker (catalogue 7) ────────────────────────────────────

  private readonly files = new Map<string, Promise<ReadFile>>()

  /** The person's own files that the app was told of. */
  private readonly person = new PersonFiles(async (fn, args) => {
    if (!this.allowed(fn)) throw new HostError('forbidden', `${this.ns} may only call ${this.ns}::… functions`)
    return this.invoke(fn, args)
  })
  /** Stops the file on its way to the clipboard: another copy takes its place. */
  private copying: (() => void) | null = null

  /** The whole file, through the caller's `calls`; one with a key is asked for once. */
  readFile(file: HostFile, use: FileUse): Promise<ReadFile> {
    const id = `${use} ${fileId(file)}`
    const known = this.files.get(id)
    if (known) return known
    const read = readFile(file, use, async (fn, payload) => {
      if (!this.allowed(fn)) throw new FileError('forbidden', `${this.ns} may only call ${this.ns}::… functions`)
      const handler = this.options.calls?.[fn]
      if (!handler) throw new FileError('function_not_found', `Function ${fn} not found`)
      return ((await handler(payload, { host: this, ns: this.ns })) ?? null) as Json
    })
    if (file.key !== undefined) {
      this.files.set(id, read)
      read.catch(() => this.files.delete(id))
    }
    return read
  }

  /** clipboardWrite with a file: it is there once the answer comes, and a newer copy takes its place meanwhile. */
  private copyFile(reqId: number, args: JsonObject): void {
    const { file, as } = args
    if (!this.state.deck.length) {
      this.error(reqId, 'forbidden', "a widget can't copy a file")
      return
    }
    if (!isFile(file) || args.text !== undefined || (as !== 'image' && as !== 'text')) {
      this.error(reqId, 'invalid', 'clipboardWrite takes text, or a file and what it goes as: image or text')
      return
    }
    if (this.untouched(reqId)) return
    this.copying?.()
    const stopped = new Promise<never>((_, reject) => {
      this.copying = () => reject(new FileError('cancelled', 'something else was copied'))
    })
    const put = async () => {
      const read = await this.readFile(file, as === 'image' ? 'picture' : 'text')
      return as === 'text' ? textOf(read) : asPng(new Blob([read.bytes], { type: read.mime }))
    }
    this.answer(reqId, () => Promise.race([put(), stopped]).then(toClipboard))
  }

  /** share and saveFile with a file, in place of the bytes. */
  private sendFile(reqId: number, args: JsonObject, send: (file: File) => Json | Promise<Json>): void {
    const { file, filename } = args
    if (!isFile(file) || args.data !== undefined || typeof filename !== 'string' || !filename) {
      this.error(reqId, 'invalid', 'a file with its filename, or data: not both')
      return
    }
    if (this.untouched(reqId)) return
    this.answer(reqId, async () => {
      const { bytes, mime } = await this.readFile(file, 'file')
      const type = typeof args.mime === 'string' ? args.mime : mime
      return send(new File([bytes], filename, { type }))
    })
  }

  private popTop(result: Json): void {
    const card = this.state.deck.at(-1)
    if (!card) return
    this.setState({ deck: this.state.deck.slice(0, -1) })
    this.unmountCard(card.inst)
    const req = this.cardReq.get(card.inst)
    this.cardReq.delete(card.inst)
    if (req !== undefined) this.respond(req, true, { result })
  }

  /** The card left the deck: the host forgets its root (the script destroys it) and sends `unmount`. */
  private unmountCard(inst: number): void {
    this.tree.dropRoot(inst)
    this.setState({ roots: new Map(this.tree.roots) })
    this.enqueue([7, inst])
  }

  // ── Toasts and dialogs ───────────────────────────────────────────────────

  private showToast(reqId: number, args: JsonObject): void {
    const kind = (catalog.enums.toastKind[(args.kind as number) ?? 0] ?? 'info') as Toast['kind']
    const action = typeof args.action === 'string' ? args.action : undefined
    this.endToast(false)
    const toast: Toast = { id: this.nextUiId++, text: String(args.text ?? ''), kind, action }
    if (action) this.toastReq.set(toast.id, reqId)
    else this.respond(reqId, true, null)
    this.setState({ toast })
    this.toastTimer = setTimeout(() => this.endToast(false), action ? TOAST_ACTION_MS : TOAST_MS)
  }

  /** The visible toast goes: with an action, its request answers whether the person tapped it. */
  private endToast(tapped: boolean): void {
    const toast = this.state.toast
    if (this.toastTimer) clearTimeout(this.toastTimer)
    this.toastTimer = null
    if (!toast) return
    const req = this.toastReq.get(toast.id)
    this.toastReq.delete(toast.id)
    if (req !== undefined) this.respond(req, true, { action: tapped })
    this.setState({ toast: null })
  }

  /** The person tapped the toast's action (true) or swiped it away (false). */
  toastDone(id: number, tapped: boolean): void {
    if (this.state.toast?.id === id) this.endToast(tapped)
  }

  private openDialog(reqId: number, dialog: Dialog): void {
    this.dialogReq.set(dialog.id, reqId)
    this.dialogs.push(dialog)
    if (!this.state.dialog) this.setState({ dialog: this.dialogs[0] })
  }

  /**
   * The person answered the open dialog: a menu's index (-1 dismissed), a confirm's boolean, a prompt's
   * text (null cancelled), an openUrl's boolean (true: opened).
   */
  answerDialog(id: number, value: number | boolean | string | null): void {
    const dialog = this.dialogs.find((d) => d.id === id)
    if (!dialog) return
    this.dialogs = this.dialogs.filter((d) => d !== dialog)
    const req = this.dialogReq.get(id)
    this.dialogReq.delete(id)
    if (req !== undefined) {
      switch (dialog.kind) {
        case 'menu':
          this.respond(req, true, { index: typeof value === 'number' ? value : -1 })
          break
        case 'confirm':
          this.respond(req, true, { ok: value === true })
          break
        case 'prompt':
          this.respond(req, true, { text: typeof value === 'string' ? value : null })
          break
        case 'openUrl':
          if (value === true && typeof window !== 'undefined') window.open(dialog.url, '_blank', 'noopener,noreferrer')
          this.respond(req, true, { opened: value === true })
          break
      }
    }
    this.setState({ dialog: this.dialogs[0] ?? null })
  }

  /** A type's name by tag (`10` → `Text`). */
  typeName(tag: number): string {
    return typesByTag.get(tag)?.name ?? `Unknown(${tag})`
  }
}
