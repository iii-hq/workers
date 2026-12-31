/**
 * Typed wrappers over the browser worker's functions and event functions, as
 * the native app uses them (design §8; the wire source is
 * browser/src/functions/*.rs and browser/src/events.rs, the same ids and
 * payloads the console UI uses in ui/src/lib/browser.ts).
 */

import {
  IiiError,
  iii,
  type JsonObject,
  type JsonValue,
  type ObserveSource,
  type Unsubscribe,
} from '@iii-dev/native-ui'

/**
 * The worker's event functions: each returns the event it is called with.
 * None takes args here; an observer picks a tab with a filter on
 * `input.session_id` ({@link forSession}).
 */
export const EVENT = {
  sessionStarted: 'browser::on-session-started',
  sessionStopped: 'browser::on-session-stopped',
  sessionUpdated: 'browser::on-session-updated',
  navigated: 'browser::on-navigated',
  consoleEvent: 'browser::on-console-event',
  networkEvent: 'browser::on-network-event',
  handoffRequested: 'browser::on-handoff-requested',
  handoffResolved: 'browser::on-handoff-resolved',
  installProgress: 'browser::on-chromium-install-progress',
  step: 'browser::on-step',
  picked: 'browser::on-picked',
} as const

/** The tab list re-reads on these: opened, closed, slept/woke/retitled, navigated. */
export const LIFECYCLE = [EVENT.sessionStarted, EVENT.sessionStopped, EVENT.sessionUpdated, EVENT.navigated] as const

/** Observes the calls of an event function for tab `session` only. */
export function forSession(session: string): ObserveSource {
  return { filters: { 'input.session_id': { $eq: session } } }
}

/**
 * The RemoteScreen wire of the browser (design §6.7, exact): the tab as video
 * (`stream`), and as pictures where there is no way for it: the host keeps
 * `window` calls of `pull` waiting at the worker, each room for one picture,
 * so a slow network never queues them. A host that knows neither observes
 * `frames`, as before. Then a seed read, a leased viewer that renews every
 * 6 s, the resize that makes the tab a phone the size of the view, and the
 * input gestures of the pictures (a person's own: the worker draws no agent
 * cursor for them); over the video, input goes on its own connection. `field`
 * is the page's field that has the focus, for the phone's keyboard: what is
 * written goes as edits, over the video too (`t: 'e'`). `ask` is what the page
 * asks and its picture does not show: an alert, or what the browser opens to
 * choose from a list, a date, a colour or files. What a person answers goes
 * under a name with `secret` in it, which the traces leave out.
 */
export const WIRE = {
  stream: {
    start: {
      fn: 'browser::stream::start',
      args: {
        session_id: '$session',
        viewer_id: '$viewer',
        scale: '$scale',
        lease_ms: 20000,
        screen_width: '$sw',
        screen_height: '$sh',
      },
      renewMs: 6000,
    },
    answer: { fn: 'browser::stream::answer', args: { session_id: '$session', viewer_id: '$viewer', sdp: '$sdp' } },
    renew: {
      fn: 'browser::stream::renew',
      args: { session_id: '$session', viewer_id: '$viewer', scale: '$scale', lease_ms: 20000 },
    },
    stop: { fn: 'browser::stream::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
  },
  pull: {
    fn: 'browser::frame',
    args: { session_id: '$session', viewer_id: '$viewer', since_frame: '$seq', wait_ms: 10000 },
    window: 2,
  },
  frames: { fn: 'browser::on-frame-event', args: { session_id: '$session' } },
  seed: { fn: 'browser::frame', args: { session_id: '$session', since_frame: '$seq' } },
  start: {
    fn: 'browser::screencast::start',
    args: { session_id: '$session', viewer_id: '$viewer', lease_ms: 20000, scale: '$scale' },
    renewMs: 6000,
  },
  stop: { fn: 'browser::screencast::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
  resize: {
    fn: 'browser::resize',
    args: {
      by: 'person',
      session_id: '$session',
      width: '$w',
      height: '$h',
      device_scale_factor: '$dpr',
      mobile: '$mobile',
      fit: true,
    },
    debounceMs: 180,
    minChangeDp: 4,
  },
  field: {
    events: { fn: 'browser::on-field-event', args: { session_id: '$session' } },
    read: { fn: 'browser::field::get', args: { session_id: '$session', viewer_id: '$viewer' } },
    edit: {
      fn: 'browser::field::edit',
      // By this name the engine's traces keep nothing of what is written.
      args: { by: 'person', session_id: '$session', viewer_id: '$viewer', field: '$field', secret_edits: '$edits' },
    },
    step: {
      fn: 'browser::field::step',
      args: { by: 'person', session_id: '$session', viewer_id: '$viewer', field: '$field', step: '$step' },
    },
  },
  ask: {
    events: { fn: 'browser::on-ask-event', args: { session_id: '$session' } },
    read: { fn: 'browser::ask::get', args: { by: 'person', session_id: '$session' } },
    answer: {
      fn: 'browser::ask::answer',
      args: { by: 'person', session_id: '$session', ask_id: '$ask', secret_answer: '$answer' },
    },
    file: {
      fn: 'browser::ask::file',
      args: { by: 'person', session_id: '$session', ask_id: '$ask', secret_file: '$file' },
    },
  },
  input: {
    fn: 'browser::act',
    tap: {
      by: 'person',
      session_id: '$session',
      action: 'click',
      x: '$x',
      y: '$y',
      button: 'left',
      click_count: '$count',
      ghost_cursor: false,
    },
    scroll: {
      by: 'person',
      session_id: '$session',
      action: 'scroll',
      x: '$x',
      y: '$y',
      delta_x: '$dx',
      delta_y: '$dy',
      ghost_cursor: false,
    },
    type: { by: 'person', session_id: '$session', action: 'type', text: '$text', ghost_cursor: false },
    key: { by: 'person', session_id: '$session', action: 'press', key: '$key', ghost_cursor: false },
  },
} as const satisfies JsonObject

/** How wide a page is that sees a computer, on a screen that is narrower than one. */
const COMPUTER = 1280

/**
 * {@link WIRE} for such a page, `tall` times as tall as it is wide: the screen
 * shows it smaller, whole. A picture as wide as the page has as many pixels.
 */
export function computerWire(tall: number): JsonObject {
  const { stream, start, resize } = WIRE
  const at = <T extends { args: object }>(step: T) => ({ ...step, args: { ...step.args, scale: 1 } })
  return {
    ...WIRE,
    stream: { ...stream, start: at(stream.start), renew: at(stream.renew) },
    start: at(start),
    resize: {
      ...resize,
      args: { ...resize.args, width: COMPUTER, height: Math.round(COMPUTER * tall), device_scale_factor: 1 },
    },
  }
}

/**
 * A tab as a small picture that moves, once a second: it wakes no tab, it is
 * nobody who watches, and nothing of it goes back to the page. The host stops
 * it out of sight.
 */
export const PREVIEW_WIRE = {
  frames: { fn: 'browser::on-frame-event', args: { session_id: '$session' } },
  pull: {
    fn: 'browser::frame',
    args: { session_id: '$session', viewer_id: '$viewer', since_frame: '$seq', wait_ms: 10000, preview: true },
    window: 1,
  },
  start: {
    fn: 'browser::screencast::start',
    args: {
      session_id: '$session',
      viewer_id: '$viewer',
      lease_ms: 20000,
      preview: true,
      max_width: 340,
      every_ms: 1000,
    },
    renewMs: 6000,
  },
  stop: { fn: 'browser::screencast::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
} as const satisfies JsonObject

// ── Payloads ────────────────────────────────────────────────────────────────

/** One step of an agent in a tab, in the worker's own words. */
export interface Step {
  /** Rises from step to step. */
  id: number
  /** Rises with each change: of two with one `id` the higher is so, also after its end. */
  rev: number
  text: string
  /** In ms. */
  began: number
  /** Null: it is under way. */
  ended: number | null
  ok: boolean | null
}

/** One of the Chat, which may have no name yet. */
export interface Conversation {
  id: string
  name?: string
}

/**
 * Who has a tab's page: an agent that acts there, nobody but the person it
 * asked (`asked`), or a person who took it for themselves.
 */
export interface Holder {
  kind: 'agent' | 'asked' | 'person'
  /** Whose agent it is. */
  conversation?: Conversation
  /** In ms. */
  since?: number
  /** What the agent asked, while nobody did it. */
  request?: WaitingHandoff
  /** The newest step of an agent that has the page. */
  step?: Step
}

/** `SessionInfo` (browser/src/functions/sessions.rs). */
export interface SessionInfo {
  session_id: string
  url: string
  title?: string
  headless?: boolean
  read_only?: boolean
  incognito?: boolean
  /** Absent for a tab in the default profile, and from older workers. */
  profile?: TabProfile
  /** False while the tab sleeps; opening it wakes it. */
  active?: boolean
  ttl_ms?: number
  created_ms?: number
  last_used_ms?: number
  console_entries?: number
  /** Of a window that a site opened: the tab whose page opened it. */
  opener?: string
  /** What the tab waits for a person to do, oldest first. */
  handoffs?: readonly WaitingHandoff[]
  /** How many questions of the page's own wait for an answer (an alert, a list to choose from…). */
  asks?: number
  /** Whose agent opened the tab. */
  conversation?: Conversation
  /** Null: nobody has the page. */
  holder?: Holder | null
  /** Something here waits for a person: see {@link waitsFor}. */
  waits?: boolean
  /** How many things went wrong on its page since it was opened. */
  wrong?: number
}

/** One thing that went wrong on a page, however often. */
export interface Wrong {
  id: number
  /** A server's 4xx or 5xx, a request without an answer, what a script threw, what the page reported. */
  kind: 'answered' | 'unreachable' | 'threw' | 'logged'
  method?: string
  host?: string
  path?: string
  /** What a request was for. */
  of?: string
  status?: number
  /** Chromium's word for why there is no answer. */
  error?: string
  line?: number
  /** The first line of what was thrown or reported. */
  text?: string
  /** The last time, in ms. */
  last: number
  times: number
  took_ms?: number
}

/** One of them in full, as far as it is known. */
export interface WrongDetail {
  /** False: the tab shows another page, or the answer is gone. */
  kept: boolean
  cut?: boolean
  method?: string
  status?: number
  error?: string
  took_ms?: number
  url?: string
  answer?: string
  stack?: string
}

/** A part of a page that somebody held. */
export interface Picked {
  tag: string
  attributes: Record<string, string>
  html: string
  text: string
  /** x, y, width and height in the page's own px, from what is in view. */
  bounds?: readonly [number, number, number, number]
}

/** The browser profile a tab is in: a set of sign-ins of its own. */
export interface TabProfile {
  id: string
  /** Absent when the profile is gone; the tab then opens no more. */
  name?: string
}

/** `ProfileInfo` (browser/src/functions/profiles.rs). */
export interface Profile {
  id: string
  name: string
  default?: boolean
  agents?: boolean
}

export interface WaitingHandoff {
  handoff_id: string
  instructions?: string
  /** The words on the button that confirms. */
  confirm_label?: string
  /** When it was asked, in ms. */
  timestamp?: number
}

/** Whether tab `s` can't go on without a person. */
export const waitsFor = (s: SessionInfo): boolean =>
  s.holder?.kind === 'asked' || !!s.holder?.request || !!s.handoffs?.length || (s.asks ?? 0) > 0

export interface StartResult {
  session_id: string
  url: string
  headless?: boolean
  read_only?: boolean
  incognito?: boolean
  profile?: unknown
  timed_out?: boolean
  error?: string
}

export interface NavigateResult {
  ok: boolean
  url: string
  title?: string
  timed_out?: boolean
  /** Chromium's error text when the page did not load (the tab shows its error page). */
  error?: string
}

export interface HistoryResult {
  ok: boolean
  url: string
  /** False when back/forward had no entry to move to. */
  moved: boolean
}

export interface ConsoleEntry {
  seq: number
  timestamp: number
  /** `log`, `info`, `warning`, `error`, `debug` or `exception`. */
  level: string
  text: string
  source?: string
}

export interface NetworkEntry {
  seq: number
  timestamp: number
  method: string
  url: string
  status?: number | null
  mime_type?: string | null
  failed: boolean
  error?: string | null
}

export interface LogRead<E> {
  entries: E[]
  last_seq: number
  dropped: number
}

export interface Visit {
  url: string
  title?: string
  timestamp: number
}

export interface FindResult {
  ok: boolean
  count: number
  /** 1-based; 0 when there is no match. */
  index: number
  query: string
}

export interface ScreenshotResult {
  content?: ({ type: 'image'; mime?: string; data?: string } | { type: 'text'; text?: string })[]
  details?: { url?: string; width?: number; height?: number }
}

export type InstallPhase = 'resolving' | 'downloading' | 'extracting' | 'verifying' | 'done' | 'failed'

/** `browser::on-chromium-install-progress` and `chromium::status().job`. */
export interface InstallProgress {
  job_id: string
  phase: InstallPhase
  version?: string
  bytes_done: number
  bytes_total?: number
  path?: string
  error?: string
  hint?: string
}

export interface ChromiumStatus {
  found: boolean
  path?: string
  version?: string
  /** `chromium`, `lightpanda`, or `obscura`. */
  engine?: string
  install?: { supported: boolean; approx_download_mb?: number; reason?: string }
  job?: InstallProgress
}

export interface InstallResult {
  job_id?: string
  status: 'started' | 'running' | 'already-installed'
  path?: string
  version?: string
}

export interface SessionStarted {
  session_id: string
  url: string
  /** Of a window that a site opened: the tab whose page opened it. */
  opener?: string
  /** Whose act that was for: `person`, `agent`, or the `page` on its own. */
  by?: string
}

export interface SessionStopped {
  session_id: string
  /** `stopped`, `idle`, `expired`, `crashed`, `make_room`, or `closed` by its own page. */
  reason: string
}

export interface SessionUpdated {
  session_id: string
  active: boolean
  url: string
  title?: string
  /** Null: nobody has the page. Absent from a worker that doesn't say. */
  holder?: unknown
  /** Absent from a worker that says it in its list alone. */
  asks?: unknown
  wrong?: unknown
}

export interface StepEvent {
  session_id: string
  step?: unknown
}

export interface PickedEvent {
  session_id: string
  element?: unknown
}

export interface Navigated {
  session_id: string
  url: string
}

export interface ConsoleEvent {
  session_id: string
  entry: ConsoleEntry
}

export interface NetworkEvent {
  session_id: string
  entry: NetworkEntry
}

export interface HandoffRequested extends WaitingHandoff {
  session_id: string
}

export interface HandoffResolved {
  session_id: string
  handoff_id: string
}

// ── Calls ───────────────────────────────────────────────────────────────────

/** Every call the app waits on (a list read, a new tab, a find…). */
export const CALL_TIMEOUT_MS = 30_000
/** A person holds their finger on the page until it is said what is there. */
export const PICK_TIMEOUT_MS = 3_000
/** What is there is told before the call for it is answered, and another way: it may come after, by this much. */
export const PICK_LATE_MS = 1_000
/** How long the page may take to say something of a part that is held. */
export const PAGE_TIMEOUT_MS = 3_000
/** navigate and history block until the page loads (the worker caps it at 30 s by default). */
const LOAD_TIMEOUT = 45_000
/** A menu waits for this one: without an answer it opens without profiles. */
const PROFILES_TIMEOUT = 3_000

/**
 * Calls `browser::<fn>` with an explicit timeout, and settles at that
 * timeout on its own too: the UI state behind a call (the list's read, New
 * tab, the history buttons, the loading bar) must recover even when the
 * host does not enforce it. A late answer is dropped.
 *
 * `by`: agents call the same functions, and are kept out of a page that a
 * person took for themselves.
 */
function call<T>(fn: string, payload: JsonObject, timeoutMs = CALL_TIMEOUT_MS): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new IiiError('timeout', "The engine didn't answer in time")), timeoutMs)
    iii.call<T>(`browser::${fn}`, { ...payload, by: 'person' }, { timeoutMs }).then(
      (value) => {
        clearTimeout(timer)
        resolve(value)
      },
      (err: unknown) => {
        clearTimeout(timer)
        reject(err)
      },
    )
  })
}

/** This app, where the worker asks which screen it is. */
const VIEWER = `native-ui-${Math.random().toString(36).slice(2, 10)}`

export const browser = {
  list: () => call<{ sessions?: unknown }>('sessions::list', {}).then((r) => sessionsOf(r?.sessions)),
  /** `preview: false`: this app shows the tab itself, consoles need not pop a preview of it. */
  start: (incognito: boolean, profile?: string) =>
    call<StartResult>('sessions::start', compact({ incognito: incognito || undefined, profile, preview: false })),
  profiles: () =>
    call<{ profiles?: unknown }>('profiles::list', {}, PROFILES_TIMEOUT).then(
      (r) => profilesOf(r?.profiles),
      () => [],
    ),
  stop: (session: string) => call<{ ok: boolean }>('sessions::stop', { session_id: session }),
  navigate: (session: string, url: string) =>
    call<NavigateResult>('navigate', { session_id: session, url }, LOAD_TIMEOUT),
  history: (session: string, action: 'back' | 'forward' | 'reload') =>
    call<HistoryResult>('history', { session_id: session, action }, LOAD_TIMEOUT),
  visits: (session: string, query: string) =>
    call<{ visits?: Visit[] }>('history::list', query ? { session_id: session, query } : { session_id: session }).then(
      (r) => r?.visits ?? [],
    ),
  consoleRead: (session: string, opts: { level?: string; pattern?: string; sinceSeq?: number; limit: number }) =>
    call<LogRead<ConsoleEntry>>(
      'console::read',
      compact({ session_id: session, ...readOpts(opts), level: opts.level }),
    ),
  networkRead: (session: string, opts: { failedOnly?: boolean; pattern?: string; sinceSeq?: number; limit: number }) =>
    call<LogRead<NetworkEntry>>(
      'network::read',
      compact({ session_id: session, ...readOpts(opts), failed_only: opts.failedOnly || undefined }),
    ),
  find: (session: string, query: string, action: 'search' | 'next' | 'previous' | 'close') =>
    call<FindResult>('find-in-page', { session_id: session, query, action }),
  zoom: (session: string, action: 'in' | 'out' | 'reset' | 'set' | 'read', level?: number) =>
    call<{ ok: boolean; level: number }>('zoom', compact({ session_id: session, action, level })).then(
      (r) => r?.level ?? 100,
    ),
  screenshot: (session: string) => call<ScreenshotResult>('screenshot', { session_id: session, format: 'png' }),
  clearData: (session: string) =>
    call<{ ok: boolean; cleared?: string[] }>('clear-data', {
      session_id: session,
      cookies: true,
      cache: true,
      storage: true,
    }).then((r) => r?.cleared ?? []),
  click: (session: string, x: number, y: number, button: 'left' | 'right') =>
    call<{ ok: boolean }>('act', { session_id: session, action: 'click', x, y, button }),
  handoffDone: (session: string, handoff: string) =>
    call<{ ok: boolean }>('handoff::confirm', { session_id: session, handoff_id: handoff }),
  /** The page is the person's alone: agents look at it, and their acts are not done, until {@link browser.giveBack}. */
  take: (session: string) =>
    call<{ ok: boolean; holder?: unknown }>('sessions::take', { session_id: session, viewer_id: VIEWER }),
  giveBack: (session: string) =>
    call<{ ok: boolean; holder?: unknown }>('sessions::give_back', { session_id: session }),
  steps: (session: string) =>
    call<{ steps?: unknown }>('steps::read', { session_id: session }).then((r) => stepsOf(r?.steps)),
  wrong: (session: string) =>
    call<{ entries?: unknown }>('wrong::read', { session_id: session }).then((r) => wrongsOf(r?.entries)),
  wrongDetail: (session: string, id: number) =>
    call<unknown>('wrong::detail', { session_id: session, id }).then(detailOf),
  evaluate: (session: string, expression: string) =>
    call<{ ok?: boolean; value?: unknown }>('evaluate', {
      session_id: session,
      expression,
      timeout_ms: PAGE_TIMEOUT_MS,
    }).then((r) => {
      if (r?.ok === false) throw new Error("The page didn't answer")
      return r?.value
    }),
  /** Asks what is at a point of the page: {@link EVENT.picked} says it, but not of which point. One at a time. */
  pick: (session: string, x: number, y: number) =>
    call<{ ok: boolean }>('pick::resolve', { session_id: session, x, y }),
  chromiumStatus: () => call<ChromiumStatus>('chromium::status', {}),
  chromiumInstall: () => call<InstallResult>('chromium::install', {}),
}

/**
 * The worker's sessions as the app trusts them: an entry that is not an
 * object with a string `session_id` is skipped (the others still show), a
 * field of the wrong type is dropped, and a repeated id keeps its last entry.
 */
export function sessionsOf(raw: unknown): SessionInfo[] {
  if (!Array.isArray(raw)) return []
  const byId = new Map<string, SessionInfo>()
  for (const entry of raw) {
    if (!entry || typeof entry !== 'object') continue
    const e = entry as Record<string, unknown>
    const id = e.session_id
    if (typeof id !== 'string' || !id) continue
    const s: SessionInfo = { session_id: id, url: typeof e.url === 'string' ? e.url : '' }
    if (typeof e.title === 'string') s.title = e.title
    if (typeof e.read_only === 'boolean') s.read_only = e.read_only
    if (typeof e.incognito === 'boolean') s.incognito = e.incognito
    const profile = tabProfileOf(e.profile)
    if (profile) s.profile = profile
    if (typeof e.active === 'boolean') s.active = e.active
    if (typeof e.opener === 'string') s.opener = e.opener
    if (Array.isArray(e.handoffs)) s.handoffs = e.handoffs.filter(isWaitingHandoff)
    if (isNumber(e.last_used_ms)) s.last_used_ms = e.last_used_ms
    s.asks = isNumber(e.asks) ? e.asks : 0
    s.wrong = isNumber(e.wrong) ? e.wrong : 0
    s.conversation = conversationOf(e.conversation)
    s.holder = holderOf(e.holder)
    s.waits = waitsFor(s)
    byId.delete(id)
    byId.set(id, s)
  }
  return [...byId.values()]
}

/** The profile a tab says it is in; undefined for anything that is none. */
export function tabProfileOf(raw: unknown): TabProfile | undefined {
  const { id, name } = (raw ?? {}) as Record<string, unknown>
  if (typeof id !== 'string' || !id) return undefined
  return typeof name === 'string' ? { id, name } : { id }
}

function profilesOf(raw: unknown): Profile[] {
  if (!Array.isArray(raw)) return []
  return raw.filter((p): p is Profile => typeof p?.id === 'string' && typeof p?.name === 'string')
}

const isWaitingHandoff = (h: unknown): h is WaitingHandoff =>
  typeof (h as WaitingHandoff | null)?.handoff_id === 'string'

const isNumber = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n)

function conversationOf(raw: unknown): Conversation | undefined {
  const c = raw as { id?: unknown; name?: unknown } | null | undefined
  if (typeof c?.id !== 'string') return undefined
  return typeof c.name === 'string' && c.name ? { id: c.id, name: c.name } : { id: c.id }
}

/** Who has a page, as the worker says it; null for nobody, and for what this app doesn't know. */
export function holderOf(raw: unknown): Holder | null {
  const h = raw as Record<string, unknown> | null
  if (!h || typeof h !== 'object' || (h.kind !== 'agent' && h.kind !== 'asked' && h.kind !== 'person')) return null
  const holder: Holder = { kind: h.kind }
  const whose = conversationOf(h.conversation)
  if (whose) holder.conversation = whose
  if (isNumber(h.since)) holder.since = h.since
  if (isWaitingHandoff(h.request)) holder.request = h.request
  const step = stepOf(h.step)
  if (step) holder.step = step
  return holder
}

export function stepOf(raw: unknown): Step | null {
  const s = raw as Record<string, unknown> | null
  if (!s || typeof s !== 'object' || !isNumber(s.id) || !isNumber(s.rev) || typeof s.text !== 'string') return null
  return {
    id: s.id,
    rev: s.rev,
    text: s.text,
    began: isNumber(s.began) ? s.began : 0,
    ended: isNumber(s.ended) ? s.ended : null,
    ok: typeof s.ok === 'boolean' ? s.ok : null,
  }
}

const stepsOf = (raw: unknown): Step[] =>
  Array.isArray(raw) ? raw.map(stepOf).filter((s): s is Step => s !== null) : []

function readOpts(opts: { pattern?: string; sinceSeq?: number; limit: number }): JsonObject {
  return compact({ pattern: opts.pattern || undefined, since_seq: opts.sinceSeq || undefined, limit: opts.limit })
}

/** `fields` without the undefined ones (the worker's inputs reject nothing, but the wire stays small). */
function compact(fields: Record<string, JsonValue | undefined>): JsonObject {
  const out: JsonObject = {}
  for (const [k, v] of Object.entries(fields)) if (v !== undefined) out[k] = v
  return out
}

/**
 * Observes event function `functionId` of the browser (observe first, read
 * after `ready`). A failed observer is reported once and left disposed.
 */
export function listen<P>(
  functionId: string,
  source: ObserveSource,
  handler: (payload: P) => void,
): Unsubscribe & {
  ready: Promise<boolean>
} {
  const off = iii.on<P>(functionId, source, (payload) => {
    if (payload && typeof payload === 'object') handler(payload)
  })
  const ready = off.ready.then(
    () => true,
    (err: unknown) => {
      iii.reportError(err)
      return false
    },
  )
  return Object.assign(() => off(), { ready })
}

const KINDS = ['answered', 'unreachable', 'threw', 'logged']
const isText = (t: unknown): t is string => typeof t === 'string' && t !== ''
const text = (t: unknown) => (isText(t) ? t : undefined)
const number = (n: unknown) => (isNumber(n) ? n : undefined)

/** The rows of `wrong::read` that this app knows. */
export function wrongsOf(raw: unknown): Wrong[] {
  if (!Array.isArray(raw)) return []
  return raw.flatMap((e: Record<string, unknown> | null) => {
    if (!e || !isNumber(e.id) || !KINDS.includes(e.kind as string)) return []
    return {
      id: e.id,
      kind: e.kind as Wrong['kind'],
      method: text(e.method),
      host: text(e.host),
      path: text(e.path),
      of: text(e.of),
      status: number(e.status),
      error: text(e.error),
      line: number(e.line),
      text: text(e.secret_text),
      last: number(e.last) ?? 0,
      times: number(e.times) ?? 1,
      took_ms: number(e.took_ms),
    }
  })
}

function detailOf(raw: unknown): WrongDetail {
  const d = (raw ?? {}) as Record<string, unknown>
  return {
    kept: d.kept === true,
    cut: d.cut === true,
    method: text(d.method),
    status: number(d.status),
    error: text(d.error),
    took_ms: number(d.took_ms),
    url: text(d.secret_url),
    answer: text(d.secret_answer),
    stack: text(d.secret_stack),
  }
}

export function pickedOf(raw: unknown): Picked | null {
  const e = raw as Record<string, unknown> | null
  if (!e || typeof e !== 'object' || !isText(e.tag)) return null
  const all = (e.attributes ?? {}) as Record<string, unknown>
  const attributes: Record<string, string> = {}
  for (const name of Object.keys(all)) if (typeof all[name] === 'string') attributes[name] = all[name] as string
  const b = (e.bounds ?? {}) as Record<string, unknown>
  const at = [b.x, b.y, b.width, b.height]
  return {
    tag: e.tag,
    attributes,
    html: text(e.outer_html) ?? '',
    text: text(e.text) ?? '',
    bounds:
      at.every(isNumber) && (at[2] as number) > 0 && (at[3] as number) > 0
        ? (at as unknown as Picked['bounds'])
        : undefined,
  }
}
