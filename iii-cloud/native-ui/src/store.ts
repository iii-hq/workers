/**
 * What the pages share: one reading of each thing, kept fresh while somebody
 * looks at it. A page asks for what it shows (`useRead`), and asking is all
 * it does: the same question from two places is one call, at most four are on
 * their way at once, and nothing is read when nobody is looking.
 *
 * Every reading names its team and its environment. The project the worker's
 * own page has in use is never asked for and never changed.
 */

import {
  type Accessor,
  batch,
  createContext,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
  useContext,
  usePage,
} from '@iii-dev/native-ui'
import { type Feed, type Free, freeOf, type Given, type Hand, isOpen, readFeed, readGiven } from './model/agents'
import {
  type Act,
  type Bars,
  type Changes,
  type Commit,
  type Deployment,
  type Env,
  type FileInTwo,
  type Group,
  type Line,
  type Look,
  list,
  obj,
  type Preview,
  type Project,
  readActivity,
  readChanges,
  readCommits,
  readDeployment,
  readDeployments,
  readFile,
  readGroups,
  readHandoffs,
  readLook,
  readPreview,
  readStats,
  readSummary,
  readTraffic,
  readUsage,
  readVitals,
  type Stats,
  type Summary,
  str,
  type Team,
  type Usage,
  type Vitals,
} from './model/api'
import { type Repo, readRepos } from './model/begin'
import {
  dayOf,
  type Fresh,
  freshOf,
  isClose,
  isCounted,
  LOST,
  laterIn,
  type Serves,
  type State,
  servesOf,
  stateOf,
  sum,
} from './model/day'
import { isShut, readSaidLog, type SaidLog } from './model/logs'
import { readLines, readTally, type Tally } from './model/logs-lines'
import { backOf, type Head, headline, isOver, type Known, type Need } from './model/needs'
import { reuse, sameList, sameMap } from './model/same'
import { turn } from './model/turn'
import { type Crossing, crossing, type Review, readReview } from './model/up'
import { readValues, type Values } from './model/values'
import { aheadOf, type Ready } from './model/versions'
import { DAY, isMissing, MINUTE, Refusal, SECOND } from './model/words'

export const FN = {
  status: 'iii-cloud::status',
  api: 'iii-cloud::api',
  write: 'iii-cloud::api::write',
  connect: 'iii-cloud::connect',
  promote: 'iii-cloud::promote',
  provide: 'iii-cloud::secret::provide',
  handoff: 'iii-cloud::handoff',
  handoffs: 'iii-cloud::handoffs',
  brief: 'iii-cloud::handoff::brief',
  reach: 'iii-cloud::handoff::reach',
  stop: 'iii-cloud::handoff::stop',
  feed: 'iii-cloud::agent::feed',
  answer: 'iii-cloud::agent::answer',
  clone: 'iii-cloud::clone',
  said: 'iii-cloud::logs::said',
  changes: 'iii-cloud::version::changes',
  file: 'iii-cloud::version::file',
  copy: 'iii-cloud::handoff::changes',
  copyFile: 'iii-cloud::handoff::file',
  values: 'iii-cloud::values',
  follow: 'iii-cloud::stream::follow',
  unfollow: 'iii-cloud::stream::unfollow',
  onChange: 'iii-cloud::on-change',
  onStream: 'iii-cloud::on-stream',
} as const

// ── Who looks ───────────────────────────────────────────────────────────────

/** Whether the calling view is on screen: not under another page. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
interface Card {
  root: boolean
  at: number
}
const [pages, setPages] = createSignal<readonly Card[]>([])
/**
 * Whether one of the others is over it, as far as that can be told: the app says which pages there are and not how they
 * lie, and it opens a widget's page before the root under it. The root is under any other; of the others, the one that
 * came later is over the one before, but where they came together (the app brings back what was open, in any order).
 * With two roots the app is open in two places, and which page is in which isn't said. In doubt it reads: a page that
 * waits for ever for what nobody asks is worse than one that reads unseen.
 */
const isUnder = (me: Card, all: readonly Card[]): boolean =>
  all.filter((p) => p.root).length < 2 &&
  all.some((p, i) => p !== me && !p.root && (me.root || (i > all.indexOf(me) && p.at - me.at > SECOND)))

/** In a page: whether no other is over it. */
export function usePlace(): Accessor<boolean> {
  const me = { root: usePage().name === 'root', at: Date.now() }
  setPages((all) => [...all, me])
  onCleanup(() => setPages((all) => all.filter((page) => page !== me)))
  return () => !isUnder(me, pages())
}

/** What is in front now, to know later whether it still is: what was opened or closed since is over it, or under. */
export const inFront = (): readonly unknown[] => pages().filter((page, _, all) => !isUnder(page, all))

/** On Home nobody waits for an answer: what a widget looks at is asked as rarely as Home needs it. */
export const Calmly = createContext(false)
/** What says whether somebody is needed; the rest of a widget may be five minutes old. */
const NEWS = /^(look|handoffs|summary)/
const calm = (ask: Ask<unknown>): number => Math.max(ask.every, NEWS.test(ask.key) ? MINUTE : 5 * MINUTE)

/** This device's present, moved on with every reading: what is written relative to it is a minute late at most. */
const [now, setNow] = createSignal(Date.now())

export { now }
/** Keeps it going while `on` where nothing is read: how old something is grows by itself. */
export function useClock(on: () => boolean): void {
  // Only whether: what `on` is told by may itself follow the clock, and would start this over at each beat.
  const going = createMemo(() => on() && iii.env.visible)
  createEffect(() => {
    if (!going()) return
    const beat = setInterval(() => setNow(Date.now()), MINUTE)
    onCleanup(() => clearInterval(beat))
  })
}

// ── Reading ─────────────────────────────────────────────────────────────────

/** One question to the worker. Two with the same key are the same question. */
export interface Ask<T> {
  key: string
  /** How old an answer may be while somebody looks at it. */
  every: number
  run: () => Promise<T>
}

/** What is known of it: an older value stays when a newer reading fails, and says since when. */
export interface Kept<T> {
  value: T | null
  at: number | null
  error: Error | null
}
const NOTHING: Kept<never> = { value: null, at: null, error: null }
/** What was answered: null where it can't be read, undefined until then. */
export const answerOf = <T>(k: Kept<T> | undefined): T | null | undefined => k?.value ?? (k?.error ? null : undefined)
/**
 * Whether what is held waits for what the page still reads of it, and not for ever: a person in trouble goes on without
 * it, and is told that it isn't known. `what`: what is being read, each by a name of its own; nothing: all of it is.
 */
export function useWait(what: () => string | false | null | undefined, most = 10 * SECOND): Accessor<boolean> {
  const it = createMemo(what)
  const [over, setOver] = createSignal<unknown>(null)
  createEffect(() => {
    const that = it()
    if (!that) return
    const end = setTimeout(() => setOver(that), most)
    onCleanup(() => clearTimeout(end))
  })
  return () => !!it() && over() !== it()
}

interface Entry {
  ask: Ask<unknown>
  /** Each of its parts is followed by itself: a reading that says the same moves only how old it is. */
  kept: Kept<unknown>
  answered: (value: unknown) => void
  refused: (error: Error) => void
  /** Who looks at it now, and how many of them from a page. */
  watchers: number
  pages: number
  /** Asked and not back yet. */
  busy: boolean
  /** When it was last tried, epoch ms. */
  tried: number
  /** How many times in a row it failed. */
  failed: number
  /** How many times in a row the worker didn't have it. */
  missing: number
  /** The last reading that began before something newer was told. */
  past: number
}
const entries = new Map<string, Entry>()
/** iii cloud answers a person's few questions at a time: thirty projects wait their turn. */
const AT_ONCE = 4
/** What nobody looked at for so long is let go. */
const KEPT = 200
let flying = 0
/** How many readings were begun. */
let readings = 0
let timer: ReturnType<typeof setTimeout> | undefined
const queue: Entry[] = []

function entryOf<T>(ask: Ask<T>): Entry {
  let e = entries.get(ask.key)
  if (!e) {
    const [value, setValue] = createSignal<unknown>(null)
    const [at, setAt] = createSignal<number | null>(null)
    const [error, setError] = createSignal<Error | null>(null)
    e = {
      ask,
      kept: {
        get value() {
          return value()
        },
        get at() {
          return at()
        },
        get error() {
          return error()
        },
      },
      answered: (next) =>
        batch(() => {
          setValue((old: unknown) => reuse(old, next))
          setAt(Date.now())
          setError(null)
        }),
      refused: setError,
      watchers: 0,
      pages: 0,
      busy: false,
      tried: 0,
      failed: 0,
      missing: 0,
      past: 0,
    }
    entries.set(ask.key, e)
    if (entries.size > KEPT)
      for (const [k, old] of entries) if (!old.watchers && !old.busy && old !== e) entries.delete(k)
  }
  e.ask = ask
  return e
}

/** When it is asked again: a failure waits longer each time, up to five minutes. */
const dueAt = (e: Entry): number =>
  e.tried +
  (e.missing === 1
    ? 2.5 * SECOND
    : e.failed && e.pages
      ? Math.min(5 * MINUTE, 5 * SECOND * 2 ** (e.failed - 1))
      : e.failed
        ? Math.min(5 * MINUTE, MINUTE * e.failed)
        : e.pages
          ? e.ask.every
          : calm(e.ask))

function fly(): void {
  while (flying < AT_ONCE && queue.length) {
    const e = queue.shift() as Entry
    if (!e.watchers) {
      e.busy = false
      continue
    }
    flying++
    e.tried = Date.now()
    const nth = ++readings
    e.ask
      .run()
      // What comes together is drawn one after the other, each in a step of its own: no step grows with how much came.
      .finally(turn)
      .then(
        (value) => {
          e.failed = 0
          e.missing = 0
          if (nth > e.past) e.answered(value)
        },
        (error: unknown) => {
          e.missing = isMissing(error) ? e.missing + 1 : 0
          // Between a worker's leaving and the app's word of it nothing is there: it is asked once more before that is said.
          if (e.missing === 1) return
          // A function that was never there comes only with another worker; one that was comes back with the same.
          const gone = e.missing > 0 && e.kept.at !== null
          e.failed = e.missing && !gone ? 7 : e.failed + 1
          e.refused(gone ? new Refusal('function_gone', '') : error instanceof Error ? error : new Error(String(error)))
        },
      )
      .finally(() => {
        flying--
        e.busy = false
        setNow(Date.now())
        fly()
        plan()
      })
  }
}

/** Asks for what is due, and wakes again for what comes next. */
function plan(): void {
  clearTimeout(timer)
  if (!untrack(() => iii.env.online)) return
  const t = Date.now()
  let next = Number.POSITIVE_INFINITY
  for (const e of entries.values()) {
    if (!e.watchers || e.busy) continue
    if (dueAt(e) <= t) {
      e.busy = true
      queue.push(e)
    } else next = Math.min(next, dueAt(e))
  }
  fly()
  if (next < Number.POSITIVE_INFINITY) timer = setTimeout(plan, Math.max(SECOND, next - t))
}

let away = false
/** The worker is there again, and may be another one: what it didn't have is asked for at once. */
function backAgain(): void {
  away = false
  for (const e of entries.values()) if (e.missing) e.tried = e.failed = e.missing = 0
}
/** Reads it again now, whatever its age: `of` says which. */
export function again(of: (key: string) => boolean = () => true): void {
  for (const e of entries.values()) {
    if (!of(e.ask.key)) continue
    e.tried = 0
    e.failed = 0
  }
  plan()
}
/** What it is now, by who just changed it: a reading that began before that is from before, whenever it comes. */
export function told(key: string, value: unknown): void {
  const e = entries.get(key)
  if (!e) return
  e.past = readings
  e.answered(value)
}
/** Everything about an environment. */
export const againEnv = (envId: string): void => again((key) => key.includes(envId) || key.startsWith('summary'))

/** The answers of several questions: whoever reads one follows that one only. */
export interface Answers<T> {
  get: (key: string) => Kept<T> | undefined
  values: () => Kept<T>[]
}

/** What several questions answer, kept fresh while the calling view is on screen. */
export function useReads<T>(asks: Accessor<readonly Ask<T>[]>): Accessor<Answers<T>> {
  const onScreen = useContext(OnScreen)
  const page = useContext(Calmly) ? 0 : 1
  const looking = createMemo(() => iii.env.visible && onScreen())
  const keys = createMemo(
    () => asks(),
    [],
    // The same questions, whatever array they came in: nothing to do.
    {
      equals: (a: readonly Ask<T>[], b: readonly Ask<T>[]) =>
        a.length === b.length && a.every((x, i) => x.key === b[i].key),
    },
  )
  createEffect(() => {
    if (!looking()) return
    const mine = keys().map((ask) => entryOf(ask))
    for (const e of mine) {
      e.watchers++
      e.pages += page
    }
    // Coming back shows what was there with its age, and asks for what grew old meanwhile.
    if (Date.now() - untrack(now) > MINUTE) setNow(Date.now())
    untrack(plan)
    onCleanup(() => {
      for (const e of mine) {
        e.watchers--
        e.pages -= page
      }
    })
  })
  createEffect(() => {
    if (!iii.env.online) away = true
    else if (away) backAgain()
    if (iii.env.online && looking()) untrack(plan)
  })
  return createMemo(() => {
    const mine = new Map(keys().map((ask) => [ask.key, entryOf(ask)]))
    return {
      get: (key) => mine.get(key)?.kept as Kept<T> | undefined,
      values: () => [...mine.values()].map((e) => e.kept as Kept<T>),
    }
  })
}

/** What one question answers; null asks nothing. */
export function useRead<T>(ask: Accessor<Ask<T> | null>): Accessor<Kept<T>> {
  const all = useReads<T>(() => {
    const one = ask()
    return one ? [one] : []
  })
  return () => {
    const key = ask()?.key
    return (key ? all().get(key) : undefined) ?? NOTHING
  }
}

/**
 * What is read of an environment, as a person calls it. What isn't here is told of in its own place. How its workers
 * are comes with the projects: these two are only what else is told of them.
 */
const PARTS: Record<string, string> = {
  traffic: 'how many requests it had',
  vitals: 'when its workers restarted',
  usage: 'how much memory they use',
  machines: 'its machines',
  groups: 'its machines',
  deployments: 'its deploys',
  history: 'its deploys',
  log: 'its log',
  said: 'its log',
  problems: 'its log',
  values: 'its values',
  variables: 'its values',
  config: 'its settings',
  settings: 'its settings',
  commits: 'its commits',
  handoffs: 'the agents',
}
/** Without an answer these say it in their own place, or there is none to have. */
const TOLD_THERE = /^(log|said|problems|commits|handoffs)$/
export interface Lost {
  parts: readonly string[]
  /** What is here of them is as old as this, or newer; null: nothing is. */
  at: number | null
}
/** Whether what is kept is no news any more: it can't be read for some minutes. */
export const isLost = (k: Kept<unknown>): boolean => !!k.error && k.at !== null && now() - k.at > LOST
/** Which of them a page tells: `every`: also what never answered; `aside`: how it runs isn't what that page is about. */
export interface Telling {
  every?: boolean
  aside?: boolean
}
/** What the pages on screen read of these and can't for some minutes. */
export function useLost(world: World, ids: () => readonly string[], tell: Telling): Accessor<Lost | null> {
  return createMemo(
    () => {
      now()
      const [parts, times] = [new Set<string>(), [] as number[]]
      for (const { ask, kept, pages } of entries.values()) {
        const [kind, id] = ask.key.split(' ')
        if (!pages || !kept.error || !PARTS[kind] || (id && !ids().includes(id))) continue
        if (tell.aside && /^(traffic|vitals|handoffs)$/.test(kind)) continue
        if (kept.at === null ? !tell.every || TOLD_THERE.test(kind) : !isLost(kept)) continue
        const e = world.env(id)
        // Where its own day is shown (`every`) the projects count them too: only how long each took isn't known then.
        const all = kind === 'traffic' && !!tell.every && !!e && world.bars(e, kept as Kept<Bars>) !== kept.value
        if (!all) parts.add(PARTS[kind])
        if (kind === 'traffic') parts.add('how fast it answers')
        if (kept.at !== null) times.push(kept.at)
      }
      return parts.size ? { parts: [...parts], at: times.length ? Math.min(...times) : null } : null
    },
    null,
    { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) },
  )
}

// ── The questions ───────────────────────────────────────────────────────────

/** A route of iii cloud's; its refusal comes as one. */
export async function cloud(path: string, query: JsonObject = {}): Promise<unknown> {
  return answered(await iii.call(FN.api, { method: 'GET', path, query }, { timeoutMs: 20_000 }))
}
export function answered(raw: unknown): unknown {
  const o = obj(raw)
  const status = typeof o?.status === 'number' ? o.status : 0
  if (status >= 200 && status < 300) return o?.body ?? null
  const error = obj(obj(o?.body)?.error) ?? obj(o?.body)
  throw new Refusal(str(error?.code) ?? `HTTP_${status}`, str(error?.message) ?? 'iii cloud gave no reason', status)
}

/** An answer that can't be read is a failure, never an empty screen. */
export const sure = <T>(read: Reader<T>, raw: unknown): T => {
  const value = read(raw)
  if (value === null) throw new Refusal('UNREADABLE', 'iii cloud answered something this version can’t read')
  return value
}
type Reader<T> = (raw: unknown) => T | null
/** One page of iii cloud as it is now, for whoever is about to change something. */
export const readNow = async <T>(read: Reader<T>, path: string, query?: JsonObject): Promise<T> =>
  sure(read, await cloud(path, query))
/** What one page of iii cloud answers, as it is. */
export const cloudAsk = <T>(key: string, every: number, path: string, read: Reader<T>, query?: JsonObject): Ask<T> => ({
  key,
  every,
  run: () => readNow(read, path, query),
})
/** A function of the worker, with as long as a change may take. */
export const ask = (fn: string, payload: JsonObject, seconds = 30): Promise<unknown> =>
  iii.call(fn, payload, { timeoutMs: seconds * SECOND })
/** With what a page reads by itself: the worker opens no env file for it that 1Password would ask the person about. */
export const ALONE = { unasked: true } as const
/**
 * The environments in whose log a page's own reading left a pipe shut. Only noted, and followed by nobody: a page's
 * reading never makes another. The next one of who has that log open is theirs, and opens it.
 */
export const shut = new Set<string>()
export const noteShut = (id: string, why: string | null): unknown => (isShut(why) ? shut.add(id) : shut.delete(id))
/** What a function of the worker answers. */
const workerAsk = <T>(
  key: string,
  every: number,
  fn: string,
  body: JsonObject,
  read: Reader<T>,
  seconds = 15,
): Ask<T> => ({
  key,
  every,
  run: async () => sure(read, await ask(fn, body, seconds)),
})

export const envPath = (e: Pick<Env, 'teamId' | 'id'>): string => `/teams/${e.teamId}/environments/${e.id}`
type Place = Pick<Env, 'teamId' | 'id'>

const lookAsk: Ask<Look> = workerAsk('look', 30 * SECOND, FN.status, {}, readLook)
/** The ones that are over too, for what they did is looked at after them: the newest sixty or so, as the worker keeps them. */
export const handoffsAsk: Ask<readonly Hand[]> = workerAsk('handoffs', 30 * SECOND, FN.handoffs, {}, readHandoffs)
/** Whether it was the one signed in here, by what iii cloud's record says of who did it; where nobody knows who is, it was. */
export function isMine(person: string | null, byKey: boolean): boolean {
  const look = entries.get(lookAsk.key)?.kept.value as Look | null | undefined
  return look?.key ? byKey : !look?.me || person === look.me
}
/** Who is signed in, by id; null: nobody is, or it isn't read yet. */
export function useWho(): Accessor<string | null> {
  const look = useRead<Look>(() => lookAsk)
  return () => (look().value?.sign === 'in' && look().value?.me) || null
}
/** What it was given: written once, when it was handed over. */
export const givenAsk = (id: string): Ask<{ given: Given | null }> => ({
  key: `given ${id}`,
  every: 10 * MINUTE,
  run: async () => ({ given: readGiven(await iii.call(FN.brief, { handoff_id: id }, { timeoutMs: 20_000 })) }),
})
/** Read on this computer, and not from iii cloud: often while it is at work. */
export const feedAsk = (id: string): Ask<Feed> =>
  workerAsk(`feed ${id}`, 5 * SECOND, FN.feed, { handoff_id: id }, readFeed)
/** The newest time iii cloud told of each team, and when that was heard here: by the stopwatch, no clock is asked. */
const heard = new Map<string, { said: number; at: number }>()
const sinceHeard = (team: Team) => (said: number) => {
  const [had, at] = [heard.get(team.id), performance.now()]
  if (had && said <= had.said) return at - had.at
  heard.set(team.id, { said, at })
  return 0
}
const summaryAsk = (team: Team): Ask<Summary> =>
  cloudAsk(
    `summary ${team.id}`,
    30 * SECOND,
    `/teams/${team.id}/projects/summary`,
    (raw) => readSummary(raw, team, sinceHeard(team)),
    { period: '24h' },
  )
/** Counted every five minutes: asked no oftener than every one. */
export const trafficAsk = (e: Place, every = MINUTE): Ask<Bars> =>
  cloudAsk(`traffic ${e.id}`, every, `${envPath(e)}/traffic`, readTraffic, { period: '24h' })
export const vitalsAsk = (e: Place): Ask<Vitals> =>
  cloudAsk(`vitals ${e.id}`, 30 * SECOND, `${envPath(e)}/health`, readVitals)
export const deploymentsAsk = (e: Place): Ask<readonly Deployment[]> =>
  cloudAsk(`deployments ${e.id}`, MINUTE, `${envPath(e)}/deployments`, readDeployments)
/** Five pages at most: a hundred versions, or four weeks of them. */
const PAGES = 5
/** The versions of four weeks, or of as many pages as that takes: the newest ones come oftener with `deploymentsAsk`. */
export const historyAsk = (e: Place): Ask<readonly Deployment[]> => ({
  key: `history ${e.id}`,
  every: 5 * MINUTE,
  run: async () => {
    const all: Deployment[] = []
    let cursor: string | null = null
    for (let page = 0; page < PAGES; page++) {
      const answer = obj(await cloud(`${envPath(e)}/deployments`, cursor ? { cursor } : {}))
      all.push(...sure(readDeployments, answer))
      cursor = str(answer?.next_cursor)
      if (!cursor || (all[all.length - 1]?.createdAt ?? 0) < Date.now() - 28 * DAY) break
    }
    return all
  },
})
export const statsAsk = (e: Place): Ask<Stats> =>
  cloudAsk(`stats ${e.id}`, 5 * MINUTE, `${envPath(e)}/deployments/stats`, readStats, { period: '30d' })
/** One version, as it is on its way; seldom once it is over. */
export const deploymentAsk = (e: Place, id: string, moving: boolean): Ask<Deployment> =>
  cloudAsk(
    `deployment ${e.id} ${id}`,
    moving ? 5 * SECOND : 5 * MINUTE,
    `${envPath(e)}/deployments/${id}`,
    readDeployment,
  )
/** What was said while a version was made: its build, its release, its workers. */
export const wordsAsk = (e: Place, id: string, moving: boolean): Ask<readonly Line[]> =>
  cloudAsk(`log of ${e.id} ${id}`, moving ? 5 * SECOND : 5 * MINUTE, `${envPath(e)}/logs`, readLines, {
    deployment_id: id,
  })
/** Seven days by two hours: what a version served that is older than a day. */
export const weekAsk = (e: Place): Ask<Bars> =>
  cloudAsk(`traffic7d ${e.id}`, 10 * MINUTE, `${envPath(e)}/traffic`, readTraffic, { period: '7d' })
/** Two versions never change: read once while somebody looks. */
export const changesAsk = (e: Place, from: string, to: string): Ask<Changes> =>
  workerAsk(
    `changes ${e.id} ${from} ${to}`,
    DAY,
    FN.changes,
    { environment_id: e.id, from, to, ...ALONE },
    readChanges,
    60,
  )
export const fileAsk = (e: Place, path: string, from: string, to: string): Ask<FileInTwo> =>
  workerAsk(`file ${e.id} ${from} ${to} ${path}`, DAY, FN.file, { environment_id: e.id, path, from, to }, readFile, 60)
/** What an agent changed in its own copy, before any of it is a version: read again when its list says that it went on. */
export const copyOf = (h: Hand) => {
  const of = `${h.handoff} ${h.changed?.count} ${h.changed?.added} ${h.changed?.removed}`
  const every = isOpen(h) ? MINUTE : DAY
  const its = { handoff_id: h.handoff }
  return {
    changes: workerAsk(`copy ${of}`, every, FN.copy, { ...its, ...ALONE }, readChanges, 60),
    file: (path: string): Ask<FileInTwo> =>
      workerAsk(`copy file ${of} ${path}`, every, FN.copyFile, { ...its, path }, readFile, 60),
  }
}
export const previewAsk = (e: Place, id: string): Ask<Preview> =>
  cloudAsk(`preview ${e.id} ${id}`, MINUTE, `${envPath(e)}/deployments/${id}/rollback`, readPreview)
export const usageAsk = (e: Place): Ask<Usage> =>
  cloudAsk(`usage ${e.id}`, MINUTE, `${envPath(e)}/machines/usage`, readUsage)
export const groupsAsk = (e: Place): Ask<readonly Group[]> =>
  cloudAsk(`groups ${e.id}`, MINUTE, `${envPath(e)}/machines`, readGroups)
export const commitsAsk = (e: Place): Ask<readonly Commit[]> =>
  cloudAsk(`commits ${e.id}`, 2 * MINUTE, `${envPath(e)}/commits`, readCommits)
/**
 * Names, and what a variable is worth; of a secret only whether it is there. The worker reads several things for one
 * answer. Nothing of the files here is shown.
 */
export const valuesAsk = (e: Place, can = true): Ask<Values> => {
  const asks = workerAsk(`values ${e.id}`, 5 * MINUTE, FN.values, { environment_id: e.id, ...ALONE }, readValues, 30)
  return can ? asks : { ...asks, run: () => Promise.reject(new Refusal('function_not_found', '', 0)) }
}
/** What a commit would need and change there. It is a heavy question: once every five minutes at most, by the commit. */
export const planAsk = (e: Place, sha: string): Ask<Review | null> => ({
  key: `plan ${e.id} ${sha}`,
  every: 5 * MINUTE,
  run: async () => readReview(await cloud(`${envPath(e)}/plan`, { commit: sha })),
})
/** The repositories a team's iii cloud sees, each with its compose files. It reads them all on GitHub. */
export const reposAsk = (teamId: string): Ask<readonly Repo[]> =>
  cloudAsk(`repos ${teamId}`, 5 * MINUTE, `/teams/${teamId}/github/repositories`, (raw) => readRepos(raw, teamId))
export const activityAsk = (p: Pick<Project, 'teamId' | 'id'>): Ask<readonly Act[]> =>
  cloudAsk(`activity ${p.id}`, 2 * MINUTE, `/teams/${p.teamId}/projects/${p.id}/activity`, readActivity)
export const problemsAsk = (e: Place, from: number, to: number): Ask<Tally> =>
  cloudAsk(`problems ${e.id} ${from}`, MINUTE, `${envPath(e)}/logs/histogram`, readTally, {
    since: new Date(from).toISOString(),
    until: new Date(to).toISOString(),
  })

/** What the log said between two moments: once each where the worker folds them, else line by line. */
export type LogThen = { kind: 'said'; page: SaidLog } | { kind: 'lines'; lines: readonly Line[] }
export const logAsk = (e: Place, from: number, to: number, folds: boolean): Ask<LogThen> => ({
  key: `log ${e.id} ${from} ${to}`,
  every: MINUTE,
  run: async () => {
    const span = { from: new Date(from).toISOString(), to: new Date(to).toISOString() }
    if (folds) {
      const page = readSaidLog(
        await iii.call(FN.said, { environment_id: e.id, ...span, ...ALONE }, { timeoutMs: 20_000 }),
      )
      if (page) {
        noteShut(e.id, page.unhidden)
        return { kind: 'said', page }
      }
    }
    return {
      kind: 'lines',
      lines: sure(readLines, await cloud(`${envPath(e)}/logs`, { since: span.from, until: span.to })),
    }
  },
})

// ── What every page starts from ─────────────────────────────────────────────

/** The projects, the agents and the sign-in, as the pages see them. */
export interface World {
  look: Accessor<Kept<Look>>
  /** Whether everything there is to read answered, or said why not. */
  ready: Accessor<boolean>
  projects: Accessor<readonly Project[]>
  envs: Accessor<readonly Env[]>
  env: (id: string | null | undefined) => Env | undefined
  agents: Accessor<readonly Hand[]>
  /** The ones that may act on production, whichever screen let them, then the ones that could in the last day. */
  free: Accessor<readonly Free[]>
  /** The teams that couldn't be read, or whose reading is old. */
  silent: Accessor<readonly { team: Team; at: number | null; error: Error }[]>
  /** What isn't in all this, or is older than it may be, by the name a person knows it by; `at`: when it was read. */
  unread: Accessor<readonly { name: string; at: number | null }[]>
  /** Whether the worker says that it has a function (`status.can`): what it doesn't name has no button. */
  can: (fn: string) => boolean
  /** Whether a problem of an environment can be handed over: the worker has it since it lists the hand-offs. */
  canHand: Accessor<boolean>
  known: (envId: string) => Known
  /** Its day as it is best known; `own`: its own reading, where a page has one of an environment that isn't in here. */
  bars: (e: Env, own?: Kept<Bars>) => Bars
  /** The one whose problem came back there: until it is taken up, a day of it was well, or this device put it away. */
  back: (e: Env) => Hand | null
  state: (e: Env) => State
  /** What nobody can say yet of one that just changed; null: it didn't. */
  fresh: (e: Env) => Fresh | null
  /** How what serves is, whatever waits or is on its way. */
  serves: (e: Env) => Serves
}
/** The teams nobody has seen yet, because they can't be read: what isn't found may be theirs. */
export const unseenIn = (world: World): string[] =>
  world
    .silent()
    .filter((s) => s.at === null)
    .map((s) => s.team.name)

/** How everybody is, in the words of every first page and of Home. */
export const headOf = (w: World, needs: readonly Need[]): Head =>
  headline({ needs, projects: w.projects(), state: w.state, serves: w.serves, unread: w.unread(), now: now() })

/** Whether the worker can write: where it can't, what changes something has no button. */
export function useCanWrite(): () => boolean {
  const look = useRead<Look>(() => lookAsk)
  return () => look().value?.can.has(FN.write) ?? false
}

/**
 * What this device put away, by its id and nothing else: the newest fifty, the same for every place that asks. While
 * they are being read nothing counts as new; unread, all of it does.
 */
function awayIn(key: string) {
  const [ids, setIds] = createSignal<readonly string[] | null>(null)
  return {
    read: () =>
      void iii.storage
        .get(key)
        .then((kept) => setIds(list(kept).flatMap((v) => str(v) ?? [])))
        .catch(() => setIds((had) => had ?? [])),
    isNew: (id: string) => ids()?.includes(id) === false,
    /** `is` false: it is new again. */
    see: (id: string, is = true) => {
      const next = [...(is ? [id] : []), ...(ids() ?? []).filter((x) => x !== id)].slice(0, 50)
      setIds(next)
      void iii.storage.set(key, next).catch(() => undefined)
    },
  }
}
const [loose, back] = [awayIn('seen production'), awayIn('seen back')]
/** Once more where it is seen again: Home and the app may each have one of their own. */
function useAway<T extends { read: () => void }>(one: T): T {
  createEffect(() => {
    if (iii.env.visible) untrack(one.read)
  })
  return one
}
export const useSeen = () => useAway(loose)
/** A problem that came back, put away by its hand-off: it is told again only when another one comes back. */
export const putAway = (h: Hand, is = true): void => back.see(h.handoff, is)

/** How old the projects may be and still say how everybody is: they are read twice a minute, and once on Home. */
const FRESH = 5 * MINUTE
/** The environments whose day is read by the quarter of an hour on the first pages; past these, by the hour. */
const DETAILED = 24

export function useWorld(more: Accessor<readonly string[]> = () => [], most = DETAILED): World {
  const look = useRead<Look>(() => lookAsk)
  const signedIn = () => look().value?.sign === 'in' && !look().value?.key
  const can = (fn: string) => look().value?.can.has(fn) ?? false
  const summaries = useReads<Summary>(() => (signedIn() ? (look().value?.teams ?? []).map(summaryAsk) : []))
  const projects = createMemo<readonly Project[]>(
    () =>
      summaries()
        .values()
        .flatMap((s) => s.value?.projects ?? [])
        .sort((a, b) => a.name.localeCompare(b.name)),
    [],
    { equals: sameList },
  )
  const envs = createMemo<readonly Env[]>(() => projects().flatMap((p) => p.envs), [], { equals: sameList })
  const byId = createMemo(() => new Map(envs().map((e) => [e.id, e])))
  const handoffs = useRead<readonly Hand[]>(() => (signedIn() && can(FN.handoffs) ? handoffsAsk : null))

  const agents = createMemo<readonly Hand[]>(() => {
    const all = handoffs().value ?? []
    const ids = new Set(all.map((h) => h.handoff))
    return [...(look().value?.agents ?? []).filter((h) => !ids.has(h.handoff)), ...all]
  })

  // The troubled first, then production, the busiest before the others. The troubled are read again every minute, the others every five.
  const troubled = createMemo(
    () =>
      new Set(
        envs()
          .filter((e) => ['failing', 'changed'].includes(stateOf(e)))
          .map((e) => e.id),
      ),
  )
  const detailed = createMemo(() => {
    // By the hour alone nobody can tell a version that just came from what failed before it.
    const close = envs().filter(isClose)
    const wanted = new Set([...more(), ...troubled(), ...close.map((e) => e.id)])
    const rest = envs()
      .filter((e) => !wanted.has(e.id) && e.status === 'active' && e.current && isCounted(e.bars))
      .map((e) => ({ id: e.id, production: Number(e.production), busy: sum(e.bars.requests) }))
      .sort((a, b) => b.production - a.production || b.busy - a.busy)
      .map((e) => e.id)
    return [...wanted, ...rest].slice(0, Math.max(most, wanted.size)).flatMap((id) => byId().get(id) ?? [])
  })
  const days = useReads<Bars>(() => detailed().map((e) => trafficAsk(e, troubled().has(e.id) ? MINUTE : 5 * MINUTE)))
  /** Whether its team is read: where it isn't, all of it is old, and is said to be. */
  const isRead = (e: Env): boolean => !summaries().get(`summary ${e.teamId}`)?.error
  const known = (e: Env, own = days().get(`traffic ${e.id}`)) => dayOf(own, e.bars, now, isClose(e))
  const bars = (e: Env, own?: Kept<Bars>): Bars => known(e, own)[0]
  /** What nobody counts any more isn't well by what it was. */
  const asCounted = (e: Env): Env => (known(e)[1] || !isRead(e) ? e : { ...e, uncounted: true })
  // Where the projects have a newer count its own is asked for then, and not only in its turn.
  const sooner = new Map<string, number>()
  createEffect(() => {
    for (const e of detailed()) {
      const [key, t] = [`traffic ${e.id}`, now()]
      const own = days().get(key)
      if (!own?.value || own.error || laterIn(own.value, e.bars) <= 0) continue
      // Once a minute at most, also while it is on its way.
      if (t - Math.max(own.at ?? 0, sooner.get(key) ?? 0) < MINUTE) continue
      sooner.set(key, t)
      untrack(() => again((k) => k === key))
    }
  })
  const away = useAway(back)
  const minute = createMemo(() => Math.floor(now() / MINUTE) * MINUTE)
  const backs = createMemo<ReadonlyMap<string, Hand>>(
    () =>
      new Map(
        envs().flatMap((e) => {
          const h = backOf(e, agents())
          return h && away.isNew(h.handoff) && !isOver(h, asCounted(e), bars(e), minute()) ? [[e.id, h] as const] : []
        }),
      ),
    new Map(),
    { equals: sameMap },
  )
  const serving = createMemo<ReadonlyMap<string, Serves>>(
    () => new Map(envs().map((e) => [e.id, servesOf(asCounted(e), bars(e))])),
    new Map(),
    { equals: sameMap },
  )
  const serves = (e: Env): Serves => serving().get(e.id) ?? servesOf(asCounted(e), bars(e))
  const states = createMemo<ReadonlyMap<string, State>>(
    () =>
      new Map(
        envs().map((e) => {
          const state = stateOf(e, e.bars, serves)
          // iii cloud may find it well: what an agent changed there didn't help.
          return [e.id, ['well', 'unread', 'changed', 'quiet'].includes(state) && backs().has(e.id) ? 'back' : state]
        }),
      ),
    new Map(),
    { equals: sameMap },
  )
  const broken = createMemo(() =>
    envs().filter((e) => ['failing', 'part', 'changed'].includes(states().get(e.id) ?? '')),
  )
  const vitals = useReads<Vitals>(() => broken().map(vitalsAsk))
  const deployments = useReads<readonly Deployment[]>(() => broken().map(deploymentsAsk))

  return {
    look,
    ready: () => {
      const l = look()
      if (!l.value) return l.error !== null
      if (!signedIn()) return true
      return l.value.teams.every((t) => {
        const s = summaries().get(`summary ${t.id}`)
        return !!s && (s.value !== null || s.error !== null)
      })
    },
    projects,
    envs,
    env: (id) => (id ? byId().get(id) : undefined),
    agents,
    free: createMemo(() => freeOf(agents(), look().value?.free ?? [])),
    silent: () =>
      (look().value?.teams ?? []).flatMap((team) => {
        const s = summaries().get(`summary ${team.id}`)
        return s?.error ? [{ team, at: s.value?.at ?? s.at, error: s.error }] : []
      }),
    unread: () => {
      const out: { name: string; at: number | null }[] = []
      for (const team of look().value?.teams ?? []) {
        const s = summaries().get(`summary ${team.id}`)
        if (!s?.value) {
          if (s?.error) out.push({ name: team.name, at: null })
          continue
        }
        if (s.at !== null && now() - s.at > FRESH) out.push({ name: team.name, at: s.at })
        else if (s.value.projects.length && !s.value.counted)
          out.push({ name: `the requests of ${team.name}`, at: null })
      }
      const h = handoffs()
      if (h.error && (!h.value || (h.at !== null && now() - h.at > FRESH)))
        out.push({ name: 'your agents', at: h.value ? h.at : null })
      return out
    },
    can,
    canHand: () => can(FN.handoff) && can(FN.handoffs),
    known: (id) => ({
      bars: days().get(`traffic ${id}`)?.value && [byId().get(id)].map((e) => e && bars(e))[0],
      vitals: answerOf(vitals().get(`vitals ${id}`)),
      deployments: answerOf(deployments().get(`deployments ${id}`)),
      state: states().get(id),
    }),
    bars,
    back: (e) => backs().get(e.id) ?? null,
    state: (e) => states().get(e.id) ?? stateOf(e, e.bars, serves),
    fresh: (e) => (['changed', 'quiet'].includes(states().get(e.id) ?? '') ? freshOf(asCounted(e), bars(e)) : null),
    serves,
  }
}

/** What waits between two environments, by the branches of both; null: not read yet, or there is no way between them. */
export function useCrossings(ways: Accessor<readonly Ready[]>): (way: Ready) => Crossing | null {
  const lists = useReads<readonly Commit[]>(() =>
    [...new Map(ways().flatMap((w) => [w.from, w.to].map((e) => [e.id, e] as const))).values()].map(commitsAsk),
  )
  return ({ from, to }) => {
    const [here, there] = [from, to].map((e) => lists().get(`commits ${e.id}`))
    if (!here?.value || !(there?.value || there?.error)) return null
    return crossing(here.value, there.value ?? null, from.current?.sha ?? null, to.current?.sha ?? null)
  }
}
/** The same, per project with something ready to go up. */
export function useWaiting(world: World, most = 8): (projectId: string) => Crossing | null {
  const ways = createMemo(() =>
    world
      .projects()
      .flatMap((p) => (p.repository ? [aheadOf(p)] : []))
      .filter((r) => r !== null)
      .slice(0, most),
  )
  const between = useCrossings(ways)
  return (projectId) => {
    const way = ways().find((w) => w.project.id === projectId)
    return way ? between(way) : null
  }
}

// ── What the worker says by itself ──────────────────────────────────────────

/** What no change makes new, and what is read of a log: that can be 40,000 lines, and has its own time. Of a build it is a page. */
const STEADY =
  /^(commits|activity|usage|traffic|changes|file|values|given|said|log(?! of)|problems|talk|tally|facets|aged|leaf|around|near|request)/
/** In a page: what changed is read again at once, also when another device did it. */
export function useNews(): void {
  const onScreen = useContext(OnScreen)
  createEffect(() => {
    if (!iii.env.visible || !onScreen() || !iii.env.online) return
    let soon: ReturnType<typeof setTimeout> | undefined
    const off = iii.on(FN.onChange, {}, () => {
      // A deploy says every stage: one reading for all of them.
      clearTimeout(soon)
      soon = setTimeout(() => again((k) => !STEADY.test(k)), 400)
    })
    off.ready.catch(() => undefined)
    onCleanup(() => {
      clearTimeout(soon)
      off()
    })
  })
}

let follows = 0
/**
 * The one stream of the app: the machines of the environment on screen, or
 * the version being made. iii cloud allows few per person, and the web page
 * takes some. Where it can't be opened the readings go on by themselves.
 */
export function useStream(env: Accessor<Env | undefined>, making: Accessor<string | null> = () => null): void {
  const onScreen = useContext(OnScreen)
  const id = createMemo(() => env()?.id)
  const deployment = createMemo(making)
  createEffect(() => {
    const environment = id()
    const version = deployment()
    if (!environment || !iii.env.visible || !onScreen() || !iii.env.online) return
    const follow = `native-${Date.now()}-${++follows}`
    let over = false
    let open = false
    let soon: ReturnType<typeof setTimeout> | undefined
    const off = iii.on(FN.onStream, { filters: { 'input.follow_id': { $eq: follow } } }, (raw) => {
      const e = obj(raw)
      if (over || e?.follow_id !== follow) return
      if (e.type === 'end') return void (open = false)
      if (!version) return again((k) => k === `vitals ${environment}` || k === `groups ${environment}`)
      // A build says many lines a second: one reading for all of them.
      soon ??= setTimeout(() => {
        soon = undefined
        again((k) => k.includes(version))
      }, SECOND)
    })
    // Observe first, then open it: nothing falls between.
    void off.ready
      .then(() =>
        over
          ? null
          : iii.call(FN.follow, {
              environment_id: environment,
              follow_id: follow,
              ...(version ? { kind: 'deployment', deployment_id: version } : { kind: 'machines' }),
            }),
      )
      .then((answer) => {
        if (answer && over) void stop()
        else if (answer) open = true
      })
      .catch(() => undefined)
    const stop = () => iii.call(FN.unfollow, { follow_id: follow }).catch(() => undefined)
    onCleanup(() => {
      over = true
      clearTimeout(soon)
      off()
      if (open) void stop()
    })
  })
}

/** Says it in passing; a failure stays longer, as the host has it. */
export const toast = (text: string, kind: 'info' | 'success' | 'error' = 'info'): void => iii.ui.toast(text, kind)
