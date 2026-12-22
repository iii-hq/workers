/**
 * Typed wrappers over the computer worker's functions and events, as the
 * native app uses them (the wire source is computer/src/functions/*.rs,
 * computer/src/events.rs and computer/src/frames.rs).
 */

import {
  IiiError,
  iii,
  type JsonObject,
  type JsonValue,
  type ObserveSource,
  type Unsubscribe,
} from '@iii-dev/native-ui'

/** The functions the app observes. `act`'s output says what was done, never the text typed. */
export const EVENT = {
  sessionStarted: 'computer::on-session-started',
  sessionStopped: 'computer::on-session-stopped',
  control: 'computer::on-control-changed',
  act: 'computer::act',
  frame: 'computer::on-frame-changed',
} as const

/** Observes the calls about desktop `session` only. */
export function forSession(session: string): ObserveSource {
  return { filters: { 'input.session_id': { $eq: session } } }
}

const VIEW = {
  frames: { fn: EVENT.frame, args: { session_id: '$session', include_image: true } },
  seed: { fn: 'computer::frame', args: { session_id: '$session', since_frame: '$seq' } },
  start: {
    fn: 'computer::screencast::start',
    args: { session_id: '$session', viewer_id: '$viewer' },
    renewMs: 6000,
  },
  stop: { fn: 'computer::screencast::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
} as const satisfies JsonObject

/** The RemoteScreen's wire while only watching: no input and no resize go out. */
export const WATCH_WIRE: JsonObject = VIEW

/**
 * The wire while the person holds control with `token`: their taps and keys,
 * and, with `fit`, the desktop takes the shape of the view.
 */
export function controlWire(token: string, fit: boolean): JsonObject {
  const mine = { session_id: '$session', control_token: token }
  const wire: JsonObject = {
    ...VIEW,
    input: {
      fn: 'computer::act',
      tap: { ...mine, action: 'click', x: '$x', y: '$y' },
      scroll: { ...mine, action: 'scroll', x: '$x', y: '$y', scroll_px_x: '$dx', scroll_px_y: '$dy' },
      type: { ...mine, action: 'type', text: '$text' },
      key: { ...mine, action: 'press', keys: ['$key'] },
    },
  }
  if (fit) {
    wire.resize = {
      fn: 'computer::resize',
      args: { ...mine, width: '$w', height: '$h' },
      debounceMs: 180,
      minChangeDp: 4,
    }
  }
  return wire
}

// ── Payloads ────────────────────────────────────────────────────────────────

export interface Support {
  supported: boolean
  reason?: string
}

/** `SessionInfo` (computer/src/functions/sessions.rs), as the app trusts it. */
export interface Desktop {
  id: string
  /** `native` for this machine, `sandbox:…` for a sandbox, else the address. */
  endpoint: string
  os: string
  width: number
  height: number
  startedAt: number
  usedAt: number
  /** Pointer, keyboard and pictures. */
  coordinates: Support
  /** One-sentence tasks (`computer::run`). */
  semantic: Support
  controlled: boolean
  resizable: boolean
}

export interface Picture {
  src: string
  seq: number
}

export interface FrameChange {
  session_id: string
  frame_seq: number
  change: 'updated' | 'cleared'
  /** The desktop's size: it takes the shape of the phone of who controls it. */
  width: number
  height: number
  /** The same value is the same picture. */
  fingerprint?: string
}

export interface ActDone {
  ok: boolean
  detail: string
}

export interface ControlChanged {
  session_id: string
  controlled: boolean
}

export interface Lease {
  token: string
  until_ms: number
}

export type RunStatus =
  | 'done'
  | 'blocked'
  | 'stalled'
  | 'needs_text'
  | 'max_steps'
  | 'deadline'
  | 'interrupted'
  | 'judge_unavailable'

export interface RunStep {
  operation: string
  target?: string
  changed: boolean
  error?: string
}

export interface RunResult {
  status: RunStatus
  reason?: string
  steps: RunStep[]
  needs_text?: { label: string }
}

// ── Calls ───────────────────────────────────────────────────────────────────

export const CALL_TIMEOUT_MS = 30_000
/** A sandbox may boot a machine and pull its image first. */
const START_TIMEOUT_MS = 120_000
const RUN_BUDGET_MS = 90_000

/**
 * Calls `computer::<fn>` and settles at its timeout on its own too, so the
 * state behind a call recovers even when the host does not enforce it.
 */
function call<T>(fn: string, payload: JsonObject, timeoutMs = CALL_TIMEOUT_MS): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new IiiError('timeout', "The engine didn't answer in time")), timeoutMs)
    iii.call<T>(`computer::${fn}`, payload, { timeoutMs }).then(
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

export type OpenKind = 'this' | 'sandbox' | 'remote'

export const computer = {
  list: () => call<{ sessions?: unknown }>('sessions::list', {}).then((r) => desktopsOf(r?.sessions)),
  start: (kind: OpenKind, value: string) =>
    call<{ session_id: string }>(
      'sessions::start',
      kind === 'this' ? { native: true } : kind === 'sandbox' ? { image: value } : { endpoint: value },
      START_TIMEOUT_MS,
    ),
  stop: (session: string) => call<{ ok: boolean }>('sessions::stop', { session_id: session }),
  watch: (session: string, viewer: string) =>
    call<{ ok: boolean }>('screencast::start', { session_id: session, viewer_id: viewer }),
  unwatch: (session: string, viewer: string) =>
    call<{ ok: boolean }>('screencast::stop', { session_id: session, viewer_id: viewer }),
  frame: (session: string, since?: number) =>
    call<unknown>(
      'frame',
      since === undefined ? { session_id: session } : { session_id: session, since_frame: since },
    ).then(pictureOf),
  take: (session: string, token?: string) =>
    call<Lease>('control::take', token ? { session_id: session, token } : { session_id: session }),
  release: (session: string, token: string) =>
    call<{ ok: boolean }>('control::release', { session_id: session, token }),
  act: (session: string, token: string, action: JsonObject) =>
    call<ActDone>('act', { session_id: session, control_token: token, ...action }),
  run: (session: string, app: string, goal: string, inputs: Record<string, string>) =>
    call<RunResult>(
      'run',
      { session_id: session, app_name: app, goal, inputs, timeout_ms: RUN_BUDGET_MS },
      RUN_BUDGET_MS + 25_000,
    ),
}

// ── Reading what the worker says ────────────────────────────────────────────

const str = (v: unknown): string => (typeof v === 'string' ? v : '')
const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0)
const record = (v: unknown): Record<string, unknown> =>
  v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : {}

function supportOf(v: unknown): Support {
  const s = record(v)
  // An older worker does not say: it takes coordinates.
  const out: Support = { supported: s.supported !== false }
  if (typeof s.reason === 'string') out.reason = s.reason
  return out
}

/** The worker's sessions as the app trusts them: a bad entry is skipped, a repeated id keeps its last one. */
export function desktopsOf(raw: unknown): Desktop[] {
  if (!Array.isArray(raw)) return []
  const byId = new Map<string, Desktop>()
  for (const entry of raw) {
    const e = record(entry)
    const id = str(e.session_id)
    if (!id) continue
    const screen = record(e.screen)
    byId.delete(id)
    byId.set(id, {
      id,
      endpoint: str(e.endpoint),
      os: str(e.os),
      width: num(screen.width),
      height: num(screen.height),
      startedAt: num(e.created_ms),
      usedAt: num(e.last_used_ms),
      coordinates: supportOf(e.coordinates),
      semantic: { ...supportOf(e.semantic), supported: record(e.semantic).supported === true },
      controlled: e.controlled === true,
      resizable: e.resizable === true,
    })
  }
  return [...byId.values()]
}

/** The picture a `computer::frame` answer carries, as an Image takes it; null when there is none (or nothing new). */
export function pictureOf(raw: unknown): Picture | null {
  const f = record(raw)
  const data = str(f.frame)
  const mime = str(f.mime)
  if (!data || !/^image\/(png|jpeg|webp)$/.test(mime)) return null
  return { src: `data:${mime};base64,${data}`, seq: num(f.frame_seq) }
}

/** Observes `functionId`. A failed observer is reported once and left disposed. */
export function listen<P>(
  functionId: string,
  source: ObserveSource,
  handler: (payload: P) => void,
): Unsubscribe & { ready: Promise<boolean> } {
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

export type { JsonObject, JsonValue }
