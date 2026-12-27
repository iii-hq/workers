/**
 * What the pages and the widgets share: one reading of the queues, asked for
 * again every few seconds while something of it is on screen, and the
 * messages that gave up, read when their number changes. One VM runs them
 * all, so a Home with three widgets asks once.
 *
 * The engine keeps what every call answers in its traces, for weeks: what is
 * asked for again and again must not carry what the messages hold. They are
 * read where they are shown, and only the new ones after that.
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
import {
  type From,
  type Letter,
  type NotYet,
  type Overview,
  type Queue,
  readFound,
  readLetters,
  readLine,
  readOverview,
} from './model/api'
import { type Reading, readTogether, sameLetter, timeOf, titleText, weightOf } from './model/letters'
import { queueHues, readTotals, sinceBase, type Totals, totalsOf } from './model/pace'
import { type Clock, MINUTE, SECOND, UTC } from './model/time'

export const FN = {
  overview: 'queue::overview',
  dead: 'queue::dead',
  find: 'queue::find',
  waiting: 'queue::waiting',
  redrive: 'queue::redrive',
  redriveMessages: 'queue::redrive-messages',
  replace: 'queue::replace',
  discardMessages: 'queue::discard-messages',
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

/** How far the worker's clock is ahead of this device's: every time a queue tells is the worker's. */
let ahead = 0
/** The worker's clock now, and at the last reading for what is on the screen. */
export const clockNow = (): number => Date.now() + ahead
const [now, setNow] = createSignal(Date.now())
/** One of the worker's times for a part the device counts by its own clock. */
export const onDevice = (at: number): number => Math.round(at - ahead)

export { loadError, now, overview }

export const clock = (): Clock => overview()?.clock ?? UTC
/** Every queue there is, also the ones inside other workers. */
export const everyQueue = (): Queue[] => overview()?.queues ?? []
export const queueOf = (name: string | null | undefined): Queue | undefined => everyQueue().find((q) => q.name === name)
/** The words of `TookNoneBack` in the worker's `rabbitmq/adapter.rs`: nobody looks at what gave up there for a while. */
const TAKES_NONE_BACK = /takes no messages back into .*nobody looks for (\d+) min/s
export const why = (e: unknown): string => {
  const said = e instanceof Error ? e.message : String(e)
  const minutes = TAKES_NONE_BACK.exec(said)?.[1]
  if (minutes) {
    return `RabbitMQ takes no messages back here, so a look could lose one. The next look is in ${minutes} min. Putting all back still works.`
  }
  return said.length > 200 ? `${said.slice(0, 200)}…` : said
}

/** The broker gives its messages from the first one on, and has no other way to them. */
export const isBroker = (): boolean => overview()?.adapter === 'rabbitmq'
/**
 * Whether these are some of a broker's, and nothing says which: the worker keeps the order of thousands as it looks
 * through them, and of more than that another look has others.
 */
export const anyOnes = (q: Queue | undefined): boolean => isBroker() && (q?.dead ?? 0) > MOST

/** A hue by its place among the queues somebody made; the ones inside other workers don't change those. */
const hues = createRoot(() => {
  const huesOf = (which: (q: Queue) => boolean) => {
    const names = createMemo(() => everyQueue().flatMap((q) => (which(q) ? [q.name] : [])), [], {
      equals: (a, b) => a.length === b.length && a.every((name, i) => name === b[i]),
    })
    return createMemo(() => queueHues(names()))
  }
  return { made: huesOf((q) => !q.keeper), inside: huesOf((q) => !!q.keeper) }
})
export const hueOfQueue = (name: string): Hue => hues.made().get(name) ?? hues.inside().get(name) ?? 'blue'

// ── What gave up ────────────────────────────────────────────────────────────

/**
 * A page of dead letters, and the most this app has of one queue; and about how many bytes it has of all of them,
 * which the ones on the screen share: a script has 64 MiB in all, and small values take ten times their bytes.
 * What one message holds has its own limit, the worker's (`shorten`): this app shows what it gets.
 */
const PAGE = 100
const MOST = 300
const PAGE_BYTES = 500_000
const BYTES = 2_000_000
/** One that failed to answer is asked again after this. */
const AGAIN = 30 * SECOND
const turnNow = (): number => Math.floor(Date.now() / AGAIN)

export interface Dead {
  /** The ones that were read, oldest first. */
  letters: readonly Letter[]
  /** All there are. */
  total: number
  /** There are more than this app reads. */
  more: boolean
  /** With what each one holds: where only their times and reasons show, that is not asked for. */
  whole: boolean
  /** So many were read twice: a worker that dies as it writes one again leaves it in the queue two times. */
  copies: number
  error: string
  /** Nobody can look at them for a while, so none goes back or away by itself: only all of them go back. */
  onlyAll: boolean
  /** The queue's counts these letters stand for. */
  dead: number | null
  failed: number | null
  turn: number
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
  const letters = [dead.letters, known?.letters].find((all) => all?.length === left.length) ?? left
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
  if (!dead) return q.dead ?? 0
  if (dead.error) return Math.max(0, (q.dead ?? dead.total) - hidden(q.name, dead))
  // All of them were read: that reading is the count, and the one of the queue follows.
  return dead.more ? Math.max(0, dead.total - hidden(q.name, dead)) : lettersOf(q.name).length
}
const hidden = (queue: string, dead: Dead): number => dead.letters.length - lettersOf(queue).length
/** Whether there are more than this app reads. */
export function isPart(q: Queue): boolean {
  return !!deads().get(q.name)?.more && !allRead(q)
}
export const deadOf = (queue: string): Dead | undefined => deads().get(queue)
/** Whether every one that gave up was read. */
export const allRead = (q: Queue): boolean => lettersOf(q.name).length >= deadCount(q)
/** Whether all of them can go back, and none by itself: see {@link Dead.onlyAll}. */
export const onlyAll = (q: Queue): boolean => !!deads().get(q.name)?.onlyAll && deadCount(q) > 0
/** Whether what is done to some of them reaches every one there is. */
export const eachHere = (q: Queue): boolean => allRead(q) && !onlyAll(q)
/** Whether anything says how many gave up: on some transports nothing does. */
export const deadKnown = (q: Queue): boolean => q.dead !== null

/**
 * One inside another worker is apart, and in no count, until something in it asks for a person. By the worker's word,
 * not by what is left on the screen: with an Undo there, it stays where it was, and so does what was read of it.
 */
const parted = createRoot(() =>
  createMemo(() => ({
    here: everyQueue().filter((q) => !q.apart),
    apart: everyQueue().filter((q) => q.apart),
  })),
)
/** The queues a person looks after: the ones somebody made, and any that asks for one. */
export const queues = (): Queue[] => parted().here
/** The ones inside other workers that ask for nobody. */
export const insiders = (): Queue[] => parted().apart

/** Which messages these are: a named queue's are read out of their envelope. */
export const fromOf = (queue: string): From => untrack(() => queueOf(queue))

/** One reading of a queue at a time. */
const reading = new Map<string, Promise<void>>()
/** Grows when something is taken out, and when each one was: a reading that began before has it still. */
const takes = new Map<string, number>()
const taken = new Map<string, Map<string, number>>()
const takeOf = (queue: string): number => takes.get(queue) ?? 0

/** How many views on the screen show the messages of a queue: with what is in them, and without. */
const views = new Map<string, { whole: number; bare: number }>()
/** About how many bytes of one queue's messages there is room for now. */
const room = (): number => BYTES / Math.max(1, [...views.values()].filter((v) => v.whole).length)

const wantsWhole = (queue: string): boolean => {
  const all = views.get(queue)
  return !all || all.whole > 0
}

/** Whether a view on the screen has asked for what is in them, and it isn't here yet. */
export const onTheirWay = (queue: string): boolean => (views.get(queue)?.whole ?? 0) > 0 && !deads().has(queue)

/** In a view: it shows the messages that gave up in these queues, `whole`: with what is in them. */
export function useLetters(names: Accessor<readonly string[]>, whole: Accessor<boolean> = () => true): void {
  const onScreen = useOnScreen()
  const mine = createMemo(names, [], { equals: (a, b) => a.length === b.length && a.every((n, i) => n === b[i]) })
  createEffect(() => {
    if (!iii.env.visible || !onScreen()) return
    const [queues, how] = [mine(), whole() ? 'whole' : 'bare'] as const
    const add = (by: number) => {
      for (const queue of queues) {
        const all = views.get(queue) ?? { whole: 0, bare: 0 }
        all[how] += by
        if (all.whole + all.bare) views.set(queue, all)
        else views.delete(queue)
      }
    }
    add(1)
    onCleanup(() => add(-1))
    const o = untrack(overview)
    if (o) untrack(() => followDead(o))
  })
}

function once(queue: string, read: () => Promise<void>): Promise<void> {
  const running = reading.get(queue)
  if (running) return running
  const mine = read()
    .catch((e) => {
      const q = untrack(() => queueOf(queue))
      setDeads((all) => {
        const before = all.get(queue)
        return put(all, queue, {
          letters: before?.letters ?? NONE,
          total: before?.total ?? 0,
          more: before?.more ?? false,
          whole: before?.whole ?? true,
          copies: before?.copies ?? 0,
          error: why(e),
          onlyAll: TAKES_NONE_BACK.test(String(e)),
          dead: q?.dead ?? null,
          failed: q?.failed ?? null,
          turn: turnNow(),
        })
      })
    })
    .finally(() => {
      reading.delete(queue)
      // A view that shows what is in them came meanwhile.
      const d = untrack(deads).get(queue)
      if (d && !d.whole && !d.error && wantsWhole(queue)) void loadDead(queue)
    })
  reading.set(queue, mine)
  return mine
}

/** Reads what gave up in `queue`, from the first. */
export const loadDead = (queue: string): Promise<void> => once(queue, () => readAll(queue))

/** Reads it again, after what may run already: that one may have begun before. */
export async function reread(queue: string): Promise<void> {
  await load()
  await reading.get(queue)
  await loadDead(queue)
}

interface Reach {
  more: boolean
  copies: number
}

/**
 * Reads on after `letters` and the `copies` among them, up to what this app reads. Null when one of them comes
 * again: the list moved. A broker's may have it twice, and that one is left out.
 * A page may be shorter than it was asked for: only an empty one is the end where nothing counts them.
 */
async function readOn(
  queue: string,
  letters: Letter[],
  count: number | null,
  whole: boolean,
  copies = 0,
): Promise<Reach | null> {
  const known = new Set(letters.map((l) => l.id))
  let bytes = whole ? weigh(letters) : 0
  // A broker looks through all that come before a page, each time.
  const most = whole && !untrack(isBroker) ? PAGE : MOST
  while (letters.length < MOST && bytes < room()) {
    const offset = letters.length + copies
    if (count !== null && offset >= count && offset > 0) return { more: false, copies }
    // Without what they hold a page is short, however many are in it.
    const page = await askDead(queue, whole ? bytes : null, { offset, limit: Math.min(most, MOST - letters.length) })
    if (!page.length) return { more: false, copies }
    const fresh: Letter[] = []
    for (const letter of page) {
      if (!known.has(letter.id)) fresh.push(letter)
      else if (untrack(isBroker)) copies++
      else return null
      known.add(letter.id)
    }
    letters.push(...fresh)
    if (whole) bytes += weigh(fresh)
  }
  return { more: count === null || count > letters.length + copies, copies }
}

const weigh = (letters: readonly Letter[]): number => letters.reduce((n, l) => n + weightOf(l), 0)

/** How to ask for what they hold, where there are `held` bytes of them already. */
function asMuch(queue: string, held: number): JsonObject {
  const bytes = Math.round(Math.min(PAGE_BYTES, room() - held))
  // Before it is asked for: both what goes and what comes would be here at once.
  setDeads((all) => withRoom(all, queue, held + bytes))
  return { max_bytes: bytes, shorten: true }
}

/** A page of dead letters with what they hold, where there are `held` bytes of them already; null: without it. */
async function askDead(queue: string, held: number | null, which: JsonObject): Promise<Letter[]> {
  const how: JsonObject = held === null ? { payloads: false } : asMuch(queue, held)
  const raw = await iii.call(FN.dead, { topic: queue, ...which, ...how }, { timeoutMs: 15_000 })
  return readLetters(raw, fromOf(queue))
}

/** The worker looks so long for some by their ids: on a broker, where many gave up, that may not be enough. */
export const LOOK = 10 * SECOND
/** And so long when the person wants it to look further: it begins at the first one again. */
export const further = (ms: number): number => Math.min(3 * ms, 100 * SECOND)
export const lookFor = (ms: number): JsonObject => (ms > LOOK ? { max_ms: ms } : {})

/** The dead letters with these ids, wherever they are in the list. */
export async function find(queue: string, ids: readonly string[], how: JsonObject, ms = LOOK) {
  const asked = { topic: queue, message_ids: [...ids], ...how, ...lookFor(ms) }
  return readFound(await iii.call(FN.find, asked, { timeoutMs: ms + 5 * SECOND }), fromOf(queue))
}

interface Read extends Reach {
  letters: Letter[]
  /** The list moved under the reading. */
  moved: boolean
}

/**
 * Which ones are there, and then what the new ones hold. The messages that are known are neither sent, nor kept
 * in the engine's traces, nor read again.
 */
async function readAgain(queue: string, known: readonly Letter[], count: number | null): Promise<Read> {
  const list: Letter[] = []
  const read = await readOn(queue, list, count, false)
  const here = new Map(known.map((l) => [l.id, l]))
  const found = new Map<string, Letter>()
  for (const l of list) {
    const before = here.get(l.id)
    if (before && sameLetter(before, l)) found.set(l.id, before)
  }
  let bytes = weigh([...found.values()])
  let unread = list.filter((l) => !found.has(l.id)).map((l) => l.id)
  let short = false
  while (unread.length && bytes < room()) {
    const { letters, notYet } = await find(queue, unread, asMuch(queue, bytes))
    short = !!notYet
    for (const letter of letters) found.set(letter.id, letter)
    bytes += weigh(letters)
    unread = unread.filter((id) => !found.has(id))
    // The others left meanwhile, or were not found in time.
    if (!letters.length || short) break
  }
  // Without room for one of them, the list ends before it: these are always the first ones.
  const end = bytes < room() ? list.length : list.findIndex((l) => !found.has(l.id))
  const first = end < 0 ? list : list.slice(0, end)
  return {
    letters: first.flatMap((l) => found.get(l.id) ?? []),
    more: (read?.more ?? true) || first.length < list.length || short,
    copies: read?.copies ?? 0,
    moved: !read,
  }
}

async function readAll(queue: string): Promise<void> {
  for (let round = 0; ; round++) {
    const take = takeOf(queue)
    const q = untrack(() => queueOf(queue))
    const whole = wantsWhole(queue)
    const before = untrack(deads).get(queue)
    let read: Read
    const known = before?.whole ? before.letters : NONE
    // Where another look can have others, the known ones may be far back: they are not looked for one by one.
    if (whole && known.length && !untrack(() => anyOnes(q))) {
      read = await readAgain(queue, known, q?.dead ?? null)
    } else {
      const letters: Letter[] = []
      const end = await readOn(queue, letters, q?.dead ?? null, whole)
      read = { letters, more: end?.more ?? true, copies: end?.copies ?? 0, moved: !end }
    }
    // It moved under the reading: once more, and then what was read is what there is.
    if ((takeOf(queue) !== take || read.moved) && round < 2) continue
    return keep(queue, read.letters, read, whole, q, take)
  }
}

/** Only the ones that came since `d`, at the end of the list. All again when that doesn't add up. */
async function readNew(queue: string, d: Dead): Promise<void> {
  const take = takeOf(queue)
  const q = untrack(() => queueOf(queue))
  const letters = [...d.letters]
  const read = await readOn(queue, letters, q?.dead ?? null, d.whole, d.copies)
  const all = letters.length + (read?.copies ?? 0)
  if (!read || takeOf(queue) !== take || (!read.more && all < (q?.dead ?? 0))) return readAll(queue)
  keep(queue, letters, read, d.whole, q, take)
}

/** Oldest first. */
const inTime = (a: Letter, b: Letter): number => (timeOf(a) ?? 0) - (timeOf(b) ?? 0)

/** What was read is what there is, less what was taken out since `take`: the reading may be from before. */
function keep(
  queue: string,
  read: readonly Letter[],
  { more, copies }: Reach,
  whole: boolean,
  q: Queue | undefined,
  take: number,
): void {
  const since = taken.get(queue)
  const all = read.filter((l) => (since?.get(l.id) ?? 0) <= take).sort(inTime)
  const before = untrack(deads).get(queue)?.letters
  // The same ones: what was computed from them holds.
  const letters = before?.length === all.length && before.every((l, i) => l === all[i]) ? before : all
  const total = more ? Math.max((q?.dead ?? 0) - (read.length - all.length), letters.length) : letters.length
  const there = new Set(letters.map((l) => key(queue, l.id)))
  batch(() => {
    setDeads((all) =>
      withRoom(
        put(all, queue, {
          letters,
          total,
          more,
          whole,
          copies,
          error: '',
          onlyAll: false,
          dead: q?.dead === null ? null : more ? total : total + copies,
          failed: q?.failed ?? null,
          turn: turnNow(),
        }),
      ),
    )
    // One that left is not hidden any more: it can give up again.
    setGone((all) => {
      const left = [...all].filter((k) => !k.startsWith(`${queue}\n`) || there.has(k))
      return left.length === all.size ? all : new Set(left)
    })
  })
}

/**
 * The same with no more of all queues than there is room for: first the ones that are not on the screen go, to be
 * read again there, and then each of the others keeps its first ones. While one is read, the `coming` bytes of it
 * count in place of what is here.
 */
function withRoom(all: ReadonlyMap<string, Dead>, reading?: string, coming = 0): ReadonlyMap<string, Dead> {
  const others = [...all].filter(([name, d]) => d.whole && name !== reading)
  let bytes = others.reduce((n, [, d]) => n + weigh(d.letters), coming)
  if (bytes <= BYTES) return all
  const next = new Map(all)
  for (const [name, d] of others) {
    if (bytes <= BYTES || views.has(name)) continue
    bytes -= weigh(d.letters)
    next.delete(name)
  }
  if (bytes <= BYTES) return next
  const most = room()
  for (const [name, d] of others) {
    if (!next.has(name) || weigh(d.letters) <= most) continue
    let left = most
    const letters = d.letters.filter((l, i) => {
      left -= weightOf(l)
      return left >= 0 || i === 0
    })
    next.set(name, { ...d, letters, more: true })
  }
  return next
}

/** These left the list, as the worker said: there is no need to read it all again to know. */
export function settle(queue: string, ids: readonly string[]): void {
  const out = new Set(ids)
  const take = takeOf(queue) + 1
  takes.set(queue, take)
  // Only a reading that runs now can bring them back.
  const all = (reading.has(queue) && taken.get(queue)) || new Map<string, number>()
  for (const id of ids) all.set(id, take)
  taken.set(queue, all)
  batch(() => {
    setDeads((all) => {
      const d = all.get(queue)
      if (!d) return all
      const letters = d.letters.filter((l) => !out.has(l.id))
      const n = d.letters.length - letters.length
      return put(all, queue, { ...d, letters, total: d.total - n, dead: d.dead === null ? null : d.dead - n })
    })
    hide(queue, ids, false)
  })
}

/**
 * Reads what gave up in the queues whose counts changed: only the new ones
 * when some gave up and none left. A long list is not read again because one
 * more came at its end.
 */
function followDead(o: Overview): void {
  if (!o.can.dead) return
  const known = untrack(deads)
  for (const q of o.queues) {
    const d = known.get(q.name)
    const shown = views.has(q.name)
    if (q.dead === 0 || (!shown && d && (d.dead !== q.dead || d.failed !== q.failed))) {
      // Nobody sees them: their count is the queue's until someone does.
      if (d) setDeads((all) => put(all, q.name, undefined))
    } else if (!shown) continue
    else if (!d || (!d.whole && !d.error && wantsWhole(q.name))) void loadDead(q.name)
    else if (d.error) {
      if (d.turn !== turnNow() || d.dead !== q.dead) void loadDead(q.name)
    } else if (d.more && anyOnes(q) && (q.dead ?? 0) > (d.dead ?? 0)) {
      // Another look can have others: these are still there, and there are more now.
      const take = takeOf(q.name)
      void once(q.name, async () => keep(q.name, d.letters, d, d.whole, q, take))
    } else if (d.dead !== q.dead || d.failed !== q.failed) {
      const came = q.failed === null || d.failed === null ? -1 : q.failed - d.failed
      const onlyCame = came > 0 && (q.dead ?? 0) - (d.dead ?? 0) === came
      void (onlyCame ? once(q.name, () => readNew(q.name, d)) : loadDead(q.name))
    } else if (d.more && roomIn(d)) void once(q.name, () => readNew(q.name, d))
  }
}
const roomIn = (d: Dead): boolean => d.letters.length < MOST && (!d.whole || weigh(d.letters) < room())

// ── Since the last visit ────────────────────────────────────────────────────

const VISITS = 'visits'
/** Away for so long, it is another visit. */
const AWAY = 30 * MINUTE
/** The totals when the last visit ended. */
const [base, setBase] = createSignal<Totals | null>(null)

export { base }

let last: Totals | null = null
let kept = 0
let visits: Promise<{ last: Totals | null; base: Totals | null }> | null = null

function readVisits() {
  visits ??= iii.storage.get<JsonObject>(VISITS).then(
    (stored) => ({ last: readTotals(stored?.last), base: readTotals(stored?.base) }),
    () => ({ last: null, base: null }),
  )
  return visits
}

function keepVisit(o: Overview, at: number, stored: { last: Totals | null; base: Totals | null }): void {
  if (!last) setBase(stored.last && at - stored.last.at > AWAY ? stored.last : stored.base)
  else if (at - last.at > AWAY) setBase(last)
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
  const all = queues().flatMap((q) => {
    const since = sinceBase(q, from)
    // What a worker did inside is not suddenly done here when one of them gives up.
    return since ? [q.keeper ? { ...since, done: 0 } : since] : []
  })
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
  /** By this device's clock: only how long ago it is counts. */
  at: number
  /** The queue's total when it went: `done` is said only when it grew. */
  delivered: number | null
  /** Known to be done after so long, at most. */
  took: number | null
  /** When it is tried again. */
  nextAt: number | null
  /** Why it gave up again. */
  error: string | null
  /** It is `gone`, and not all of the ones that gave up were looked at. */
  notYet?: NotYet | null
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
    const now = untrack(() => trialOf(queue))
    // It may have gone back once more since this was asked.
    if (now?.id === trial.id && now.at === trial.at) setTrial(queue, { ...trial, nextAt: null, ...next })
  }
  // It waits for whoever listens, and nobody does.
  if (untrack(() => queueOf(queue))?.unheard) return set({ state: 'gone' })
  // By its id: it may be far back in the line, and past the end of the list on the screen.
  if (can?.waiting) {
    const its = { queue, message_ids: [trial.id] }
    const line = readLine(await iii.call(FN.waiting, its, { timeoutMs: 10_000 }), fromOf(queue))
    if (line.running.includes(trial.id)) return set({ state: 'running' })
    const waits = line.messages.find((m) => m.id === trial.id)
    if (waits) return set(waits.tries > 0 ? { state: 'again', nextAt: waits.nextAt } : { state: 'line' })
  }
  const { letters, notYet } = await find(queue, [trial.id], { payloads: false })
  const [back] = letters
  if (back) {
    set({ state: 'failed', error: back.error })
    return load()
  }
  // In no list: handled, or taken away by someone else. Only a total that grew since says which.
  const q = can?.waiting && (await askOverview()).queues.find((other) => other.name === queue)
  const grew = !!q && q.delivered !== null && trial.delivered !== null && q.delivered > trial.delivered
  set(grew ? { state: 'done', took: asked - trial.at } : { state: 'gone', notYet })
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
  const trial: Trial = {
    id: letter.id,
    name: untrack(() => titleText(letter, readingOf(queue))),
    state: 'line',
    sent: false,
    at: Date.now(),
    delivered: untrack(() => queueOf(queue))?.delivered ?? null,
    took: null,
    nextAt: null,
    error: null,
  }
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

/** What is under a finger is taken for seen after this. */
export const MOMENT = SECOND
const [acting, setActing] = createSignal<ReadonlySet<string>>(new Set())
/** Whether something is being done to a queue's messages: its buttons wait. */
export const isActing = (queue: string): boolean => acting().has(queue)
const mark = (queue: string, on: boolean) =>
  setActing((all) => {
    const next = new Set(all)
    if (on) next.add(queue)
    else next.delete(queue)
    return next
  })

/** Takes a queue's turn; false when another tap has it. */
export function begin(queue: string): boolean {
  if (untrack(() => isActing(queue))) return false
  mark(queue, true)
  return true
}
/** Takes a queue's turn as soon as whoever has it is done. */
export const nextTurn = (queue: string): Promise<void> =>
  new Promise((resolve) => {
    createRoot((dispose) =>
      createEffect(() => {
        if (isActing(queue) || !begin(queue)) return
        resolve()
        dispose()
      }),
    )
  })
/** Gives the turn back once the queue was read again, and what is under its buttons now has been seen. */
export async function finish(queue: string): Promise<void> {
  await Promise.all([load(), new Promise<void>((resolve) => setTimeout(resolve, MOMENT))])
  mark(queue, false)
}
/** Nothing was done: the turn is over. */
export function giveUp(queue: string): void {
  mark(queue, false)
}

const askOverview = async (): Promise<Overview> =>
  readOverview(await iii.call(FN.overview, { time_zone: iii.env.timeZone }, { timeoutMs: 15_000 }))

let generation = 0
let latest: Promise<void> = Promise.resolve()

/**
 * Reads the queues. A reading counts by when it began: one that another
 * overtook may be from before what was done meanwhile, and the later one
 * stands for both.
 */
export function load(): Promise<void> {
  latest = read(++generation)
  return latest
}

async function read(mine: number): Promise<void> {
  try {
    const [answer, stored] = await Promise.all([askOverview(), readVisits()])
    if (mine !== generation) return latest
    batch(() => {
      if (answer.clock.now) ahead = answer.clock.now - Date.now()
      const at = clockNow()
      setNow(at)
      setOverview(answer)
      setLoadError('')
      keepVisit(answer, at, stored)
      followDead(answer)
    })
  } catch (e) {
    if (mine !== generation) return latest
    setLoadError(why(e))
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
