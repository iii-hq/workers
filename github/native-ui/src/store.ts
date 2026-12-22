/**
 * What the pages and the widgets share. Each answer of the worker is a slot:
 * read when somebody on screen first asks for it, kept, read again at the
 * worker's own pace and when something was written on GitHub. A page that
 * comes back shows what it had, and reads behind it.
 */

import {
  type Accessor,
  createContext,
  createEffect,
  createMemo,
  createSignal,
  type IiiError,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import * as api from './model/api'
import { reuse } from './model/much'
import { same } from './model/say'
import { MEDIA } from './model/text'

export const FN = {
  pending: 'github::pending',
  recent: 'github::repo::recent',
  overview: 'github::repo::overview',
  choices: 'github::repo::choices',
  item: 'github::item',
  files: 'github::pr::files',
  log: 'github::run::failed-log',
  artifacts: 'github::pr::artifacts',
  artifact: 'github::pr::artifact',
  media: MEDIA,
  rerun: 'github::run::rerun',
  review: 'github::pr::review',
  dismiss: 'github::pr::dismiss-review',
  merge: 'github::pr::merge',
  stopAuto: 'github::pr::disable-auto-merge',
  revert: 'github::pr::revert',
  viewed: 'github::pr::viewed',
  reply: 'github::pr::reply',
  prComment: 'github::pr::comment',
  prEdit: 'github::pr::edit',
  issueComment: 'github::issue::comment',
  issueEdit: 'github::issue::edit',
  issueClose: 'github::issue::close',
  issueReopen: 'github::issue::reopen',
  issueCreate: 'github::issue::create',
  onCalled: 'github::on-called',
} as const

/** The functions that change something on GitHub, whoever calls them: a chat, the ADE, this app. */
const WRITES: ReadonlySet<string> = new Set<string>([
  FN.rerun,
  FN.review,
  FN.dismiss,
  FN.merge,
  FN.stopAuto,
  FN.revert,
  FN.viewed,
  FN.reply,
  FN.prComment,
  FN.prEdit,
  FN.issueComment,
  FN.issueEdit,
  FN.issueClose,
  FN.issueReopen,
  FN.issueCreate,
  'github::pr::create',
  'github::run::cancel',
])
/** They may have written, or only looked: heard at most twice a minute. */
const MAYBE: ReadonlySet<string> = new Set(['github::exec', 'github::api'])

// ── Which view is on screen ─────────────────────────────────────────────────

/** Whether the calling view is on screen: not under another page. Widgets always are. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
const [pages, setPages] = createSignal<readonly symbol[]>([])

/** In a page: whether it is the one on top. */
export function usePlace(): Accessor<boolean> {
  const me = Symbol()
  setPages((all) => [...all, me])
  onCleanup(() => setPages((all) => all.filter((page) => page !== me)))
  return () => pages()[pages().length - 1] === me
}

// ── Slots ───────────────────────────────────────────────────────────────────

const SECOND = 1000
/** The worker answers what it read this long ago without asking GitHub. */
const NEW_FOR = 20 * SECOND
const MAX_SLOTS = 48
/** This device's clock only says how long ago something was here, and it can be set back meanwhile. */
const since = (at: number, ms: number): boolean => Date.now() < at || Date.now() - at >= ms
/** What came before what: readings are asked for, and writes taken, one after another. */
let order = 0

export interface Slot<T> {
  value: Accessor<T | null>
  error: Accessor<api.Problem | null>
  /** The place of `value` in the order of things: when it was asked for. */
  order(): number
  /** Reads now; `fresh` passes over what the worker kept. */
  load(fresh?: boolean): Promise<void>
  /** Writes over what was read, until the next reading. */
  put(value: T): void
  /** Somebody on screen shows it, until the returned function is called. */
  follow(): () => void
}
interface Kept extends Slot<unknown> {
  repo: string | null
  /** What is here may be from before a write. */
  old(): void
  users: number
  used: number
}

const slots = new Map<string, Kept>()

interface Ask<T> {
  fn: string
  payload: JsonObject
  read: (raw: unknown) => T | null
  /** The repository it is about, null for several. */
  repo: string | null
  /** When to read it again, in ms; null: only after a write. */
  pace?: (value: T) => number | null
  timeoutMs?: number
}

export const failOf = (e: unknown): api.Problem => ({
  code: String((e as IiiError)?.code ?? ''),
  message: String((e as Error)?.message ?? e),
})

function slot<T>(ask: Ask<T>): Slot<T> {
  const key = `${ask.fn} ${JSON.stringify(ask.payload)}`
  const known = slots.get(key)
  if (known) return known as Slot<unknown> as Slot<T>
  const [value, setValue] = createSignal<T | null>(null)
  const [error, setError] = createSignal<api.Problem | null>(null)
  let turn = 0
  let askedAt = Number.NEGATIVE_INFINITY
  let place = 0
  let failures = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let going: Promise<void> | null = null

  const wait = () => {
    clearTimeout(timer)
    if (!mine.users) return
    const e = untrack(error)
    if (e?.code === 'function_not_found') return
    const v = untrack(value)
    const next = e ? Math.min(300, 15 * 2 ** failures) * SECOND : v !== null && ask.pace ? ask.pace(v) : null
    if (next !== null) timer = setTimeout(() => void mine.load(), Math.max(5 * SECOND, next))
  }
  const load = async (fresh?: boolean): Promise<void> => {
    const me = ++turn
    const mark = ++order
    askedAt = Date.now()
    try {
      const payload = fresh ? { ...ask.payload, fresh: true } : ask.payload
      const answer = ask.read(await iii.call(ask.fn, payload, { timeoutMs: ask.timeoutMs ?? 45_000 }))
      if (me !== turn) return
      if (answer === null) throw new Error('The github worker answered something else')
      failures = 0
      setError(null)
      place = mark
      setValue((was) => reuse(was, answer))
    } catch (e) {
      if (me !== turn) return
      failures++
      setError(failOf(e))
    }
    wait()
  }
  const mine: Kept = {
    repo: ask.repo,
    users: 0,
    used: ++order,
    value,
    error,
    order: () => place,
    load(fresh) {
      if (going && !fresh) return going
      const now = load(fresh).finally(() => {
        if (going === now) going = null
      })
      going = now
      return now
    },
    put: (v) => void setValue(() => v as T),
    old() {
      askedAt = Number.NEGATIVE_INFINITY
      going = null
      if (mine.users) void mine.load()
    },
    follow() {
      mine.used = ++order
      if (mine.users++ === 0) {
        if (since(askedAt, NEW_FOR) || untrack(error)) void mine.load()
        else wait()
      }
      return () => {
        if (--mine.users === 0) clearTimeout(timer)
      }
    },
  }
  slots.set(key, mine)
  if (slots.size > MAX_SLOTS) {
    const idle = [...slots].filter(([, s]) => !s.users && s !== mine).sort(([, a], [, b]) => a.used - b.used)
    for (const [k] of idle.slice(0, slots.size - MAX_SLOTS)) slots.delete(k)
  }
  return mine as Slot<unknown> as Slot<T>
}

/** A reading while the calling view is on screen; `null` asks for nothing. */
export interface Reading<T> {
  value: Accessor<T | null>
  error: Accessor<api.Problem | null>
  order(): number
  load(fresh?: boolean): Promise<void>
  put(value: T): void
}
export function useSlot<T>(which: () => Slot<T> | null): Reading<T> {
  const onScreen = useContext(OnScreen)
  const now = createMemo(which)
  createEffect(() => {
    const s = now()
    if (!s || !iii.env.visible || !iii.env.online || !onScreen()) return
    const stop = untrack(() => s.follow())
    onCleanup(stop)
  })
  useWrites()
  return {
    value: () => now()?.value() ?? null,
    error: () => now()?.error() ?? null,
    order: () => now()?.order() ?? 0,
    load: (fresh) => untrack(now)?.load(fresh) ?? Promise.resolve(),
    put: (value) => untrack(now)?.put(value),
  }
}

// ── What was written ────────────────────────────────────────────────────────

let listeners = 0
let hush: (() => void) | null = null
let soon: ReturnType<typeof setTimeout> | undefined
/** The repositories written to since the last reading; null in it: any. */
const written = new Set<string | null>()
let maybeAt = Number.NEGATIVE_INFINITY

/** Reads again, soon and once, what a write in `repo` can have changed. */
export function changed(repo: string | null): void {
  written.add(repo)
  clearTimeout(soon)
  soon = setTimeout(() => {
    const all = [...written]
    written.clear()
    for (const s of slots.values()) {
      if (all.some((r) => r === null || s.repo === null || same(s.repo, r))) s.old()
    }
  }, 350)
}

/** Hears of every write through the worker, whoever asked for it. */
function useWrites(): void {
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) return
    if (listeners++ === 0) {
      hush = iii.on<unknown>(FN.onCalled, {}, (event) => {
        const e = api.obj(event)
        if (!e) return
        const fn = api.text(e.function_id)
        if (e.ok === true && WRITES.has(fn)) return changed(api.str(e.repo))
        // One that failed can have written something all the same.
        if (!(e.ok === true ? MAYBE : WRITES).has(fn) || !since(maybeAt, 30 * SECOND)) return
        maybeAt = Date.now()
        changed(null)
      })
    }
    onCleanup(() => {
      if (--listeners > 0) return
      hush?.()
      hush = null
    })
  })
}

// ── The readings ────────────────────────────────────────────────────────────

const paced = (v: api.Told): number => v.refresh
/** While a check runs, somebody waits for it: unless the worker says that the hour's points run low. */
const itemPace = (v: api.Item): number =>
  v.refresh <= 60 * SECOND && (v.card.pr?.checks.running || rerunOf(v.card)) ? 20 * SECOND : v.refresh

export const pendingSlot = (): Slot<api.Pending> => {
  const repos = settings().repos
  return slot({
    fn: FN.pending,
    payload: repos?.length ? { repos: [...repos] } : {},
    read: api.pending,
    repo: null,
    pace: paced,
  })
}
export const recentSlot = (): Slot<api.Known[]> => slot({ fn: FN.recent, payload: {}, read: api.recent, repo: null })
export const itemSlot = (r: api.Ref): Slot<api.Item> =>
  slot({ fn: FN.item, payload: { repo: r.repo, number: r.number }, read: api.item, repo: r.repo, pace: itemPace })
export const overviewSlot = (repo: string, over: { closed?: boolean; search?: string }): Slot<api.Overview> => {
  const payload: JsonObject = { repo }
  if (over.closed) payload.closed = true
  if (over.search) payload.search = over.search
  return slot({ fn: FN.overview, payload, read: api.overview, repo, pace: paced })
}
export const choicesSlot = (repo: string): Slot<api.Choices> =>
  slot({ fn: FN.choices, payload: { repo }, read: api.choices, repo: null })
export const filesSlot = (r: api.Ref): Slot<api.Files> =>
  slot({
    fn: FN.files,
    payload: { repo: r.repo, number: r.number, patches: true },
    read: api.files,
    repo: r.repo,
    pace: paced,
    timeoutMs: 60_000,
  })
export const logSlot = (repo: string, run: number): Slot<api.FailedStep[]> =>
  slot({ fn: FN.log, payload: { repo, run_id: run }, read: api.failedLog, repo: null, timeoutMs: 60_000 })
export const artifactsSlot = (r: api.Ref): Slot<api.Artifacts> =>
  slot({
    fn: FN.artifacts,
    payload: { repo: r.repo, number: r.number },
    read: api.artifacts,
    repo: r.repo,
    pace: paced,
  })
export const artifactSlot = (r: api.Ref, artifact: number, version: number | null): Slot<api.Artifact> => {
  const payload: JsonObject = { repo: r.repo, number: r.number, artifact }
  if (version !== null) payload.version = version
  return slot({
    fn: FN.artifact,
    payload,
    read: api.artifact,
    repo: r.repo,
    pace: version === null ? paced : undefined,
  })
}

// ── The shape of a picture ──────────────────────────────────────────────────

export interface Shape {
  w: number
  h: number
}
const shapes = new Map<string, Accessor<Shape | null>>()
const MAX_SHAPES = 200
let measuring = 0
/** How wide and tall the picture at `url` is, once the worker has read its first bytes; null until then. */
export function shapeOf(r: api.Ref, url: string): Accessor<Shape | null> {
  const key = `${r.repo} ${url}`
  const known = shapes.get(key)
  if (known) return known
  const [shape, setShape] = createSignal<Shape | null>(null)
  // A text can name hundreds: those past what a page shows go by without.
  if (measuring >= 40) return shape
  measuring++
  shapes.set(key, shape)
  if (shapes.size > MAX_SHAPES) shapes.delete(shapes.keys().next().value as string)
  void iii
    .call(FN.media, { repo: r.repo, number: r.number, url, length: 1 }, { timeoutMs: 60_000 })
    .then((v) => {
      const o = api.obj(v)
      const [w, h] = [api.num(o?.width), api.num(o?.height)]
      if (w > 0 && h > 0) setShape({ w, h })
    })
    // The picture itself says why it is not there.
    .catch(() => shapes.delete(key))
    .finally(() => measuring--)
  return shape
}

// ── A check asked to run again ──────────────────────────────────────────────

export interface Rerun extends api.Ref {
  run: number
  name: string
  /** When it was asked for, by this device's clock: only to show how long ago. */
  at: number
  /** Its place in the order of things once the worker took it; null until then. */
  taken: number | null
  /** How its failed checks had ended before, when that was known. */
  old: string | null
}
const [reruns, setReruns] = createSignal<readonly Rerun[]>([])

export { reruns }
/** The run of an item that was asked for here and is not answered by a newer reading. */
export const rerunOf = (r: api.Ref): Rerun | undefined =>
  reruns().find((a) => a.number === r.number && same(a.repo, r.repo))
export function askedAgain(a: Rerun): void {
  setReruns((all) => [...all.filter((x) => x.run !== a.run), a])
  // GitHub takes a few seconds to say that it runs.
  for (const after of [6, 20]) setTimeout(() => rerunOf(a) && changed(a.repo), after * SECOND)
}
export const rerunTaken = (run: number): void =>
  void setReruns((all) => all.map((a) => (a.run === run ? { ...a, taken: ++order } : a)))
export const forgetRerun = (run: number): void => void setReruns((all) => all.filter((a) => a.run !== run))

// ── What this device keeps ──────────────────────────────────────────────────

interface Settings {
  /** The repositories on the first page; null: the ones the worker finds. */
  repos: readonly string[] | null
  /** Hides the ones where nothing waits. */
  quiet: boolean
}
const SETTINGS = 'settings'
const [settings, setSettings] = createSignal<Settings>({ repos: null, quiet: false })
/** False until what was kept is read: the first reading asks for the right repositories. */
const [ready, setReady] = createSignal(false)

export { ready, settings }

let restored: Promise<void> | null = null
export function restore(): Promise<void> {
  restored ??= iii.storage
    .get(SETTINGS)
    .then(
      (kept) => {
        const o = api.obj(kept)
        if (!o) return
        const repos = Array.isArray(o.repos) ? o.repos.filter((r): r is string => typeof r === 'string') : null
        setSettings({ repos: repos?.length ? repos.slice(0, 30) : null, quiet: api.yes(o.quiet) })
      },
      () => undefined,
    )
    .then(() => void setReady(true))
  return restored
}
export function keepSettings(change: Partial<Settings>): void {
  const next = { ...untrack(settings), ...change }
  setSettings(next)
  void iii.storage.set(SETTINGS, { repos: next.repos && [...next.repos], quiet: next.quiet }).catch(() => undefined)
}

/** What waits, once the device's own choice of repositories is known. */
export function usePending(): Reading<api.Pending> {
  void restore()
  return useSlot(() => (ready() ? pendingSlot() : null))
}
