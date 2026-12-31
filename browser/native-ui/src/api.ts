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

// ── Payloads ────────────────────────────────────────────────────────────────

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
}

export interface WaitingHandoff {
  handoff_id: string
  instructions?: string
  /** The words on the button that confirms. */
  confirm_label?: string
}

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

export const browser = {
  list: () => call<{ sessions?: unknown }>('sessions::list', {}).then((r) => sessionsOf(r?.sessions)),
  /** `preview: false`: this app shows the tab itself, consoles need not pop a preview of it. */
  start: (incognito: boolean, profile?: string) =>
    call<StartResult>('sessions::start', compact({ incognito: incognito || undefined, profile, preview: false })),
  /** The profiles beside the default one; none from a worker that has no profiles. */
  ownProfiles: () =>
    call<{ profiles?: unknown }>('profiles::list', {}, PROFILES_TIMEOUT).then(
      (r) => profilesOf(r?.profiles).filter((p) => !p.default),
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
