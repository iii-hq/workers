/**
 * What the pages and the widgets share: one reading of the queues, asked for
 * again every few seconds while something of it is on screen, and the
 * messages that gave up, read when their number changes. One VM runs them
 * all, so a Home with three widgets asks once.
 */

import {
  type Accessor,
  batch,
  createContext,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  type Hue,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { type Letter, type Overview, type Queue, readLetters, readLine, readOverview } from './model/api'
import { type Reading, readTogether, titleText } from './model/letters'
import { queueHues, readTotals, sinceBase, type Totals, totalsOf } from './model/pace'
import { type Clock, MINUTE, SECOND, UTC } from './model/time'

export const FN = {
  overview: 'queue::overview',
  dead: 'queue::dead',
  waiting: 'queue::waiting',
  redrive: 'queue::redrive',
  redriveMessage: 'queue::redrive-message',
  replace: 'queue::replace',
  discard: 'queue::discard',
  publish: 'queue::publish',
  define: 'queue::define',
} as const

/** Whether the calling view is on screen: not under another page. Widgets always are. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
export const useOnScreen = (): Accessor<boolean> => useContext(OnScreen)
const [pages, setPages] = createSignal<readonly symbol[]>([])

/** In a page: whether it is the one on top. */
export function usePlace(): Accessor<boolean> {
  const me = Symbol()
  setPages((all) => [...all, me])
  onCleanup(() => setPages((all) => all.filter((page) => page !== me)))
  return () => pages()[pages().length - 1] === me
}

const [overview, setOverview] = createSignal<Overview | null>(null)
const [loadError, setLoadError] = createSignal('')
const [now, setNow] = createSignal(Date.now())

export { loadError, now, overview }

export const clock = (): Clock => overview()?.clock ?? UTC
export const queues = (): Queue[] => overview()?.queues ?? []
export const queueOf = (name: string | null | undefined): Queue | undefined => queues().find((q) => q.name === name)
export const why = (e: unknown): string => {
  const said = e instanceof Error ? e.message : String(e)
  return said.length > 200 ? `${said.slice(0, 200)}…` : said
}

const hues = createRoot(() => {
  const names = createMemo(() => queues().map((q) => q.name), [], {
    equals: (a, b) => a.length === b.length && a.every((name, i) => name === b[i]),
  })
  return createMemo(() => queueHues(names()))
})
export const hueOfQueue = (name: string): Hue => hues().get(name) ?? 'blue'

// ── What gave up ────────────────────────────────────────────────────────────

/** A page of dead letters, and the most this app reads of one queue. */
const PAGE = 100
export const MOST = 300
/** A transport that does not count its dead letters is asked for them again after this. */
const UNCOUNTED = 30 * SECOND

export interface Dead {
  letters: readonly Letter[]
  /** All there are; more than `letters` past `MOST`. */
  total: number
  error: string
  /** The counts this was read at. */
  mark: string
}

const NONE: readonly Letter[] = []
const [deads, setDeads] = createSignal<ReadonlyMap<string, Dead>>(new Map())
/** The messages on their way out: put back or thrown away, and not to be seen meanwhile. */
const [gone, setGone] = createSignal<ReadonlySet<string>>(new Set())
const key = (queue: string, id: string) => `${queue}\n${id}`

const put = <V>(all: ReadonlyMap<string, V>, name: string, value: V | undefined): Map<string, V> => {
  const next = new Map(all)
  if (value === undefined) next.delete(name)
  else next.set(name, value)
  return next
}

export function hide(queue: string, ids: readonly string[], hidden: boolean): void {
  setGone((all) => {
    const next = new Set(all)
    for (const id of ids) hidden ? next.add(key(queue, id)) : next.delete(key(queue, id))
    return next
  })
}

/** The dead letters of a queue that are read, less the ones on their way out. Oldest first. */
const lettersMemo = new WeakMap<Dead, { gone: ReadonlySet<string>; letters: readonly Letter[] }>()
export function lettersOf(queue: string): readonly Letter[] {
  const dead = deads().get(queue)
  if (!dead) return NONE
  const out = gone()
  const known = lettersMemo.get(dead)
  if (known?.gone === out) return known.letters
  const left = dead.letters.filter((l) => !out.has(key(queue, l.id)))
  // The same array while nothing of it left: what is computed from it holds.
  const letters = left.length === known?.letters.length ? known.letters : left
  lettersMemo.set(dead, { gone: out, letters })
  return letters
}

const kindsKnown = new Map<string, string[]>()
/** Read together, each kind in the colour it had the first time: the counts change as they leave. */
export function readFor(queue: string, letters: readonly Letter[]): Reading {
  const known = kindsKnown.get(queue) ?? []
  const reading = readTogether(letters, known)
  kindsKnown.set(queue, [...new Set([...known, ...reading.kinds.map((k) => k.value)])])
  return reading
}

const readings = new WeakMap<readonly Letter[], Reading>()
/** What a queue's dead letters have in common, computed once for all who ask. */
export function readingOf(queue: string): Reading {
  const letters = lettersOf(queue)
  let reading = readings.get(letters)
  if (!reading) {
    reading = readFor(queue, letters)
    readings.set(letters, reading)
  }
  return reading
}

/** How many gave up and are still there. */
export function deadCount(q: Queue): number {
  const dead = deads().get(q.name)
  // All of them were read: that reading is the count, and the one of the queue follows.
  if (dead && !dead.error && !cut(dead)) return lettersOf(q.name).length
  const total = q.dead ?? dead?.total ?? 0
  return Math.max(0, total - ((dead?.letters.length ?? 0) - lettersOf(q.name).length))
}
const cut = (dead: Dead): boolean => dead.letters.length >= MOST
/** Whether there are more than this app reads. */
export function isPart(q: Queue): boolean {
  const dead = deads().get(q.name)
  return !!dead && cut(dead) && !allRead(q)
}
export const deadOf = (queue: string): Dead | undefined => deads().get(queue)
/** Whether every one that gave up was read. */
export const allRead = (q: Queue): boolean => lettersOf(q.name).length >= deadCount(q)

const reading = new Map<string, Promise<void>>()

/** Reads what gave up in `queue`, once at a time; asked again meanwhile, it reads once more after. */
export function loadDead(queue: string, mark = untrack(() => markOf(queueOf(queue)))): Promise<void> {
  const running = reading.get(queue)
  if (running) return running
  const mine = readDead(queue, mark).finally(() => reading.delete(queue))
  reading.set(queue, mine)
  return mine
}

/** After something was done to messages: reads what is there now, and hides nothing that is. */
export async function reread(queue: string, ids: readonly string[]): Promise<void> {
  await load()
  // One that already runs may have begun before.
  await reading.get(queue)
  await loadDead(queue)
  hide(queue, ids, false)
}

async function readDead(queue: string, mark: string): Promise<void> {
  try {
    const letters: Letter[] = []
    for (let offset = 0; offset < MOST; offset += PAGE) {
      const page = readLetters(await iii.call(FN.dead, { topic: queue, offset, limit: PAGE }, { timeoutMs: 15_000 }))
      letters.push(...page)
      if (page.length < PAGE) break
    }
    letters.sort((a, b) => (a.sentAt ?? 0) - (b.sentAt ?? 0))
    const total = Math.max(untrack(() => queueOf(queue)?.dead) ?? 0, letters.length)
    const there = new Set(letters.map((l) => key(queue, l.id)))
    batch(() => {
      setDeads((all) =>
        put(all, queue, { letters, total: letters.length < MOST ? letters.length : total, error: '', mark }),
      )
      // One that left is not hidden any more: it can give up again.
      setGone((all) => {
        const left = [...all].filter((k) => !k.startsWith(`${queue}\n`) || there.has(k))
        return left.length === all.size ? all : new Set(left)
      })
    })
  } catch (e) {
    setDeads((all) => {
      const before = all.get(queue)
      return put(all, queue, { letters: before?.letters ?? NONE, total: before?.total ?? 0, error: why(e), mark })
    })
  }
}

const markOf = (q: Queue | undefined): string =>
  q?.dead == null ? `every ${Math.floor(Date.now() / UNCOUNTED)}` : `${q.dead} ${q.failed}`

/** Reads again the dead letters of the queues whose counts changed. */
function followDead(o: Overview): void {
  if (!o.can.dead) return
  const known = untrack(deads)
  for (const q of o.queues) {
    const mark = markOf(q)
    if (q.dead === 0) {
      if (known.has(q.name)) setDeads((all) => put(all, q.name, undefined))
    } else if (known.get(q.name)?.mark !== mark) void loadDead(q.name, mark)
  }
}

// ── Since the last visit ────────────────────────────────────────────────────

const VISITS = 'visits'
/** Away for so long, it is another visit. */
const AWAY = 30 * MINUTE
/** The totals when the last visit ended. */
const [base, setBase] = createSignal<Totals | null>(null)

export { base }

let last: Totals | null = null
let kept = 0
let visits: Promise<void> | null = null

function readVisits(): Promise<void> {
  visits ??= iii.storage.get<JsonObject>(VISITS).then(
    (stored) => {
      const [then, before] = [readTotals(stored?.last), readTotals(stored?.base)]
      setBase(then && Date.now() - then.at > AWAY ? then : before)
    },
    () => undefined,
  )
  return visits
}

function keepVisit(o: Overview, at: number): void {
  if (last && at - last.at > AWAY) setBase(last)
  last = totalsOf(o.queues, at)
  // The first time there is no last visit: this one begins the count.
  if (!untrack(base)) setBase(last)
  if (at - kept < MINUTE) return
  kept = at
  void iii.storage.set(VISITS, { base: untrack(base), last } as unknown as JsonObject).catch(() => undefined)
}

/** Everything done and given up since the last visit; null when it began just now. */
export function sinceLastVisit(): { since: number; done: number; gaveUp: number } | null {
  const from = base()
  if (!from || now() - from.at < MINUTE) return null
  const all = queues().flatMap((q) => sinceBase(q, from) ?? [])
  if (!all.length) return null
  return {
    since: from.at,
    done: all.reduce((n, s) => n + s.done, 0),
    gaveUp: all.reduce((n, s) => n + s.gaveUp, 0),
  }
}

// ── Trying one ──────────────────────────────────────────────────────────────

/** One put back alone, to see whether it works now. */
export interface Trial {
  id: string
  name: string
  state: 'line' | 'running' | 'again' | 'done' | 'failed' | 'gone'
  /** The worker said it went. */
  sent: boolean
  at: number
  /** Known to be done after so long, at most. */
  took: number | null
  /** When it is tried again. */
  nextAt: number | null
}

const [trials, setTrials] = createSignal<ReadonlyMap<string, Trial>>(new Map())
export const trialOf = (queue: string): Trial | undefined => trials().get(queue)
export const setTrial = (queue: string, trial: Trial | undefined): void => {
  setTrials((all) => put(all, queue, trial))
}
const unsettled = (t: Trial) => t.state === 'line' || t.state === 'running' || t.state === 'again'

/** Looks where the message of a trial is. */
async function followTrial(queue: string, trial: Trial): Promise<void> {
  const can = untrack(overview)?.can
  const asked = Date.now()
  const set = (next: Partial<Trial>) => {
    if (untrack(() => trialOf(queue))?.id === trial.id) setTrial(queue, { ...trial, nextAt: null, ...next })
  }
  if (can?.waiting) {
    const line = readLine(await iii.call(FN.waiting, { queue, limit: 200 }, { timeoutMs: 10_000 }))
    if (line.running.includes(trial.id)) return set({ state: 'running' })
    const waits = line.messages.find((m) => m.id === trial.id)
    if (waits) return set(waits.tries > 0 ? { state: 'again', nextAt: waits.nextAt } : { state: 'line' })
    // Not among the ones it told of: it may be further back.
    if (line.waiting > line.messages.length) return
  }
  await reading.get(queue)
  await loadDead(queue)
  const dead = untrack(() => deadOf(queue))
  if (dead?.error) return
  if (dead?.letters.some((l) => l.id === trial.id)) {
    hide(queue, [trial.id], false)
    return set({ state: 'failed' })
  }
  // Where nothing tells what runs, not being among the dead says little.
  set(can?.waiting ? { state: 'done', took: asked - trial.at } : { state: 'gone' })
}

let looking = false
async function followTrials(): Promise<void> {
  if (looking) return
  looking = true
  try {
    for (const [queue, trial] of untrack(trials)) {
      if (trial.sent && unsettled(trial)) await followTrial(queue, trial).catch(() => undefined)
    }
  } finally {
    looking = false
  }
}

/** Begins to follow a message that was just put back. */
export function beginTrial(queue: string, letter: Letter): Trial {
  const name = untrack(() => titleText(letter, readingOf(queue)))
  const trial: Trial = { id: letter.id, name, state: 'line', sent: false, at: Date.now(), took: null, nextAt: null }
  setTrial(queue, trial)
  return trial
}

/** The worker took it: from now on it is looked for. */
export function sentTrial(queue: string, trial: Trial): void {
  setTrial(queue, { ...trial, sent: true })
  void followTrials()
}

// ── Reading ─────────────────────────────────────────────────────────────────

const PIN = 'pin'
/** The queue this device keeps on top of the others. */
const [pinned, setPinned] = createSignal<string | null>(null)

export { pinned }
export function pin(name: string | null): void {
  setPinned(name)
  void (name ? iii.storage.set(PIN, name) : iii.storage.remove(PIN)).catch(() => undefined)
}
let pinRead = false

let generation = 0

export async function load(): Promise<void> {
  const mine = ++generation
  try {
    const [raw] = await Promise.all([
      iii.call(FN.overview, { time_zone: iii.env.timeZone }, { timeoutMs: 15_000 }),
      readVisits(),
    ])
    if (mine !== generation) return
    const answer = readOverview(raw)
    batch(() => {
      const at = Date.now()
      setNow(at)
      setOverview(answer)
      setLoadError('')
      keepVisit(answer, at)
      followDead(answer)
    })
  } catch (e) {
    if (mine === generation) setLoadError(why(e))
  }
}

const EVERY = 5 * SECOND
/** While one is tried, someone is waiting for it. */
const SOON = 700

function follow(): () => void {
  if (!pinRead) {
    pinRead = true
    iii.storage.get<string>(PIN).then(
      (name) => typeof name === 'string' && setPinned(name),
      () => undefined,
    )
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  let stopped = false
  let next = 0
  const turn = async () => {
    const trying = [...untrack(trials).values()].some(unsettled)
    if (untrack(() => iii.env.online)) {
      if (trying) await followTrials()
      if (Date.now() >= next) {
        await load()
        next = Date.now() + EVERY
      }
    }
    if (!stopped) timer = setTimeout(() => void turn(), [...untrack(trials).values()].some(unsettled) ? SOON : 1000)
  }
  void turn()
  return () => {
    stopped = true
    clearTimeout(timer)
  }
}

let followers = 0
let stop: (() => void) | null = null
/** Runs when the last view leaves the screen: nothing asked for may stay behind. */
const leaving = new Set<() => void>()
/** Resolves when nothing of the app is on screen any more. */
export const away = (): Promise<void> =>
  followers === 0 ? Promise.resolve() : new Promise((resolve) => leaving.add(resolve))

/** In a page or a widget: follow the worker while it is on screen. */
export function useQueues(): void {
  createEffect(() => {
    if (!iii.env.visible) return
    if (followers++ === 0) stop = untrack(follow)
    onCleanup(() => {
      if (--followers > 0) return
      stop?.()
      stop = null
      for (const leave of leaving) leave()
      leaving.clear()
    })
  })
}
