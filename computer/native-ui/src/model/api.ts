/**
 * What the computer worker answers, read field by field: an entry that is
 * not whole is skipped, never thrown on. The wire is in
 * computer/src/functions and computer/src/journal.rs.
 */
import type { HostFile, JsonObject, JsonValue } from '@iii-dev/native-ui'

export const FN = {
  start: 'computer::sessions::start',
  sessions: 'computer::sessions::list',
  stop: 'computer::sessions::stop',
  hold: 'computer::sessions::hold',
  resize: 'computer::resize',
  rename: 'computer::sessions::rename',
  act: 'computer::act',
  run: 'computer::run',
  runStatus: 'computer::run::status',
  runStop: 'computer::run::stop',
  displays: 'computer::displays',
  look: 'computer::look',
  journal: 'computer::journal::list',
  picture: 'computer::journal::picture',
  keep: 'computer::journal::keep',
  onActed: 'computer::on-acted',
  onStarted: 'computer::on-session-started',
  onStopped: 'computer::on-session-stopped',
  onChanged: 'computer::on-session-changed',
  onPointer: 'computer::on-pointer',
} as const

/**
 * The live screen, by the host alone: each new frame with its picture inside,
 * and a viewer that renews its lease.
 */
export const WATCH: JsonObject = {
  frames: { fn: 'computer::on-frame-event', args: { session_id: '$session' } },
  seed: { fn: 'computer::frame', args: { session_id: '$session', since_frame: '$seq' } },
  start: {
    fn: 'computer::screencast::start',
    args: { session_id: '$session', viewer_id: '$viewer', lease_ms: 20_000 },
    renewMs: 6000,
  },
  stop: { fn: 'computer::screencast::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
}

/** Where the pointer is, and not where the finger is. */
export const AT_POINTER = { at_pointer: true } as const

/**
 * The same with what a finger does, for whoever has the wheel: the worker
 * takes it from `holder` only, and clicks only what the picture it was made on
 * showed. A double tap comes as two taps, which the computer hears as a double
 * click. `fits`: the computer takes the shape the picture has here, and takes
 * it again when that changes. `pad`: the picture is a trackpad. The host tells
 * a drag as a scroll, so the worker makes the pointer's way of it, and keeps
 * its place: a tap clicks there.
 */
export const driveWire = (holder: string, { fits = false, pad = false } = {}): JsonObject => {
  const act = (does: JsonObject): JsonObject => ({ session_id: '$session', holder, ...does })
  return {
    ...WATCH,
    input: {
      fn: FN.act,
      tap: act({ action: 'click', seen_frame: '$seq', ...(pad ? AT_POINTER : { x: '$x', y: '$y' }) }),
      scroll: act(
        pad
          ? { action: 'move', pointer_px: ['$dx', '$dy'] }
          : { action: 'scroll', x: '$x', y: '$y', scroll_px: ['$dx', '$dy'], seen_frame: '$seq' },
      ),
      type: act({ action: 'type', text: '$text' }),
      key: act({ action: 'press', keys: ['$key'] }),
    },
    ...(fits
      ? { resize: { fn: FN.resize, args: act({ width: '$w', height: '$h' }), debounceMs: 250, minChangeDp: 8 } }
      : {}),
  }
}

export interface Picture {
  id: string
  /** The screen's size, which the places of an act are in: not the file's. */
  width: number
  height: number
  at: number
}

export interface Conversation {
  id: string
  name: string | null
}

/** One action on a computer. */
export interface Act {
  id: string
  session: string
  /** Which computer it was, for good: a session's id can come back for another. */
  computer: string
  at: number
  action: string
  x: number | null
  y: number | null
  toX: number | null
  toY: number | null
  scrollX: number
  scrollY: number
  keys: string[]
  /** How many characters were typed. Which ones nobody tells. */
  characters: number | null
  target: { role: string; name: string | null } | null
  run: string | null
  app: string | null
  ok: boolean
  /** Whether the screen changed; null: not known. */
  changed: boolean | null
  /** Why it isn't known, when the worker looked. */
  unsure: 'next_act' | 'moving' | null
  settled: boolean
  conversation: Conversation | null
  before: Picture | null
  after: Picture | null
}

/** A computer the journal speaks of, open or not. */
export interface Machine {
  computer: string
  session: string
  name: string | null
  endpoint: string
  os: string
  width: number
  height: number
  openedAt: number
}

export interface Hold {
  since: number
  until: number
  /** This device has it. */
  yours: boolean
}

export interface RunBrief {
  run: string
  app: string
  stage: 'running' | 'asking' | 'ended'
  startedAt: number
  endedAt: number | null
  conversation: Conversation | null
}

/** A computer that is open. */
export interface Session extends Machine {
  /** Its screen can be seen and clicked; why not, when it can't. */
  sees: boolean
  blind: string | null
  /** Its apps can be read by name: what a task needs. */
  reads: boolean
  /** It takes the shape of the screen it is driven from. */
  resizable: boolean
  hold: Hold | null
  run: RunBrief | null
}

export interface Keeps {
  enabled: boolean
  days: number
  pictureDays: number
  pictureMb: number
}

export interface Journal {
  acts: Act[]
  more: boolean
  machines: Machine[]
  keeps: Keeps
  /** The worker's clock as it answered; null from a worker that doesn't say. */
  now: number | null
}

/** The whole of a run, for the person who asked for it. */
export interface Task {
  run: string
  stage: RunBrief['stage']
  status: string | null
  reason: string | null
  app: string
  appName: string | null
  appPid: number | null
  goal: string
  /** The field it needs a text for. */
  asks: string | null
  /** The field hides what is typed in it: its app says so. */
  secret: boolean
  inputKeys: string[]
  answerable: boolean
  startedAt: number
  endedAt: number | null
  conversation: Conversation | null
}

type Raw = { [key: string]: unknown }

const obj = (v: unknown): Raw | null => (v !== null && typeof v === 'object' && !Array.isArray(v) ? (v as Raw) : null)
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
const str = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null)
const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const kept = <T>(items: (T | null)[]): T[] => items.filter((item): item is T => item !== null)

/** Where the pointer of a computer is, in parts of its screen. */
export interface Pointer {
  session: string
  x: number
  y: number
  /** How often it was moved: the greater one is the newer place. */
  moves: number
}

export function readPointer(raw: unknown): Pointer | null {
  const p = obj(raw)
  const session = str(p?.session_id)
  const [x, y, width, height, moves] = [num(p?.x), num(p?.y), num(p?.width), num(p?.height), num(p?.moves)]
  if (!session || x === null || y === null || !width || !height || moves === null) return null
  return { session, x: (x + 0.5) / width, y: (y + 0.5) / height, moves }
}

function readPicture(raw: unknown): Picture | null {
  const p = obj(raw)
  const id = str(p?.id)
  if (!p || !id) return null
  return { id, width: num(p.width) ?? 0, height: num(p.height) ?? 0, at: num(p.timestamp) ?? 0 }
}

function readConversation(raw: unknown): Conversation | null {
  const c = obj(raw)
  const id = str(c?.id)
  return c && id ? { id, name: str(c.name) } : null
}

export function readAct(raw: unknown): Act | null {
  const a = obj(raw)
  const [id, session, computer, at, action] = [
    str(a?.id),
    str(a?.session_id),
    str(a?.computer),
    num(a?.timestamp),
    str(a?.action),
  ]
  if (!a || !id || !session || !computer || at === null || !action) return null
  const target = obj(a.target)
  const role = str(target?.role)
  return {
    id,
    session,
    computer,
    at,
    action,
    x: num(a.x),
    y: num(a.y),
    toX: num(a.to_x),
    toY: num(a.to_y),
    scrollX: num(a.scroll_x) ?? 0,
    scrollY: num(a.scroll_y) ?? 0,
    keys: kept(list(a.keys).map(str)),
    characters: num(a.characters),
    target: target && role ? { role, name: str(target.name) } : null,
    run: str(a.run),
    app: str(a.app),
    ok: a.ok !== false,
    changed: typeof a.changed === 'boolean' ? a.changed : null,
    unsure: a.unsure === 'next_act' || a.unsure === 'moving' ? a.unsure : null,
    settled: a.settled !== false,
    conversation: readConversation(a.conversation),
    before: readPicture(a.before),
    after: readPicture(a.after),
  }
}

function readMachine(raw: unknown): Machine | null {
  const m = obj(raw)
  const screen = obj(m?.screen)
  const [computer, session] = [str(m?.computer), str(m?.session_id)]
  if (!m || !session) return null
  return {
    // A worker that does not say which computer it is has one per session.
    computer: computer ?? session,
    session,
    name: str(m.name),
    endpoint: str(m.endpoint) ?? '',
    os: str(m.os) ?? '',
    width: num(m.width) ?? num(screen?.width) ?? 0,
    height: num(m.height) ?? num(screen?.height) ?? 0,
    openedAt: num(m.created_ms) ?? 0,
  }
}

const STAGES = ['running', 'asking', 'ended'] as const
const stageOf = (raw: unknown): RunBrief['stage'] => STAGES.find((s) => s === raw) ?? 'ended'

function readRun(raw: unknown): RunBrief | null {
  const r = obj(raw)
  const run = str(r?.run)
  if (!r || !run) return null
  return {
    run,
    app: str(r.app) ?? '',
    stage: stageOf(r.stage),
    startedAt: num(r.started_ms) ?? 0,
    endedAt: num(r.ended_ms),
    conversation: readConversation(r.conversation),
  }
}

function readSession(raw: unknown): Session | null {
  const machine = readMachine(raw)
  const s = obj(raw)
  if (!machine || !s) return null
  const [coordinates, semantic, hold] = [obj(s.coordinates), obj(s.semantic), obj(s.hold)]
  const until = num(hold?.until_ms)
  return {
    ...machine,
    sees: coordinates?.supported !== false,
    blind: str(coordinates?.reason),
    reads: semantic?.supported === true,
    resizable: s.resizable === true,
    hold: hold && until !== null ? { since: num(hold.since_ms) ?? 0, until, yours: hold.yours === true } : null,
    run: readRun(s.run),
  }
}

export const readSessions = (raw: unknown): Session[] => kept(list(obj(raw)?.sessions).map(readSession))

/** The worker's clock, in any answer that has it. */
export const readNow = (raw: unknown): number | null => num(obj(raw)?.now_ms)

export function readKeeps(raw: unknown): Keeps {
  const k = obj(raw)
  return {
    enabled: k?.enabled !== false,
    days: num(k?.days) ?? 0,
    pictureDays: num(k?.picture_days) ?? 0,
    pictureMb: num(k?.picture_mb) ?? 0,
  }
}

export function readJournal(raw: unknown): Journal {
  const j = obj(raw)
  return {
    acts: kept(list(j?.acts).map(readAct)),
    more: j?.more === true,
    machines: kept(list(j?.computers).map(readMachine)),
    keeps: readKeeps(j?.keeps),
    now: num(j?.now_ms),
  }
}

export function readTask(raw: unknown): Task | null {
  const r = obj(obj(raw)?.run)
  const brief = readRun(r)
  if (!r || !brief) return null
  return {
    ...brief,
    status: str(r.status),
    reason: str(r.reason),
    appName: str(r.app_name),
    appPid: num(r.app_pid),
    goal: str(r.goal) ?? '',
    asks: str(r.asks),
    secret: r.asks_secret === true,
    inputKeys: kept(list(r.input_keys).map(str)),
    answerable: r.answerable === true,
  }
}

export const readLook = (raw: unknown): Picture | null => readPicture(obj(raw)?.picture)

/**
 * A picture's bytes, for the host to fetch: they never pass through here.
 * `kept`: it is on the worker's disk for days, so the device may hold it too;
 * any other goes with the node that shows it.
 */
export const fileOf = (picture: Picture, onDisk: boolean): HostFile => ({
  fn: FN.picture,
  payload: { id: picture.id },
  ...(onDisk ? { key: picture.id } : {}),
})

/**
 * What a failure says, out of what it is wrapped in: a function that was called
 * by another one can answer with JSON inside of JSON.
 */
function plain(message: string): string {
  const text = message.replace(/^(handler error|remote error)[^:]*: */i, '').trim()
  const from = text.indexOf('{')
  if (from < 0) return text
  try {
    const { message, error } = JSON.parse(text.slice(from, text.lastIndexOf('}') + 1)) as Raw
    const inner = str(message) ?? str(error) ?? str(obj(error)?.message)
    return inner ? plain(inner) : text
  } catch {
    // It only looked like it.
    return text
  }
}

/** Why a call failed, in one line a person can read. */
export function why(e: unknown): string {
  const { code, message } = (e ?? {}) as { code?: JsonValue; message?: JsonValue }
  if (code === 'function_not_found') return 'The computer worker here is too old for this. Update it.'
  if (code === 'timeout') return 'It didn’t answer in time.'
  const said = typeof message === 'string' ? plain(message) : ''
  // A driver can say a page of it: the start says why.
  return (said.length > 300 ? `${said.slice(0, 300)}…` : said) || 'It didn’t say why.'
}
