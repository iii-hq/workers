/**
 * What the pages and the widgets share: one reading of the schedules, kept
 * current by the worker's two events while something of the app is on
 * screen. One VM runs them all, so a Home with three widgets asks once.
 *
 * Nothing here ticks every second: the host draws what moves. `now` changes
 * when a fire passes, at midnight, and when the app comes back.
 */

import {
  type Accessor,
  createContext,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import {
  type Listing,
  type Run,
  type RunEvent,
  type Runs,
  readFires,
  readListing,
  readRunEvent,
  readRuns,
  type Schedule,
  type Window,
} from './model/api'
import { isSpent, nextOf, skipOf, withHeard, withMark, withReason, withRun } from './model/fires'
import { huesOf, type Kept, readKept } from './model/hues'
import { withRunIn } from './model/runs'
import { type Clock, HOUR, MINUTE, midnight, SECOND, UTC } from './model/time'
import { isDense, isUntold, why } from './model/words'

export const FN = {
  list: 'cron::schedules::list',
  get: 'cron::schedules::get',
  fires: 'cron::schedules::fires',
  preview: 'cron::schedules::preview',
  create: 'cron::schedules::create',
  update: 'cron::schedules::update',
  pause: 'cron::schedules::pause',
  resume: 'cron::schedules::resume',
  skip: 'cron::schedules::skip',
  remove: 'cron::schedules::delete',
  run: 'cron::schedules::run',
  runs: 'cron::runs::list',
  agents: 'cron::schedules::agents',
  onRun: 'cron::on-run',
  onChanged: 'cron::on-schedule-changed',
} as const

/** Whether the calling view is on screen: not under another page. Widgets always are. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
/** The pages open now, the one on top last. */
const [pages, setPages] = createSignal<readonly symbol[]>([])

/** In a page: whether it is the one on top. */
export function usePlace(): Accessor<boolean> {
  const me = Symbol()
  setPages((all) => [...all, me])
  onCleanup(() => setPages((all) => all.filter((page) => page !== me)))
  return () => pages()[pages().length - 1] === me
}

const [listing, setListing] = createSignal<Listing | null>(null)
const [loadError, setLoadError] = createSignal('')
const [now, setNow] = createSignal(Date.now())
/** Goes up when the schedules changed: the windows are read again. */
const [version, setVersion] = createSignal(0)

export { listing, loadError, now }

// ── Colors ──────────────────────────────────────────────────────────────────

const HUES = 'hues'
const [keptHues, setKeptHues] = createSignal<Kept>({})
let huesRead: Promise<void> | null = null
/** The colors this device gave before: read before the first listing is shown, so none changes. */
function readHues(): Promise<void> {
  huesRead ??= iii.storage.get(HUES).then(
    (stored) => {
      setKeptHues(readKept(stored))
    },
    () => undefined,
  )
  return huesRead
}
const sameHues = (a: Kept, b: Kept) =>
  Object.keys(a).length === Object.keys(b).length && Object.entries(a).every(([k, v]) => b[k] === v)

export const hues = createRoot(() => {
  const both = createMemo(() => huesOf(listing()?.schedules ?? [], keptHues()))
  createEffect(() => {
    const { kept } = both()
    if (!untrack(listing) || sameHues(kept, untrack(keptHues))) return
    setKeptHues(kept)
    void iii.storage.set(HUES, kept as JsonObject).catch(() => undefined)
  })
  return () => both().hues
})
/** The person's clock, as the worker sent it; UTC before it answers. */
export const clock = (): Clock => listing()?.clock ?? UTC
export const schedule = (id: string | null | undefined): Schedule | undefined =>
  listing()?.schedules.find((s) => s.id === id)
/** Whether a schedule can be saved and changed now. */
export const canSave = (): boolean => iii.env.online && listing()?.store === 'ready'

/** Who wants to hear of a run: the open windows and lists of runs. */
const runHandlers = new Set<(event: RunEvent) => void>()

// ── Reading ─────────────────────────────────────────────────────────────────

/** The person's timezone as the worker knows it: UTC after it refused the device's. */
let refusedZone = ''
export const viewerZone = (): string => (iii.env.timeZone === refusedZone ? 'UTC' : iii.env.timeZone)

/** Calls a read with the person's timezone; a name this engine does not know is read in UTC, and the app says so. */
export async function read(fn: string, payload: JsonObject): Promise<unknown> {
  const zone = viewerZone()
  try {
    return await iii.call(fn, { ...payload, viewer_timezone: zone }, { timeoutMs: 15_000 })
  } catch (e) {
    if (zone === 'UTC' || !/INVALID_TIMEZONE/.test(`${(e as { code?: string }).code} ${(e as Error).message}`)) throw e
    // The refusal may be about a timezone of the payload's own: then it comes again.
    const answer = await iii.call(fn, { ...payload, viewer_timezone: 'UTC' }, { timeoutMs: 15_000 })
    refusedZone = zone
    return answer
  }
}

// Bumped on each read, so an older answer never overwrites a newer one.
let generation = 0
/** The events since the listing was asked for, until it comes: it may be from before them. */
let heard: RunEvent[] | null = null

export async function load(): Promise<void> {
  const mine = ++generation
  heard = []
  try {
    const [raw] = await Promise.all([read(FN.list, {}), readHues()])
    const answer = readListing(raw)
    if (mine !== generation) return
    setNow(Date.now())
    setListing(withHeard(answer, heard ?? []))
    heard = null
    setVersion((v) => v + 1)
    setLoadError('')
  } catch (e) {
    if (mine !== generation) return
    heard = null
    setLoadError(why(e))
  }
}

// ── Runs asked for by hand ──────────────────────────────────────────────────

/** Per schedule, the run asked for here and not ended yet (null: its answer is not back). */
const [asked, setAsked] = createSignal<ReadonlyMap<string, string | null>>(new Map())
/** The runs that ended while the answer of one asked for was not back: it may be one of them. */
const early = new Map<string, Set<string>>()

/** Whether a run of `id` was asked for here and has not ended: one tap is one run, also from a widget. */
export const isStarting = (id: string): boolean => asked().has(id)

/** Takes the turn of `id`; false when a run asked for is still going. */
export function askRun(id: string): boolean {
  if (untrack(asked).has(id)) return false
  early.set(id, new Set())
  setAsked((all) => new Map(all).set(id, null))
  return true
}

/** The run that was asked for started as `run`, or null: it did not, and the turn is free. */
export function ranAsked(id: string, run: string | null, timeoutMs: number): void {
  const ended = run === null || early.get(id)?.has(run)
  early.delete(id)
  if (ended) return void setAsked((all) => drop(all, id))
  setAsked((all) => new Map(all).set(id, run))
  // An end that is never heard frees it when the run would have timed out.
  setTimeout(() => untrack(asked).get(id) === run && setAsked((all) => drop(all, id)), timeoutMs + 30 * SECOND)
}

const drop = (all: ReadonlyMap<string, string | null>, id: string) => {
  const next = new Map(all)
  next.delete(id)
  return next
}

function onRun(payload: unknown): void {
  const event = readRunEvent(payload)
  if (!event) return
  if (event.run.status !== 'running') {
    early.get(event.scheduleId)?.add(event.run.id)
    if (untrack(asked).get(event.scheduleId) === event.run.id) setAsked((all) => drop(all, event.scheduleId))
  }
  heard?.push(event)
  for (const r of reading.values()) {
    if (r.window) r.window = withMark(r.window, event)
    else r.heard.push(event)
  }
  const current = untrack(listing)
  if (!current) return
  setListing({ ...current, schedules: current.schedules.map((s) => withRun(s, event)) })
  for (const handler of [...runHandlers]) handler(event)
}

/** Follows the worker until the returned function is called. Observe first, then read: nothing falls between. */
function follow(): () => void {
  return createRoot((dispose) => {
    let soon: ReturnType<typeof setTimeout> | undefined
    const changed = iii.on(FN.onChanged, {}, () => {
      // Several changes come together when a worker connects: one reading for all.
      clearTimeout(soon)
      soon = setTimeout(() => void load(), 120)
    })
    const ran = iii.on(FN.onRun, {}, onRun)
    onCleanup(() => {
      clearTimeout(soon)
      changed()
      ran()
    })
    // A worker without the events still answers: it is read once.
    void Promise.allSettled([changed.ready, ran.ready]).then(() => load())

    let wasOnline = iii.env.online
    createEffect(() => {
      const online = iii.env.online
      if (online && !wasOnline) void load()
      wasOnline = online
    })

    /** Whether only the worker knows when one of them fires next: it is no plain interval, and its time came. */
    const spent = createMemo(
      () => listing()?.schedules.some((s) => !isDense(s) && isSpent(s, undefined, now())) ?? false,
    )
    // How often it was asked in a row and did not know yet: its clock is behind this device's.
    let asks = 0
    // Until when what is on screen holds. A run that comes or goes seldom changes it, and then nothing waits anew.
    const until = createMemo(() => {
      const l = listing()
      const from = now()
      if (!l) return null
      let first = midnight(l.clock, from, 1)
      for (const s of l.schedules) {
        // Its runs are told by the hour.
        if (isDense(s)) first = Math.min(first, (Math.floor(from / HOUR) + 1) * HOUR)
        else first = Math.min(first, nextOf(s, undefined, from) ?? first, skipOf(s, from)?.at ?? first)
      }
      return first
    })
    createEffect(() => {
      const at = until()
      const again = spent()
      now()
      if (at === null) return
      if (!again) asks = 0
      // A long wait is cut: the device may have slept.
      const most = again ? Math.min(5 * MINUTE, 2 * SECOND * 2 ** asks) : HOUR
      const timer = setTimeout(
        () => {
          if (again) asks++
          setNow(Date.now())
          if (untrack(spent)) void load()
        },
        // A little after, so the fire is past.
        Math.min(most, Math.max(SECOND, at - Date.now() + 20)),
      )
      onCleanup(() => clearTimeout(timer))
    })
    return dispose
  })
}

let followers = 0
let stop: (() => void) | null = null

/** In a page or a widget: follow the worker while it is on screen. */
export function useCron(): void {
  createEffect(() => {
    if (!iii.env.visible) return
    if (followers++ === 0) stop = untrack(follow)
    onCleanup(() => {
      if (--followers > 0) return
      stop?.()
      stop = null
    })
  })
}

// ── Windows of fires ────────────────────────────────────────────────────────

interface Reading {
  version: number
  answer: Promise<void>
  /** What was read, with the runs since; null until then. */
  window: Window | null
  /** The runs since it was asked for, until it comes: it may be from before them. */
  heard: RunEvent[]
}

/** The windows being read or read last, so two views of the same one ask once. */
const reading = new Map<string, Reading>()

function readWindow(from: number, to: number, max: number, v: number): Promise<Window> {
  const key = `${from} ${to} ${max}`
  const known = reading.get(key)
  if (known?.version === v) return known.answer.then(() => known.window as Window)
  for (const [k, r] of reading) if (r.version !== v) reading.delete(k)
  const mine: Reading = {
    version: v,
    answer: read(FN.fires, { from, to, max_per_schedule: max }).then((raw) => {
      mine.window = mine.heard.reduce(withMark, readFires(raw, from, to))
    }),
    window: null,
    heard: [],
  }
  reading.set(key, mine)
  mine.answer.catch(() => reading.delete(key))
  return mine.answer.then(() => mine.window as Window)
}

/** The fires of a range while the calling scope lives, read again when the schedules change, marked as runs happen. */
export function useWindow(
  range: Accessor<{ from: number; to: number } | null>,
  max: number,
): { window: Accessor<Window | null>; error: Accessor<string> } {
  const [window, setWindow] = createSignal<Window | null>(null)
  const [error, setError] = createSignal('')
  const stable = createMemo(range, undefined, { equals: (a, b) => a?.from === b?.from && a?.to === b?.to })
  let mine = 0
  createEffect(() => {
    const r = stable()
    const v = version()
    if (!r || !v) return
    const turn = ++mine
    readWindow(r.from, r.to, max, v).then(
      (w) => {
        if (turn !== mine) return
        setWindow(w)
        setError('')
      },
      (e: unknown) => turn === mine && setError(why(e)),
    )
  })
  const mark = (event: RunEvent) => {
    const w = untrack(window)
    if (w) setWindow(withMark(w, event))
  }
  runHandlers.add(mark)
  onCleanup(() => {
    mine++
    runHandlers.delete(mark)
  })
  return { window, error }
}

// ── Runs ────────────────────────────────────────────────────────────────────

/** Between two reads of why runs went wrong, for a schedule that keeps failing. */
const REST = 10 * SECOND

/** Calls `read` soon after it is asked to: once for all the times it was asked meanwhile, and only on screen. */
function useSoon(read: () => void): () => void {
  const onScreen = useContext(OnScreen)
  const [asked, setAsked] = createSignal(false)
  let last = Number.NEGATIVE_INFINITY
  createEffect(() => {
    if (!asked() || !onScreen()) return
    const timer = setTimeout(
      () => {
        last = Date.now()
        setAsked(false)
        read()
      },
      Math.max(SECOND, last + REST - Date.now()),
    )
    onCleanup(() => clearTimeout(timer))
  })
  return () => setAsked(true)
}

/** A schedule's newest runs while the calling scope lives. */
export function useRuns(
  id: Accessor<string | null>,
  limit: number,
): { runs: Accessor<Runs | null>; error: Accessor<string> } {
  const [runs, setRuns] = createSignal<Runs | null>(null)
  const [error, setError] = createSignal('')
  // A run changes the schedule, not its id: most of what it did comes with its event.
  const stable = createMemo(id)
  const [again, setAgain] = createSignal(0)
  const askAgain = useSoon(() => setAgain((n) => n + 1))
  let mine = 0
  let shown: string | null = null
  /** The events since a question that is not answered yet: the answer may be from before them. */
  let heard: Run[] | null = null
  createEffect(() => {
    const of = stable()
    const v = version()
    again()
    const turn = ++mine
    if (of !== shown) {
      setRuns(null)
      shown = of
    }
    if (!of || !v) return
    heard = []
    iii.call(FN.runs, { id: of, limit }, { timeoutMs: 15_000 }).then(
      (raw) => {
        if (turn !== mine) return
        setRuns((heard ?? []).reduce(withRunIn, readRuns(raw)))
        heard = null
        setError('')
      },
      (e: unknown) => {
        if (turn !== mine) return
        setError(why(e))
        if (untrack(runs)?.runs.some(isUntold)) askAgain()
      },
    )
  })
  const add = (event: RunEvent) => {
    const of = untrack(stable)
    if (event.scheduleId !== of) return
    heard?.push(event.run)
    const current = untrack(runs)
    if (current) setRuns(withRunIn(current, event.run))
    if (event.run.status === 'running') return
    // An event leaves out hourly counts and the reason a check failed.
    const saved = untrack(() => schedule(of))
    const checked = saved?.target?.kind === 'agent' && saved.target.hasCheck
    if ((saved && isDense(saved)) || checked || isUntold(event.run)) askAgain()
  }
  runHandlers.add(add)
  onCleanup(() => {
    mine++
    runHandlers.delete(add)
  })
  return { runs, error }
}

/** In a view that says why the latest runs went wrong: what their events left out, read for all of them at once. */
export function useReasons(): void {
  const untold = createMemo(
    () =>
      listing()?.schedules.some((s) => [s.saved?.last, s.saved?.lastFailed].some((run) => run && isUntold(run))) ??
      false,
  )
  const askWhy = useSoon(() => {
    void read(FN.list, {})
      .then(
        (raw) => {
          const told = new Map(readListing(raw).schedules.map((s) => [s.id, s.saved ?? undefined]))
          setListing((l) => l && { ...l, schedules: l.schedules.map((s) => withReason(s, told.get(s.id))) })
        },
        // The failure is on screen without its reason meanwhile.
        () => undefined,
      )
      // Another one went wrong meanwhile, or it could not be read.
      .then(() => untrack(untold) && askWhy())
  })
  createEffect(() => {
    if (untold()) askWhy()
  })
}

// ── Failures that were opened ───────────────────────────────────────────────

const SEEN = 'seen'
const [seen, setSeen] = createSignal<Readonly<Record<string, number>>>({})

export { seen }

let restored: Promise<void> | null = null
/** What was opened on this device before. Read once. */
export function restore(): Promise<void> {
  restored ??= iii.storage.get(SEEN).then(
    (stored) => {
      if (!stored || typeof stored !== 'object' || Array.isArray(stored)) return
      const read: Record<string, number> = {}
      for (const [id, at] of Object.entries(stored)) if (typeof at === 'number') read[id] = at
      // What was opened while this was being read counts too.
      setSeen((s) => ({ ...read, ...s }))
    },
    () => undefined,
  )
  return restored
}

/** The failures of a schedule up to `at` were looked at. */
export function markSeen(id: string, at: number): void {
  const known = new Set(untrack(listing)?.schedules.map((s) => s.id))
  const before = untrack(seen)
  if ((before[id] ?? 0) >= at) return
  const next = Object.fromEntries([...Object.entries(before).filter(([k]) => known.has(k)), [id, at]])
  setSeen(next)
  void restore()
    .then(() => iii.storage.set(SEEN, untrack(seen)))
    .catch(() => undefined)
}

export function toast(text: string, kind: 'info' | 'success' | 'error' = 'info'): void {
  iii.ui.toast(text, kind)
}
