/**
 * What the pages and the widgets share: one reading of the problems, kept
 * current by the worker's two events while something of it is on screen.
 * One VM runs them all, so a Home with three widgets asks once.
 *
 * Nothing here ticks every second: the host draws what moves. `now` changes
 * when a problem that goes on falls quiet, on the hour, and when the app
 * comes back.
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
} from '@iii-dev/native-ui'
import {
  type Activity,
  type Health,
  type Look,
  obj,
  type Problem,
  readActivity,
  readHealth,
  readLooks,
  readProblems,
  str,
  withDay,
} from './model/api'
import { huesOf, type Kept, readKept } from './model/hues'
import {
  type Card,
  cardsOf,
  knownFrom,
  latestLooks,
  nextQuiet,
  type Sent,
  today,
  UNSURE,
  type Watch,
} from './model/problems'
import { type Clock, DAY, HOUR, MINUTE, SECOND, UTC } from './model/time'
import { codeOfError, gapText, heroOf, isBehind, unheardText, why } from './model/words'

export const FN = {
  list: 'sentinel::groups::list',
  get: 'sentinel::groups::get',
  history: 'sentinel::groups::history',
  activity: 'sentinel::groups::activity',
  resolve: 'sentinel::groups::resolve',
  ignore: 'sentinel::groups::ignore',
  unignore: 'sentinel::groups::unignore',
  reopen: 'sentinel::groups::reopen',
  undo: 'sentinel::groups::undo',
  errors: 'sentinel::occurrences::list',
  evidence: 'sentinel::evidence::get',
  investigate: 'sentinel::investigate',
  models: 'sentinel::investigate::models',
  looks: 'sentinel::investigations::list',
  look: 'sentinel::investigations::get',
  stop: 'sentinel::investigations::cancel',
  status: 'sentinel::status',
  onProblem: 'sentinel::on-group-changed',
  onLook: 'sentinel::on-investigation-changed',
} as const

/** Letters of each message in a list: one has up to 64 KB, and the one in view is read whole. */
export const BEGINNING = 300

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

interface Reading {
  problems: readonly Problem[]
  /** Open and silenced ones the reading left out: the worker answers 200 at once. */
  more: number
  moreSilenced: number
  /** The looks are all here: a problem without one had none. */
  allLooks: boolean
}

const [reading, setReading] = createSignal<Reading | null>(null)
const [looks, setLooks] = createSignal<readonly Look[]>([])
/** The last day, with the moment of each error. */
const [day, setDay] = createSignal<Activity | null>(null)
/** The last 30 days, by hour. */
const [month, setMonth] = createSignal<Activity | null>(null)
const [health, setHealth] = createSignal<Health | null>(null)
/** Since when the worker does not answer: the last time it did. Null while it does, or never did. */
const [silentSince, setSilentSince] = createSignal<number | null>(null)
const [loadError, setLoadError] = createSignal('')
/** Why the hours could not be read, when the problems were. */
const [hoursError, setHoursError] = createSignal('')

// ── The time ────────────────────────────────────────────────────────────────

/**
 * How far the worker's clock is ahead of this device's. Every time on screen
 * is the worker's, so what is measured against now is measured on its clock:
 * a phone an hour off says the same as one that is right.
 */
const [skew, setSkew] = createSignal(0)
/** The present, on the worker's clock. */
export const present = (): number => Date.now() + untrack(skew)
/** One of the worker's moments on this device's clock: for what the host counts from there by itself. */
export const here = (at: number | null | undefined): number | null => (at == null ? null : at - skew())
/** The host's line at now is where the errors are, give or take. */
export const sameClock = (): boolean => Math.abs(skew()) < MINUTE

/** The difference between the two, from a question and its answer; 0 when the way there and back explains it. */
function readSkew(now: number, asked: number, answered: number): void {
  const off = now - (asked + answered) / 2
  setSkew(Math.abs(off) <= (answered - asked) / 2 + SECOND ? 0 : Math.round(off))
}

const [now, setNow] = createSignal(Date.now())

export { day, health, hoursError, loadError, looks, month, now, reading, silentSince }

/** Since when nothing is read: the worker does not answer, or its queue takes nothing. Null while it reads. */
export const stopped = (): number | null => silentSince() ?? health()?.stuckSince ?? null

/** The person's clock, as the worker sent it; UTC before it answers. */
export const clock = (): Clock => day()?.clock ?? UTC

// ── Kept on this device ─────────────────────────────────────────────────────

const HUES = 'hues'
const SENT = 'sent'
const [keptHues, setKeptHues] = createSignal<Kept>({})
const [sent, setSent] = createSignal<Sent>({})
let restored: Promise<void> | null = null
/** What this device kept: read before the first problems are shown, so nothing changes under the eye. */
function restore(): Promise<void> {
  const read = (key: string, use: (v: unknown) => void) => iii.storage.get(key).then(use, () => undefined)
  restored ??= Promise.all([
    read(HUES, (v) => setKeptHues(readKept(v))),
    read(SENT, (v) => {
      const all: Record<string, { cause: string; at: number }> = {}
      for (const [id, one] of Object.entries(obj(v) ?? {})) {
        const o = obj(one)
        if (typeof o?.at === 'number') all[id] = { cause: str(o.cause) ?? '', at: o.at }
      }
      setSent((mine) => ({ ...all, ...mine }))
    }),
  ]).then(() => undefined)
  return restored
}

/** The fix of a problem was sent to a chat. */
export function markSent(id: string, cause: string): void {
  // The oldest go when there are many: they are of problems long closed.
  const all = Object.entries({ ...untrack(sent), [id]: { cause, at: present() } })
  const next = Object.fromEntries(all.sort((a, b) => b[1].at - a[1].at).slice(0, 200))
  setSent(next)
  void iii.storage.set(SENT, next as JsonObject).catch(() => undefined)
}

const same = (a: Kept, b: Kept) =>
  Object.keys(a).length === Object.keys(b).length && Object.entries(a).every(([k, v]) => b[k] === v)

const hues = createRoot(() => {
  const all = createMemo(() => huesOf(reading()?.problems.map((p) => p.worker) ?? [], keptHues()))
  createEffect(() => {
    const kept = all()
    if (!untrack(reading) || same(kept, untrack(keptHues))) return
    setKeptHues(kept)
    void iii.storage.set(HUES, kept as JsonObject).catch(() => undefined)
  })
  return all
})
export const hueOf = (worker: string): Hue => hues()[worker] ?? 'blue'

// ── The problems with what goes on with them ────────────────────────────────

const derived = createRoot(() => {
  /** What it says of its own reading; nothing, once it can't be asked. */
  const watch = createMemo((): Watch => {
    const h = health()
    if (!h || !iii.env.online) return UNSURE
    if (stopped() !== null) return { on: false, since: null, lost: h.lostLast }
    if (loadError()) return UNSURE
    // While it catches its breath or is far behind, what came is not here yet.
    const behind = (h.pausedUntil ?? 0) > now() || isBehind(h)
    return { on: h.on, since: h.on && !behind ? h.since : null, lost: h.lostLast }
  })
  const latest = createMemo(() => latestLooks(looks()))
  const around = () => ({
    day: day(),
    clock: clock(),
    looks: latest(),
    allLooks: reading()?.allLooks ?? false,
    sent: sent(),
    now: now(),
    watch: watch(),
    ignored: health()?.unread ?? [],
    heard: health()?.heard ?? new Map(),
  })
  const cards = createMemo((): Card[] => cardsOf(reading()?.problems ?? [], around()))
  const view = createMemo(() => today(cards()))
  const byId = createMemo(() => new Map(cards().map((c) => [c.problem.id, c])))
  const hero = createMemo(() => {
    const deaf = [...view().silenced, ...view().closed].some((c) => c.ignored)
    return heroOf(view().needs, view().looking, reading()?.more, watch().on, view().restless, deaf)
  })
  return { watch, around, cards, view, byId, hero }
})
export const { cards, hero, view, watch } = derived
export const card = (id: string | null | undefined): Card | undefined => (id ? derived.byId().get(id) : undefined)
/** The card of one the list left out: read by its own page. */
export const cardFor = (problem: Problem): Card => untrack(() => cardsOf([problem], derived.around())[0])

/** Since when it hears every worker that it is not told to ignore now. */
export const heardAll = (): number => Math.max(0, ...(health()?.heard.values() ?? []))
const knownOf = (c: Card | undefined, read: Activity | null): number =>
  c ? knownFrom(c.watch, read) : Math.max(heardAll(), knownFrom(watch(), read))
/** From when on no error in the last day, or in the month, means that there was none: at all, or of one problem. */
export const dayKnown = (c?: Card): number => knownOf(c, day())
export const monthKnown = (): number => knownOf(undefined, month())
/** What may be missing of the hours from `from` on: of any worker, or of one. */
export const gap = (from: number, worker?: string): string | null =>
  gapText(watch(), from, clock(), now()) ??
  unheardText(
    [...(health()?.heard ?? [])].filter(([w]) => worker === undefined || w === worker),
    from,
    clock(),
    now(),
  )

// ── Reading ─────────────────────────────────────────────────────────────────

export async function call(fn: string, payload: JsonObject): Promise<unknown> {
  return iii.call(fn, payload, { timeoutMs: 15_000 })
}

/** Goes up for a problem when something of it changed; `''` counts for all of them. */
const [changes, setChanges] = createSignal<ReadonlyMap<string, number>>(new Map())
export const changesOf = (id: string): number => (changes().get(id) ?? 0) + (changes().get('') ?? 0)
const bump = (ids: Iterable<string>) =>
  setChanges((all) => {
    const next = new Map(all)
    for (const id of ids) next.set(id, (next.get(id) ?? 0) + 1)
    return next
  })

/** The most the worker answers at once. */
const MOST = 200

/**
 * Lets the app go on between two pieces of work. A script has a quarter of a
 * second at a time, and a long list is read and drawn in more than one.
 */
const breathe = () => new Promise<void>((go) => setTimeout(go, 0))

/** How long the month is good for: what comes meanwhile is in the day. */
const MONTH_KEEPS = HOUR
let monthRead: { at: number; zone: string; activity: Activity } | null = null

/** How many readings began. */
let readings = 0
/** Those who wait for a reading that began after what they did. */
let waiting: { from: number; go: () => void }[] = []
const landed = (which: number) => {
  const ready = waiting.filter((w) => w.from <= which)
  waiting = waiting.filter((w) => w.from > which)
  for (const w of ready) w.go()
}

let running: Promise<void> | null = null
let next: Promise<void> | null = null
/**
 * Reads all of it. One at a time, so that no answer comes after a newer one,
 * and one after it for all that was asked meanwhile: while problems keep
 * coming the page is behind by a reading or two, and never stands still.
 */
export function load(): Promise<void> {
  if (!running) {
    running = readAll().finally(() => {
      running = null
    })
    return running
  }
  next ??= running.then(() => {
    next = null
    return load()
  })
  return next
}

/** What the worker says of itself; null when it does not answer. */
const askHealth = (): Promise<Health | null> => call(FN.status, {}).then(readHealth, () => null)
/** When it last did, by its own clock. */
let heardAt: number | null = null
const heard = (said: Health) => {
  heardAt = present()
  setHealth(said)
  setSilentSince(null)
}

async function readAll(): Promise<void> {
  const mine = ++readings
  try {
    const list = (status: string[], more: JsonObject) => call(FN.list, { status, with_diagnosis: true, ...more })
    const [open, silenced, seen, hours, said] = await Promise.all([
      list(['new', 'investigating', 'diagnosed', 'regressed'], { limit: MOST }),
      list(['ignored'], { limit: MOST }),
      call(FN.looks, { limit: MOST }),
      readDay(),
      askHealth(),
      restore(),
    ])
    const a = readProblems(open)
    await breathe()
    const b = readProblems(silenced)
    const agents = readLooks(seen)
    // The day said what time it is there: how far back goes from that.
    const [month, closed] = await Promise.all([
      hours.day && readMonth(hours.day),
      list(['resolved'], { since_ms: present() - 30 * DAY, limit: 50 }),
    ])
    const c = readProblems(closed)
    await breathe()
    batch(() => {
      setNow(present())
      if (hours.day) setDay(hours.day)
      if (month?.activity) setMonth(month.activity)
      setHoursError(hours.error || (month?.error ?? ''))
      setLooks(agents.looks)
      // One that did not answer this once is asked again in a minute; before that nothing is known of its reading.
      if (said) heard(said)
      setReading({
        problems: [...a.problems, ...b.problems, ...c.problems],
        more: Math.max(0, a.total - a.problems.length),
        moreSilenced: Math.max(0, b.total - b.problems.length),
        allLooks: agents.total <= agents.looks.length,
      })
      setLoadError('')
    })
  } catch (e) {
    setLoadError(why(e))
  }
  landed(mine)
}

/** Problems something is being done to. */
const [acting, setActing] = createSignal<ReadonlySet<string>>(new Set())
/** Whether something is being done to it, or was and it was not read since: its buttons wait. */
export const isActing = (id: string): boolean => acting().has(id)

const ends = new Map<string, Promise<void>>()
/** Once nothing is being done to it. */
export const settled = (id: string): Promise<void> => ends.get(id) ?? Promise.resolve()

/** How many writes the worker answered. */
let writes = 0
export const wrote = (): void => {
  writes++
}

/**
 * Does one thing at a time to a problem, wherever the button is: a second
 * press meanwhile does nothing, and gives null. It lasts until the problem was
 * read again, in a reading that began after the write: one that was on its way
 * shows it as it was.
 */
export async function once<T>(id: string, act: () => Promise<T>): Promise<T | null> {
  if (untrack(acting).has(id)) return null
  setActing((all) => new Set(all).add(id))
  let ended = () => {}
  ends.set(
    id,
    new Promise<void>((go) => {
      ended = go
    }),
  )
  const free = () => {
    ends.delete(id)
    setActing((all) => new Set([...all].filter((one) => one !== id)))
    ended()
  }
  const before = writes
  try {
    return await act()
  } finally {
    if (writes === before) free()
    else {
      // The next reading, or one that begins later.
      waiting.push({ from: readings + 1, go: free })
      bump([id])
      void load()
    }
  }
}

/** The last day, and the worker's clock with it. */
async function readDay(): Promise<{ day: Activity | null; error: string }> {
  try {
    const asked = Date.now()
    // From when is left to the worker: it knows what time it is.
    const raw = await call(FN.activity, { times: true, viewer_timezone: iii.env.timeZone })
    const answered = Date.now()
    await breathe()
    const day = readActivity(raw)
    if (day?.clock.now) readSkew(day.clock.now, asked, answered)
    return { day, error: '' }
  } catch (e) {
    return { day: null, error: why(e) }
  }
}

async function readMonth(day: Activity): Promise<{ activity: Activity | null; error: string }> {
  const zone = iii.env.timeZone
  try {
    const asked = present()
    if (!monthRead || monthRead.zone !== zone || asked - monthRead.at > MONTH_KEEPS) {
      const raw = await call(FN.activity, { from_ms: asked - 30 * DAY, viewer_timezone: zone })
      await breathe()
      const activity = readActivity(raw)
      // As old as its question, not as its answer.
      if (activity) monthRead = { at: asked, zone, activity }
      await breathe()
    }
    return { activity: monthRead && withDay(monthRead.activity, day), error: '' }
  } catch (e) {
    return { activity: null, error: why(e) }
  }
}

/** Between two readings while errors keep coming. */
const REST = 2 * SECOND
/** Between two questions of whether it still reads: nothing else tells that it stopped. */
const PULSE = MINUTE
/** Before it is asked again when it did not answer: one lost question is no sign. */
const SURE = 5 * SECOND

/** Asks from time to time whether the worker still reads, until the returned function is called. */
function pulse(): () => void {
  let live = true
  let missed = false
  let timer: ReturnType<typeof setTimeout>
  const wait = (ms: number) => {
    timer = setTimeout(() => void ask(), ms)
  }
  const ask = async () => {
    // Without a connection nothing is known of it, and the app says so itself.
    const said = iii.env.online ? await askHealth() : null
    if (!live) return
    const again = !said && iii.env.online && !missed
    if (said) {
      const back = untrack(silentSince) !== null || untrack(loadError) !== ''
      heard(said)
      // An agent that begins to wait for an answer rings no bell.
      if (back || untrack(looks).some((l) => l.status === 'running')) {
        bump([''])
        void load()
      }
    } else if (missed && iii.env.online && heardAt !== null) setSilentSince((since) => since ?? heardAt)
    missed = !said && iii.env.online
    wait(again ? SURE : PULSE)
  }
  wait(PULSE)
  return () => {
    live = false
    clearTimeout(timer)
  }
}

/** Follows the worker until the returned function is called. Observe first, then read: nothing falls between. */
function follow(): () => void {
  return createRoot((dispose) => {
    let timer: ReturnType<typeof setTimeout> | undefined
    let due = Number.POSITIVE_INFINITY
    let last = 0
    const touched = new Set<string>()
    const soon = (id: string, wait: number) => {
      touched.add(id)
      const at = Date.now() + wait
      // An earlier one is on its way: it reads this too.
      if (at >= due) return
      clearTimeout(timer)
      due = at
      timer = setTimeout(() => {
        due = Number.POSITIVE_INFINITY
        last = Date.now()
        bump(touched)
        touched.clear()
        void load().then(() => {
          last = Date.now()
        })
      }, wait)
    }
    const problem = iii.on(FN.onProblem, {}, (raw) => {
      const event = obj(raw)
      // An error more or a new problem can wait, what became of one can't. Several come together: one reading for all.
      const counts = event?.op === 'occurrence' || event?.op === 'created'
      soon(str(event?.group_id) ?? '', counts ? Math.max(120, last + REST - Date.now()) : 120)
    })
    const look = iii.on(FN.onLook, {}, (raw) => soon(str(obj(raw)?.group_id) ?? '', 120))
    onCleanup(pulse())
    onCleanup(() => {
      clearTimeout(timer)
      problem()
      look()
    })
    // A worker without the events still answers: it is read once.
    void Promise.allSettled([problem.ready, look.ready]).then(() => {
      bump([''])
      return load()
    })

    let wasOnline = iii.env.online
    createEffect(() => {
      const online = iii.env.online
      if (online && !wasOnline) {
        bump([''])
        void load()
      }
      wasOnline = online
    })

    createEffect(() => {
      const from = now()
      const hour = (Math.floor(from / HOUR) + 1) * HOUR
      const again = health()?.pausedUntil ?? 0
      const at = Math.min(hour, nextQuiet(cards(), from) ?? hour, again > from ? again : hour)
      const wait = setTimeout(
        () => {
          setNow(present())
          // The oldest hour went out of the window.
          if (present() >= hour) void load()
        },
        Math.max(SECOND, at - present() + 20),
      )
      onCleanup(() => clearTimeout(wait))
    })
    return dispose
  })
}

let followers = 0
let stop: (() => void) | null = null

/** In a page or a widget: follow the worker while it is on screen. */
export function useSentinel(): void {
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

/**
 * One reading about a problem while the calling scope lives, again each time
 * something of that problem changes. `payload` null: not now.
 */
export function useOf<T>(
  id: Accessor<string>,
  fn: string,
  payload: Accessor<JsonObject | null>,
  read: (raw: unknown) => T | null,
): {
  value: Accessor<T | null>
  error: Accessor<string>
  /** The worker says that it is not there: not the same as no answer. */
  gone: Accessor<boolean>
  reload: () => void
} {
  const [value, setValue] = createSignal<T | null>(null)
  const [error, setError] = createSignal('')
  const [gone, setGone] = createSignal(false)
  const [again, setAgain] = createSignal(0)
  const asked = createMemo(() => {
    const p = payload()
    return p && JSON.stringify(p)
  })
  let asks = 0
  let landed = 0
  let shown: string | null = null
  createEffect(() => {
    const p = asked()
    changesOf(id())
    again()
    const turn = ++asks
    if (p !== shown) {
      setValue(null)
      setError('')
      setGone(false)
      shown = p
    }
    if (!p) return
    // One is shown while a newer one is on its way: errors that keep coming do not hide it.
    const isLate = () => p !== shown || turn < landed
    call(fn, JSON.parse(p) as JsonObject).then(
      (raw) => {
        if (isLate()) return
        landed = turn
        setValue(() => read(raw))
        setError('')
        setGone(false)
      },
      (e: unknown) => {
        if (isLate()) return
        landed = turn
        setError(why(e))
        setGone(codeOfError(e) === 'not_found')
      },
    )
  })
  onCleanup(() => {
    landed = Number.POSITIVE_INFINITY
  })
  return { value, error, gone, reload: () => setAgain((n) => n + 1) }
}

// ── What was done here ──────────────────────────────────────────────────────

/** A decision taken on this screen, with its way back. */
export interface Done {
  id: string
  title: string
  said: string
  /** The problems it was taken on. */
  ids: readonly string[]
  status: 'resolved' | 'ignored'
}

const [taken, setTaken] = createSignal<readonly Done[]>([])
/** The latest decisions, while they still stand. */
export const done = (): Done[] =>
  taken().filter((d) => {
    const p = card(d.id)?.problem
    return !p || p.status === d.status
  })
export const remember = (d: Done) => setTaken((all) => [d, ...all.filter((x) => x.id !== d.id)].slice(0, 5))
export const forget = (id: string) => setTaken((all) => all.filter((d) => d.id !== id))

export function toast(text: string, kind: 'info' | 'success' | 'error' = 'info'): void {
  iii.ui.toast(text, kind)
}
