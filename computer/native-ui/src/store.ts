/**
 * What the pages and the widgets share: the computers that are open and what
 * was done on them, read once and kept current by the worker's events while
 * something of the app is on screen. A picture never passes through here: a
 * page gets its id, and the host fetches the bytes.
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
  on,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { groups, merged, type Stuck, steady, stretches, stuckOn, withAct } from './model/acts'
import {
  type Act,
  FN,
  type Journal,
  type Keeps,
  type Machine,
  type Picture,
  readAct,
  readJournal,
  readKeeps,
  readLook,
  readNow,
  readSessions,
  readTask,
  type Session,
  type Task,
  why,
} from './model/api'
import { asks, DAY, MINUTE, namesOf, SECOND } from './model/words'

// ── Which page is on top ────────────────────────────────────────────────────

/** Whether the calling view is on screen: not under another page. Widgets always are. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
const [pages, setPages] = createSignal<readonly symbol[]>([])

/** In a page: whether it is the one on top. */
export function usePlace(): Accessor<boolean> {
  const me = Symbol()
  setPages((all) => [...all, me])
  onCleanup(() => {
    setPages((all) => all.filter((page) => page !== me))
    // On Home it is the one in use that is shown, not the one somebody looked at.
    if (!untrack(pages).length) setChosen(null)
  })
  return () => pages()[pages().length - 1] === me
}

// ── What is known ───────────────────────────────────────────────────────────

const [sessions, setSessions] = createSignal<readonly Session[] | null>(null)
/** The most acts a list has: every step goes through all of them. The rest is a page away. */
export const MOST = 300
/** The newest ones first, from every computer. */
const [acts, setActs] = createSignal<readonly Act[]>([])
const [more, setMore] = createSignal(false)
const [past, setPast] = createSignal<readonly Machine[]>([])
const [keeps, setKeeps] = createSignal<Keeps>({ enabled: true, days: 0, pictureDays: 0, pictureMb: 0 })
const [loadError, setLoadError] = createSignal('')
/** How far this device's clock is from the worker's: every moment here is the worker's. */
let ahead = 0
const clock = () => Date.now() - ahead
const [now, setNow] = createSignal(clock())
/** Reads the worker's clock out of an answer. */
const synced = (theirs: number | null) => {
  if (theirs !== null) ahead = Date.now() - theirs
  setNow(clock())
}
/** The computer the person put on top, by its session. */
const [chosen, setChosen] = createSignal<string | null>(null)

export { acts, keeps, loadError, more, now, sessions, setChosen, setKeeps }

/** Every computer there is something to say of, open or not, by `computer`. */
const machines = createRoot(() =>
  createMemo(() => new Map<string, Machine>([...past(), ...(sessions() ?? [])].map((m) => [m.computer, m]))),
)
const names = createRoot(() => {
  // The open ones share numbers among themselves, and so do the rest.
  const open = createMemo(() => namesOf(sessions() ?? []))
  const all = createMemo(() => namesOf([...machines().values()]))
  return (computer: string) => open().get(computer) ?? all().get(computer) ?? 'A computer'
})
export const nameOf = (m: { computer: string } | null | undefined): string => (m ? names(m.computer) : '')
export const machineOf = (computer: string): Machine | undefined => machines().get(computer)
export const session = (id: string | null | undefined): Session | undefined => sessions()?.find((s) => s.session === id)

export const actsOf = (computer: string): Act[] => acts().filter((a) => a.computer === computer)
export const lastAct = (s: Session): Act | undefined => acts().find((a) => a.computer === s.computer)
/** The last one that had a place: typing leaves the pointer where it was. */
export const lastPlaced = (s: Session): Act | undefined => acts().find((a) => a.computer === s.computer && a.x !== null)
export const grouped = createRoot(() => createMemo(() => groups(acts(), machineOf)))
export const worked = createRoot(() => createMemo(() => stretches(acts())))

/** The oldest act the app knows of: what "since" says. */
/** Older acts than those on the list may have been made after `from`: a count from there on is not all of them. */
export const cutFrom = (from: number): boolean => more() && (acts()[acts().length - 1]?.at ?? 0) > from
/** What can be said of a computer nothing is listed for: the list, never the day, is what is known. */
export const none = (): string => (more() ? 'Nothing among the last ones.' : 'Nothing on the list from the last day.')
export const since = (): number | null => acts()[acts().length - 1]?.at ?? null

export const holder = createRoot(() => {
  // A word this device made up once. Whoever says it has the wheel: the worker tells it to nobody.
  const word = () => Math.floor(Math.random() * 2 ** 52).toString(36)
  const [mine, setMine] = createSignal(`app-${word()}${word()}`)
  let read: Promise<string> | null = null
  return {
    mine,
    ready: (): Promise<string> => {
      read ??= iii.storage.get<string>('holder').then(
        (kept) => {
          if (typeof kept === 'string' && kept) setMine(kept)
          else void iii.storage.set('holder', untrack(mine)).catch(() => undefined)
          return untrack(mine)
        },
        () => untrack(mine),
      )
      return read
    },
  }
})
/** The worker says when a hold begins and ends, and whose it is: no clock of this device decides it. */
export const holds = (s: Session): boolean => !!s.hold
export const iHold = (s: Session): boolean => s.hold?.yours === true

/** An agent goes on without getting anywhere; a person at the wheel is trying by hand. */
export const stuck = (s: Session): Stuck | null => (holds(s) ? null : stuckOn(acts(), s.computer, now()))
export const needsYou = (s: Session): boolean => asks(s) || stuck(s) !== null

/** Somebody did something here less than a minute ago, or holds it. One that waits for an answer is nobody's. */
export const inUse = (s: Session): boolean => {
  if (asks(s) && !holds(s)) return false
  const last = lastAct(s)
  return holds(s) || s.run?.stage === 'running' || (!!last && now() - last.at < MINUTE)
}

const bySession = (s: Session) => s.session
/** The same ones in the same order. */
export const sameList = <T>(a: readonly T[], b: readonly T[]): boolean =>
  a.length === b.length && a.every((one, i) => one === b[i])

/**
 * The open computers: the one last used first, or the one the person chose.
 * On a page they stay where they are while it is looked at, or another one
 * would come under the finger; coming back to it sorts them anew.
 */
export const wall = createRoot(() => {
  let looked: symbol | null = null
  return createMemo<Session[]>(
    (before) => {
      const at = (s: Session) => Math.max(lastAct(s)?.at ?? 0, s.openedAt)
      const sorted = [...(sessions() ?? [])].sort((a, b) => at(b) - at(a))
      const page = (iii.env.visible && pages()[pages().length - 1]) || null
      const all = page && page === looked ? steady(before, sorted, bySession) : sorted
      looked = page
      const top = all.find((s) => s.session === chosen())
      return top ? [top, ...all.filter((s) => s !== top)] : all
    },
    [],
    { equals: sameList },
  )
})

/** The computers that wait for the person, a question first: nothing goes on until it is answered. They stay where they are too. */
export const waiting = createRoot(() => {
  let looked: symbol | null = null
  return createMemo<Session[]>(
    (before) => {
      const all = wall().filter(needsYou)
      const sorted = [...all.filter(asks), ...all.filter((s) => !asks(s))]
      const page = pages()[pages().length - 1] ?? null
      const out = page && page === looked ? steady(before, sorted, bySession) : sorted
      looked = page
      return out
    },
    [],
    { equals: sameList },
  )
})

// ── Reading ─────────────────────────────────────────────────────────────────

const PAGE = 200
/** How many more a list that is gone through asks for. */
const MORE = 100
export const call = (fn: string, payload: JsonObject = {}, timeoutMs = 15_000): Promise<unknown> =>
  iii.call(fn, payload, { timeoutMs })

/**
 * Every reading and every change has a number, taken as it starts and as it
 * ends: an answer counts only when nothing newer was shown meanwhile, and
 * nothing was changed since it was asked for.
 */
let moment = 0
type Kind = 'open' | 'journal'
const shown: Record<Kind, number> = { open: 0, journal: 0 }
const changed: Record<Kind, number> = { open: 0, journal: 0 }

/** Changes something on the worker: what was being read before this ends may not have it. */
export async function change(fn: string, payload: JsonObject, timeoutMs?: number, of: Kind = 'open'): Promise<unknown> {
  try {
    return await call(fn, payload, timeoutMs)
  } finally {
    changed[of] = ++moment
  }
}

/** Reads until the answer is from after every change; `null` when a newer reading is shown already. */
async function read(of: Kind, fn: string, payload: JsonObject = {}): Promise<unknown> {
  for (;;) {
    const began = ++moment
    const raw = await call(fn, payload)
    if (began < changed[of]) continue
    if (began < shown[of]) return null
    shown[of] = began
    return raw
  }
}

/** What was told while a journal was on its way: it may be from before it. */
const hearing = new Set<Act[]>()

/** The computer it was, when nothing about it changed: what shows it stays as it is. */
const showOpen = (raw: unknown) => {
  const known = new Map((untrack(sessions) ?? []).map((s) => [s.session, s]))
  setSessions(
    readSessions(raw).map((s) => {
      const old = known.get(s.session)
      return old && JSON.stringify(old) === JSON.stringify(s) ? old : s
    }),
  )
}

const take = (journal: Journal) => {
  setPast((known) => [
    ...new Map([...known, ...journal.machines].map((m): [string, Machine] => [m.computer, m])).values(),
  ])
  setKeeps(journal.keeps)
}

export async function load(): Promise<void> {
  const heard: Act[] = []
  hearing.add(heard)
  try {
    const [open, raw] = await Promise.all([readOpen(), read('journal', FN.journal, { within_ms: DAY, limit: PAGE })])
    if (raw !== null) {
      const journal = readJournal(raw)
      synced(journal.now ?? readNow(open))
      take(journal)
      setMore(journal.more)
      showActs(merged(journal.acts, journal.keeps.enabled ? heard : []))
    }
    if (open !== null) showOpen(open)
    setLoadError('')
  } catch (e) {
    setLoadError(why(e))
  } finally {
    hearing.delete(heard)
  }
}

/** The computers; the one this device has the wheel of is told apart by the word only it knows. */
const readOpen = async (): Promise<unknown> => read('open', FN.sessions, { holder: await holder.ready() })

/** Only the computers: a name, the wheel or a task changed. False when nobody answered. */
export async function loadSessions(): Promise<boolean> {
  try {
    const raw = await readOpen()
    if (raw !== null) {
      synced(readNow(raw))
      showOpen(raw)
    }
    return true
  } catch {
    // The next event, or the next load, says it.
    return false
  }
}

/** Shows the newest of them; the older ones are asked for when somebody goes that far. */
const showActs = (all: readonly Act[]) => {
  if (all.length > MOST) setMore(true)
  setActs(all.length > MOST ? all.slice(0, MOST) : all)
}

/** What a list is of: a computer, a time; all of the last day otherwise. */
export interface Asked {
  computer?: string | null
  /** With `to`: a time that is over. Without: the last day, as it goes on. */
  from?: number
  to?: number
}

/** A list of acts that is gone through, newest first: at most `MOST` of them here at a time. */
export interface Past {
  acts: Accessor<readonly Act[]>
  /** There are older ones than these, or newer. */
  older: Accessor<boolean>
  newer: Accessor<boolean>
  loadOlder: () => Promise<void>
  loadNewer: () => Promise<void>
  /** Its first page is here. */
  ready: Accessor<boolean>
  failed: Accessor<string>
}

type Pages = { acts: readonly Act[]; older: boolean; newer: boolean }

/** Goes through what was done, in both directions, from where the last things are. */
export function usePast(asked: Accessor<Asked>): Past {
  const what = createMemo(asked, undefined, {
    equals: (a, b) => a.computer === b.computer && a.from === b.from && a.to === b.to,
  })
  const over = () => what().to !== undefined
  const latest = createMemo(() => {
    const { computer } = what()
    return computer ? acts().filter((a) => a.computer === computer) : acts()
  })
  /** Null while the last things say it all. */
  const [pages, setPages] = createSignal<Pages | null>(null)
  const [failed, setFailed] = createSignal('')
  const now = (): Pages => pages() ?? { acts: over() ? [] : latest(), older: !over() && more(), newer: false }

  /** One page of it, or null when it is of something else by now, or was forgotten meanwhile. */
  const page = async (more: JsonObject): Promise<Journal | null> => {
    const of = untrack(what)
    const began = ++moment
    const { computer, from, to } = of
    const time: JsonObject = to === undefined ? { within_ms: DAY } : { since: from ?? 0, until: to }
    const journal = readJournal(await call(FN.journal, { ...time, ...(computer ? { computer } : {}), ...more }))
    if (untrack(what) !== of || began < changed.journal) return null
    take(journal)
    return journal
  }

  createEffect(
    on(what, () => {
      setPages(null)
      setFailed('')
      if (!untrack(over)) return
      page({ limit: PAGE }).then(
        (journal) => journal && setPages({ acts: journal.acts, older: journal.more, newer: false }),
        (e) => setFailed(why(e)),
      )
    }),
  )
  // The list goes on while it is gone through, until it is full: nothing moves away from under the person.
  createEffect(
    on(
      latest,
      (all) => {
        const have = untrack(pages)
        if (!have || untrack(over)) return
        // Nothing is remembered any more.
        if (!all.length) return void setPages(null)
        const top = have.acts[0]
        const known = new Set(have.acts.map((a) => a.id))
        const settled = new Map(all.filter((a) => known.has(a.id)).map((a) => [a.id, a]))
        const come = have.newer ? [] : all.filter((a) => !known.has(a.id) && (!top || a.id > top.id))
        const fits = have.acts.length + come.length <= MOST
        setPages({
          ...have,
          acts: [...(fits ? come : []), ...have.acts.map((a) => settled.get(a.id) ?? a)],
          newer: have.newer || !fits,
        })
      },
      { defer: true },
    ),
  )

  let busy: Promise<void> | null = null
  const go = (more: () => Promise<void>) => {
    busy ??= more()
      .catch((e) => iii.ui.toast(why(e), 'error'))
      .finally(() => {
        busy = null
      })
    return busy
  }
  return {
    acts: () => now().acts,
    older: () => now().older,
    newer: () => now().newer,
    ready: () => !over() || pages() !== null,
    failed,
    loadOlder: () =>
      go(async () => {
        const last = untrack(now).acts[untrack(now).acts.length - 1]
        if (!last || !untrack(now).older) return
        const journal = await page({ before: last.id, limit: MORE })
        if (!journal) return
        const have = untrack(now)
        const all = merged(have.acts, journal.acts)
        // The newest leave: they are one press away.
        setPages({ acts: all.slice(-MOST), older: journal.more, newer: have.newer || all.length > MOST })
      }),
    loadNewer: () =>
      go(async () => {
        const first = untrack(now).acts[0]
        if (!first || !untrack(now).newer) return
        const journal = await page({ after: first.id, limit: MORE })
        if (!journal) return
        const have = untrack(now)
        const all = merged(have.acts, journal.acts)
        setPages({ acts: all.slice(0, MOST), older: have.older || all.length > MOST, newer: journal.more })
      }),
  }
}

function onActed(payload: unknown): void {
  const act = readAct(payload)
  // What is not remembered is not listed either.
  if (!act || !untrack(keeps).enabled) return
  for (const heard of hearing) heard.push(act)
  setNow(clock())
  showActs(withAct(untrack(acts), act))
  if (act.settled && act.after) saw(act.session, act.after)
}

export async function keep(changes: { picture_days?: number; enabled?: boolean }): Promise<boolean> {
  try {
    const kept = readKeeps(await change(FN.keep, changes, undefined, 'journal'))
    setKeeps(kept)
    if (!kept.enabled) setActs([])
    return true
  } catch (e) {
    iii.ui.toast(why(e), 'error')
    return false
  }
}

// ── Following ───────────────────────────────────────────────────────────────

/** Follows the worker until the returned function is called. Observe first, then read: nothing falls between. */
function follow(): () => void {
  return createRoot((dispose) => {
    let soon: ReturnType<typeof setTimeout> | undefined
    const reading = (read: () => Promise<void>) => () => {
      clearTimeout(soon)
      soon = setTimeout(() => void read(), 80)
    }
    const subscriptions = [
      iii.on(FN.onActed, {}, onActed),
      iii.on(FN.onStarted, {}, reading(load)),
      iii.on(FN.onStopped, {}, reading(load)),
      iii.on(
        FN.onChanged,
        {},
        reading(async () => void (await loadSessions())),
      ),
    ]
    onCleanup(() => {
      clearTimeout(soon)
      for (const stop of subscriptions) stop()
    })
    void Promise.allSettled(subscriptions.map((s) => s.ready)).then(() => load())

    let wasOnline = iii.env.online
    createEffect(() => {
      const online = iii.env.online
      if (online && !wasOnline) void load()
      wasOnline = online
    })

    // "8 s ago" moves each second, "8 min ago" doesn't.
    const quick = createMemo(() => (sessions() ?? []).some(inUse))
    createEffect(() => {
      const timer = setInterval(() => setNow(clock()), quick() ? SECOND : 15 * SECOND)
      onCleanup(() => clearInterval(timer))
    })
    return dispose
  })
}

let followers = 0
let stop: (() => void) | null = null

/** In a page or a widget: follow the worker while it is on screen. */
export function useComputers(): void {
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

// ── Pictures ────────────────────────────────────────────────────────────────

/** The newest picture of each computer, by its session. */
const [pictures, setPictures] = createSignal<ReadonlyMap<string, Picture>>(new Map())
function saw(id: string, picture: Picture): void {
  const known = untrack(pictures).get(id)
  if (known && (known.at > picture.at || known.id === picture.id)) return
  setPictures((all) => new Map(all).set(id, picture))
}

async function look(id: string, maxAge: number): Promise<void> {
  try {
    const picture = readLook(await call(FN.look, { session_id: id, max_age_ms: maxAge }))
    if (picture) saw(id, picture)
  } catch {
    // The last one stays; the computer's own state says what is wrong.
  }
}

/** The screen of a computer as a picture, not older than `every` while it is on screen. */
export function usePicture(of: () => Session | undefined, every: number): Accessor<Picture | null> {
  const place = useContext(OnScreen)
  const id = createMemo(() => {
    const s = of()
    return s?.sees && place() && iii.env.visible && iii.env.online ? s.session : null
  })
  createEffect(() => {
    const open = id()
    if (!open) return
    void look(open, every)
    const timer = setInterval(() => void look(open, every), every)
    onCleanup(() => clearInterval(timer))
  })
  return () => pictures().get(of()?.session ?? '') ?? null
}

// ── Tasks ───────────────────────────────────────────────────────────────────

/** The run of a computer in full, read again when it moves on. */
export function useTask(of: () => Session | undefined): Accessor<Task | null> {
  const [task, setTask] = createSignal<Task | null>(null)
  // What it is about, as text: the same run at the same stage is read once.
  const moment = createMemo(() => {
    const s = of()
    return s?.run ? `${s.session} ${s.run.run} ${s.run.stage}` : null
  })
  createEffect(() => {
    if (!moment() || !iii.env.online) return void setTask(null)
    const id = untrack(of)?.session
    let gone = false
    onCleanup(() => {
      gone = true
    })
    call(FN.runStatus, { session_id: id ?? '' }).then(
      (raw) => gone || setTask(readTask(raw)),
      () => undefined,
    )
  })
  return task
}
