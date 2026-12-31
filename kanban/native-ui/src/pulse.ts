/**
 * What Pulse and the Timeline show: the worker's own picture of every project
 * or of one (`overview::get`), read while one of them is on screen and again
 * after what the bus says changed. And how many agents a project would have,
 * tried out before anything is changed.
 */

import {
  type Accessor,
  batch,
  createContext,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  IiiError,
  on,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { type AgentsChange, kanban, pause, type Which } from './api'
import { which } from './boards'
import { view } from './choices'
import { last, plural } from './format'
import { type Need, type Overview, type ProjectRow, partOf } from './overview'
import { type When, whenOf } from './progress'
import { alike, shared } from './read'
import { filters, heard, OFFLINE, onChange, online, onSwitch, readable, toast, unsure } from './state'

/** What stands for every project of the team's board; `''` stands for the ones of this machine's. No id is like it. */
const TEAM = '@team'
/** The key of the answer for every project of a board, the one on screen unless it says which. */
export const every = (board: Which = which()): string => (board === 'team' ? TEAM : '')

/** The last answer for each project looked at, and for all of a board (`every`): one that comes back is there at once. */
const [answers, setAnswers] = createSignal<ReadonlyMap<string, Overview>>(new Map())
/** The last read of the root's that failed, whose it was, and why. */
const [notRead, setNotRead] = createSignal<{ key: string; why: string } | null>(null)
/** The worker answers the board, but doesn't know this function. */
const [older, setOlder] = createSignal(false)

/** How many reads were begun: of two for the same thing the one begun later is right, whoever asked. */
let begun = 0
export const readsBegun = () => begun
/** Which read an answer that is kept came with. */
const readOf = new Map<string, number>()
/** The answer that came last for what is on screen, and which read it was. */
const [arrived, setArrived] = createSignal<{ key: string; read: Overview; turn: number } | null>(null)

export { arrived, older }

/** What `overview::get` says of a project it doesn't have. */
export const NOT_FOUND = /^project not found\b/
/** The project the worker said it doesn't have. */
const [gone, setGone] = createSignal<string | null>(null)
/** The project on screen isn't there any more. */
export const missing = () => !!gone() && gone() === subject()

const KEPT = 12
const MANY = 8
/** The answers a widget on Home stands on, by how many: they stay, however many others are read. */
const held = new Map<string, number>()
export function hold(key: string): () => void {
  held.set(key, (held.get(key) ?? 0) + 1)
  return () => {
    const n = (held.get(key) ?? 1) - 1
    if (n) held.set(key, n)
    else held.delete(key)
  }
}
/** What is known of a project, or of all of a board (`every`). */
export const known = (key: string): Overview | undefined =>
  answers().get(key) ?? partOf(answers().get(''), key) ?? partOf(answers().get(TEAM), key)

const NO_ZONE: Overview['offsets'] = [[0, 0]]

/** The project of a page of its own, whatever the root shows. */
export interface Own {
  id: string
  failed: Accessor<string | null>
  reading: Accessor<boolean>
}
/** Read while something is drawn or made; what a touch does finds nobody here. */
export const OwnProject = createContext<Own>()

/** The one project on screen, `''` for all of them or several, or null for the tickets of none. */
export const subject = (): string | null => {
  const own = useContext(OwnProject)
  if (own) return own.id
  const { projects } = filters()
  return projects.length === 1 ? projects[0] || null : ''
}
/** The key of the answer for what is on the root. */
const onRootKey = (): string | null => (subject() === null ? null : subject() || every())
const onRoot = createRoot(() => createMemo((): Overview | undefined => known(onRootKey() ?? every())))
/** The answer for what is on screen, or undefined until there is one. */
export const overview = (): Overview | undefined => {
  const own = useContext(OwnProject)
  return own ? known(own.id) : onRoot()
}
/** Why there is no newer answer, in words. */
export const failed = (): string | null => {
  const own = useContext(OwnProject)
  if (own) return own.failed()
  const it = notRead()
  return it && it.key === onRootKey() ? it.why : null
}
const reads = (key: string | null) => key !== null && key === onRootKey()
/** What is on screen is being read right now. */
export const reading = (): boolean => {
  const own = useContext(OwnProject)
  return own ? own.reading() : reads(onScreen.reading())
}
/** The days of an answer: the same object until the day or the zone changes. */
export function daysOf(of: () => Pick<Overview, 'offsets' | 'now'> | undefined): Accessor<When> {
  const days = createMemo<{ of: Overview['offsets']; it: When }>(
    (before) => {
      const o = of() ?? { offsets: NO_ZONE, now: Date.now() }
      const it = whenOf(o)
      return before.of === o.offsets && before.it.today === it.today ? before : { of: o.offsets, it }
    },
    { of: NO_ZONE, it: whenOf({ offsets: NO_ZONE, now: 0 }) },
  )
  return () => days().it
}
/**
 * The root's days; with no answer for it, as under a tab, any other says them as well. What day it is now the newest
 * one says: the root's isn't read while a tab is all there is.
 */
export const when = createRoot(() =>
  daysOf(() => {
    const all = [...answers().values()]
    const o = overview() ?? last(all)
    return o && { offsets: o.offsets, now: Math.max(...all.map((a) => a.now)) }
  }),
)
/** A project of the answer on screen. */
export const projectRow = (id: string | null | undefined): ProjectRow | undefined =>
  id ? overview()?.projects.find((p) => p.id === id) : undefined

/** What waits, the question that can be answered with a touch first. */
export function asksFirst(needs: readonly Need[]): Need[] {
  const first = needs.find((n) => n.kind === 'ask' && !n.more && n.ask?.items[0].options.length) ?? needs[0]
  return first ? [first, ...needs.filter((n) => n !== first)] : []
}

/** The milestone picked on a project's pages; undefined until one is, null for the whole project. */
const [pick, setPick] = createSignal<{ project: string; id: string | null } | null>(null)
export const pickedOf = (p: Pick<ProjectRow, 'id' | 'milestones'>): string | null | undefined => {
  const now = pick()
  if (now?.project !== p.id) return undefined
  return now.id === null || p.milestones.some((m) => m.id === now.id) ? now.id : undefined
}
export const pickMilestone = (project: string, id: string | null) => setPick({ project, id })

const keep = (key: string, value: Overview) => {
  const next = new Map(answers())
  const before = next.get(key)
  next.delete(key)
  next.set(key, shared(before, value))
  for (const old of next.keys()) if (next.size > KEPT && !held.has(old)) next.delete(old)
  setAnswers(next)
}

/** Pulse or the Timeline is on screen: pages that are this answer. The board and the list only take from it. */
export const watching = () => view() === 'pulse' || view() === 'timeline'

/** What each reader does with an answer for its key: also with one that another of them asked for. */
const readers = new Set<(key: string, read: Overview, turn: number) => void>()

/**
 * Keeps the answer for `keyOf()` (a project, all of a board, null for nothing to read): one read for a burst of
 * events, never two at once, and the newest one is the one that counts. `wait`: how long after the first event.
 */
export function reader(
  keyOf: () => string | null,
  came: (key: string, read: Overview, turn: number) => void,
  not: (err: unknown, key: string) => void,
  wait: () => number = () => (watching() ? 400 : 1200),
) {
  let turn = 0
  /** The last read of its own that failed: what was asked for before it says nothing of it. */
  let lost = 0
  /** What is being read; null: nothing is. */
  const [reading, setReading] = createSignal<string | null>(null)
  const busy = () => untrack(reading) !== null
  let again = false
  let timer: number | undefined
  const heardOf = (key: string, answer: Overview, its: number) => {
    if (untrack(keyOf) === key && its > lost) came(key, answer, its)
  }
  readers.add(heardOf)
  const read = async (): Promise<void> => {
    const key = keyOf()
    if (key === null) return
    const mine = ++begun
    turn = mine
    setReading(key)
    again = false
    try {
      // Not followed: a page asks for this where it draws, and would ask again at each answer.
      const before = untrack(answers).get(key)
      const all = key === '' || key === TEAM
      const answer = await kanban.overview(all ? null : key, undefined, before, key === TEAM ? 'team' : 'local')
      // Of many projects, what the screens make of them is a step of its own.
      if (answer.projects.length > MANY) await pause()
      // A widget and a page read the same thing: what was asked for later is already here.
      if (mine === turn && mine > (readOf.get(key) ?? 0))
        batch(() => {
          readOf.set(key, mine)
          keep(key, answer)
          setOlder(false)
          came(key, answer, mine)
          for (const hears of readers) if (hears !== heardOf) hears(key, answer, mine)
        })
    } catch (err) {
      if (mine === turn && mine > (readOf.get(key) ?? 0)) {
        lost = mine
        not(err, key)
      }
    } finally {
      if (mine === turn) {
        setReading(null)
        if (again) soon()
      }
    }
  }
  const soon = (): void => {
    if (busy()) again = true
    // A worker that doesn't know the question won't learn it: a new one brings its own screens.
    if (busy() || timer !== undefined || older()) return
    timer = setTimeout(() => {
      timer = undefined
      void read()
    }, wait())
  }
  /** Something may have been missed: read at once, or after the read that is on its way. */
  const anew = () => (busy() ? soon() : void read())
  return { read, soon, anew, reading, end: () => readers.delete(heardOf) }
}

/** What is being tried out was worked out from what there was before. */
const tryAgain = (key: string, read: Overview) => {
  const t = trialOf(key)
  const limit = read.projects[0]?.limit
  if (t) limit ? tryAgents(key, t.agents, limit) : endTrial()
}

const onScreen = reader(
  onRootKey,
  (key, read, turn) => {
    setNotRead(null)
    setGone(null)
    setArrived({ key, read, turn })
    tryAgain(key, read)
  },
  (err, key) =>
    batch(() => {
      const unknown = err instanceof IiiError && err.code === 'function_not_found'
      const none = NOT_FOUND.test(readable(err))
      setOlder(unknown)
      setGone(none ? key : null)
      setNotRead(unknown || none ? null : { key, why: readable(err) })
    }),
)
export const readPulse = onScreen.read
onSwitch(() => {
  setNotRead(null)
  setGone(null)
  endTrial()
})

/** Who reads again what the events change, or a write of this app did. */
const followers = new Set<() => Promise<void>>()
const follows = (read: () => Promise<void>, soon: () => void): (() => void) => {
  const off = onChange(soon)
  // One for each who follows: a root that takes the place of another is there before that one goes.
  const mine = () => read()
  followers.add(mine)
  return () => {
    off()
    followers.delete(mine)
  }
}
/** Everything that is followed, after a write. */
export const readAgain = (): Promise<unknown> => Promise.all([...followers].map((read) => read()))

/** Follows the board while the app is on screen. */
export const followPulse = (): (() => void) => follows(onScreen.read, onScreen.soon)

/** Keeps the answer for the project of a page of its own, or for all of a board (`every`). */
export function followProject(id: string) {
  let live = true
  const [failed, setFailed] = createSignal<string | null>(null)
  const { read, soon, anew, reading, end } = reader(
    () => (live ? id : null),
    (key, answer) => {
      setFailed(null)
      tryAgain(key, answer)
    },
    // A ticket without it says less, and works.
    (err) => live && setFailed(readable(err)),
  )
  void read()
  const off = follows(read, soon)
  // Seen again, or online again: what changed meanwhile nobody said.
  createEffect(on(heard, (times) => times && anew(), { defer: true }))
  onCleanup(() => {
    live = false
    off()
    end()
  })
  return { read, failed, reading: () => reading() !== null }
}
/** What is known of one project, on screen or not. */
export const projectAt = (id: string | null | undefined): ProjectRow | undefined =>
  id ? known(id)?.projects.find((p) => p.id === id) : undefined

/** The day went by with the app open: every date is told from today. */
export function turnDay(now: number): void {
  if (answers().size && when().calendar.day(now) !== when().today) void readAgain()
}

// ── Agents at once ──────────────────────────────────────────────────────────

/** Another number of agents for a project: nothing has changed yet. */
export interface Trial {
  project: string
  agents: number
  /** What the worker says of it; null until it has. */
  answer: Overview | null
  change: AgentsChange | null
  /** Why it can't be that many. */
  refused: string | null
}

const [trial, setTrial] = createSignal<Trial | null>(null)
const [changing, setChanging] = createSignal(false)
let trying: number | undefined
let attempt = 0

/** The trial for `project`, unless it is of another one. */
export const trialOf = (project: string): Trial | null => {
  const t = trial()
  return t?.project === project ? t : null
}
export { changing }

/** The project as it is, or as it would be with the agents tried. */
export const tried = (p: ProjectRow): ProjectRow => trialOf(p.id)?.answer?.projects[0] ?? p

export function endTrial(): void {
  attempt++
  clearTimeout(trying)
  setTrial(null)
}

/** Shows what the project would be with `agents` at once; with the number it has, the trial is over. */
export function tryAgents(project: string, agents: number, now: number): void {
  if (agents < 1 || agents > 99) return
  if (agents === now) {
    endTrial()
    return
  }
  if (!online()) {
    toast(OFFLINE, 'error')
    return
  }
  const before = trialOf(project)
  const mine = ++attempt
  setTrial({
    project,
    agents,
    answer: before?.answer ?? null,
    change: before?.agents === agents ? before.change : null,
    refused: null,
  })
  clearTimeout(trying)
  // A few touches on the sign are one question.
  trying = setTimeout(async () => {
    const say = (said: Partial<Trial>) => {
      const t = trialOf(project)
      if (mine === attempt && t) setTrial({ ...t, ...said })
    }
    try {
      const [answer, change] = await Promise.all([
        kanban.overview(project, agents),
        kanban.agentsOf(project, agents, true),
      ])
      say({ answer, change })
    } catch (err) {
      say({ answer: null, refused: readable(err) })
    }
  }, 250)
}

/** Lets `agents` work on the project, as `read` said the rules would change; resolves with whether it was done. */
export async function letAgents(project: string, agents: number, read: AgentsChange): Promise<boolean> {
  if (changing()) return false
  setChanging(true)
  const still = () => {
    const t = trialOf(project)
    return t?.agents === agents ? t : null
  }
  try {
    // Somebody else can change the rules while the person reads them.
    const now = await kanban.agentsOf(project, agents, true)
    if (!alike(now.rules, read.rules)) {
      const t = still()
      if (t) setTrial({ ...t, change: now })
      toast('The rules changed while you were reading them. Nothing was changed: look again', 'error')
      return false
    }
    try {
      await kanban.agentsOf(project, agents, false)
    } catch (err) {
      if (!unsure(err)) throw err
      // Nobody said whether it was done: how many there are says it.
      const now = await kanban.agentsOf(project, agents, true).catch(() => null)
      if (now?.from !== agents) {
        // It can still come: only what there is now is known.
        const said = now ? `It has ${plural(now.from, 'agent')} now` : "It isn't known whether the agents changed"
        toast(`${said}. ${readable(err)}`, 'error')
        return false
      }
    }
    await readAgain()
    if (still()) endTrial()
    return true
  } catch (err) {
    toast(`Couldn't change it: ${readable(err)}`, 'error')
    return false
  } finally {
    setChanging(false)
  }
}
