/**
 * What the pages and the widgets share. Each answer of the worker is a slot:
 * read when somebody on screen first asks for it, kept, read again at the
 * worker's own pace and when something was written on GitHub. A page that
 * comes back shows what it had, and reads behind it.
 */

import {
  type Accessor,
  batch,
  createContext,
  createEffect,
  createMemo,
  createSignal,
  type IiiError,
  iii,
  type JsonObject,
  type JsonValue,
  onCleanup,
  type Signal,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import * as api from './model/api'
import { reuse } from './model/much'
import { same } from './model/say'
import { fileOf, MEDIA, SMALL } from './model/text'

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
  ready: 'github::pr::ready',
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

// ── Which view is on screen ─────────────────────────────────────────────────

/** Whether the calling view is on screen: not under another page. Widgets always are. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
const [pages, setPages] = createSignal<readonly symbol[]>([])

/**
 * In a page: whether it is the one on top. The `first` one is under all
 * others whenever it is mounted: an app that opens a page over it in one go
 * may mount that one before.
 */
export function usePlace(first = false): Accessor<boolean> {
  const me = Symbol()
  setPages((all) => (first ? [me, ...all] : [...all, me]))
  onCleanup(() => setPages((all) => all.filter((page) => page !== me)))
  return () => pages()[pages().length - 1] === me
}

// ── Slots ───────────────────────────────────────────────────────────────────

const SECOND = 1000
const MINUTE = 60 * SECOND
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
  /** Being read right now. */
  busy: Accessor<boolean>
  /** The place of `value` in the order of things: when it was asked for. */
  order(): number
  /** Reads now; `fresh` passes over what the worker kept. */
  load(fresh?: boolean): Promise<void>
  /** Writes over what was read, until the next reading. */
  put(value: T): void
  /** Somebody on screen shows it, until the returned function is called. */
  follow(): () => void
  /** How many views have it, on screen or under another page: until they are gone it is kept, and hears who is signed in. */
  held: number
}
interface Kept extends Slot<unknown> {
  repo: string | null
  /** The host it is asked of, '' for gh's own. */
  host: string
  /**
   * Hears of writes, by their place in the order of things: `own`, the last of
   * the person, who looks for what they did, and `others`; `sure`: they were
   * in this repository.
   */
  old(own: number, others: number, sure: boolean): void
  /** Somebody else is signed in: nothing that was read before is theirs. */
  empty(): void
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
  /** A list, which costs GitHub's points by the dozen: what others write makes it old once a minute. */
  dear?: boolean
  timeoutMs?: number
  /** What this device kept of it, until it is read. */
  lent?: () => T | null
  /** Keeps it on this device. */
  keep?: (raw: unknown, value: T) => void
}

export const failOf = (e: unknown): api.Problem => ({
  code: String((e as IiiError)?.code ?? ''),
  message: String((e as Error)?.message ?? e),
})

/** Gives up what was used longest ago of what no view has and nobody waits for. */
function trim(): void {
  const idle = [...slots].filter(([, s]) => !s.held && !s.busy()).sort(([, a], [, b]) => a.used - b.used)
  for (const [key, s] of idle) {
    if (slots.size <= MAX_SLOTS) return
    // First: whoever hears that it is empty asks for it again, and has to get another.
    slots.delete(key)
    s.empty()
  }
}

function slot<T>(ask: Ask<T>): Slot<T> {
  const key = `${ask.fn} ${JSON.stringify(ask.payload)}`
  const known = slots.get(key)
  if (known) {
    known.used = ++order
    return known as Slot<unknown> as Slot<T>
  }
  const [value, setValue] = createSignal<T | null>(ask.lent?.() ?? null)
  const [error, setError] = createSignal<api.Problem | null>(null)
  const [busy, setBusy] = createSignal(false)
  let turn = 0
  let asked = 0
  let askedAt = Number.NEGATIVE_INFINITY
  // How long what is here stands from then on; `stale`: something was written since.
  let stands = NEW_FOR
  let stale = false
  const [place, setPlace] = createSignal(0)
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
    const sooner = stale ? Math.min(stands, askedAt + stands - Date.now()) : Number.POSITIVE_INFINITY
    const at = Math.min(next === null ? Number.POSITIVE_INFINITY : Math.max(5 * SECOND, next), sooner)
    if (at < Number.POSITIVE_INFINITY) timer = setTimeout(() => void mine.load(), Math.max(0, at))
  }
  const load = async (fresh?: boolean): Promise<void> => {
    const me = ++turn
    const mark = ++order
    asked = mark
    askedAt = Date.now()
    stands = NEW_FOR
    stale = false
    setBusy(true)
    try {
      const payload = fresh ? { ...ask.payload, fresh: true } : ask.payload
      const raw = await iii.call(ask.fn, payload, { timeoutMs: ask.timeoutMs ?? 45_000 })
      const answer = ask.read(raw)
      if (me !== turn) return going ?? undefined
      if (answer === null) throw new Error('The github worker answered something else')
      failures = 0
      setError(null)
      const { viewer, host } = answer as Partial<api.Pending>
      batch(() => {
        if (viewer && viewer.login !== api.GHOST.login) isOf(`${host}/${viewer.login}`, mine)
        // Read again and the same is still read again.
        setPlace(mark)
        setValue((was) => reuse(was, answer))
      })
      ask.keep?.(raw, answer)
    } catch (e) {
      if (me !== turn) return going ?? undefined
      const problem = failOf(e)
      failures++
      batch(() => {
        setError(problem)
        if (SIGNED_OUT.has(problem.code)) isOf('', mine)
        // The worker lends an older answer to whoever it was for. When it has none, neither does this device.
        // What only this device kept goes whatever failed: nobody said whose it is.
        const lent = (untrack(value) as Partial<api.Pending> | null)?.kept
        if (lent || SIGNED_OUT.has(problem.code) || PASSING.has(problem.code)) setValue(null)
      })
      // Not there, or not for whoever is signed in now: the list says who that is.
      if (HIDDEN.has(problem.code) && ask.fn !== FN.pending) void pendingSlot().load()
    }
    setBusy(false)
    wait()
  }
  const { repo, repos } = ask.payload as { repo?: string; repos?: string[] }
  const mine: Kept = {
    repo: ask.repo,
    host: hostOf(repo ?? repos?.[0] ?? ''),
    users: 0,
    held: 0,
    used: ++order,
    value,
    error,
    busy,
    order: place,
    load(fresh) {
      if (going && !fresh) return going
      const now = load(fresh).finally(() => {
        if (going === now) going = null
      })
      going = now
      return now
    },
    put: (v) => void setValue(() => v as T),
    old(own, others, sure) {
      if (Math.max(own, others) <= asked) return
      const pace = (untrack(value) as Partial<api.Told> | null)?.refresh ?? 0
      // Under two minutes there are points for more. After that only the person's own write doesn't wait: once each.
      const slow = Math.max(pace > 2 * MINUTE ? pace : 0, (ask.dear ? MINUTE : 10 * SECOND) * (sure ? 1 : 2))
      stands = own > asked ? 0 : slow
      stale = true
      // One on its way may be from before it was written.
      going = null
      if (!mine.users) return
      if (since(askedAt, stands)) void mine.load()
      else wait()
    },
    empty() {
      turn++
      going = null
      setPlace(0)
      askedAt = Number.NEGATIVE_INFINITY
      setError(null)
      setBusy(false)
      setValue(null)
      if (mine.users) void mine.load()
    },
    follow() {
      mine.used = ++order
      if (mine.users++ === 0) {
        if (since(askedAt, stands) || untrack(error)) void mine.load()
        else wait()
      }
      return () => {
        if (--mine.users === 0) clearTimeout(timer)
      }
    },
  }
  slots.set(key, mine)
  // Once the view that asks for it holds what it took.
  if (slots.size > MAX_SLOTS) queueMicrotask(trim)
  return mine as Slot<unknown> as Slot<T>
}

// ── Whose answers they are ──────────────────────────────────────────────────

const SIGNED_OUT: ReadonlySet<string> = new Set(['not_signed_in', 'bad_token'])
const PASSING: ReadonlySet<string> = new Set(['offline', 'rate_limited', 'github_error', 'account_changed'])
const HIDDEN: ReadonlySet<string> = new Set(['not_found', 'forbidden', 'saml', 'missing_scope'])
/** The host that `repo` names, or a thing in it as `keyOf` writes it; '' for gh's own. */
export const hostOf = (repo: string): string => (repo.split('/').length > 2 ? repo.split('/')[0].toLowerCase() : '')
/** By the host that repositories name ('' for gh's own), who is signed in there: on each the person has another name. */
const [logins, setLogins] = createSignal<Record<string, string>>({})
/** Who the person is where `repo` lives, as `host/login`; '' while nobody is known. */
export const whoOn = (repo: string): string => logins()[hostOf(repo)] ?? ''
/**
 * Who reads the pictures: they are all at github.com, whatever host the
 * repository names. '' until the worker said it: the list that this device
 * kept is no word of who is there now.
 */
const [reader, setReader] = createSignal('')

export { reader }

const leavers: ((host: string) => void)[] = []
/** Runs `go` when somebody else is signed in on a host: what it empties of that one was the one before's. */
export const onSwitch = (go: (host: string) => void): void => void leavers.push(go)
/**
 * `teller` was answered as `who` ('' for nobody): what its host answered
 * others before was for somebody else. In a `batch` with what the teller has
 * now: nobody sees the new one's name beside what the one before had read.
 */
function isOf(who: string, teller: Kept): void {
  const { host } = teller
  const [there, login = ''] = who.split('/')
  if (!who || there === 'github.com') setReader(login.toLowerCase())
  const was = untrack(logins)[host] ?? ''
  if (same(who, was)) return
  setLogins((all) => ({ ...all, [host]: who.toLowerCase() }))
  if (!was) return
  for (const s of slots.values()) if (s !== teller && s.host === host) s.empty()
  setReruns((all) => all.filter((a) => hostOf(a.repo) !== host))
  for (const go of leavers) go(host)
}

/** A reading while the calling view is on screen; `null` asks for nothing. */
export interface Reading<T> {
  value: Accessor<T | null>
  error: Accessor<api.Problem | null>
  busy: Accessor<boolean>
  order(): number
  load(fresh?: boolean): Promise<void>
  put(value: T): void
}
export function useSlot<T>(which: () => Slot<T> | null): Reading<T> {
  const onScreen = useContext(OnScreen)
  const now = createMemo(which)
  createEffect(() => {
    const s = now()
    if (!s) return
    s.held++
    onCleanup(() => s.held--)
  })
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
    busy: () => !!now()?.busy(),
    order: () => now()?.order() ?? 0,
    load: (fresh) => untrack(now)?.load(fresh) ?? Promise.resolve(),
    put: (value) => untrack(now)?.put(value),
  }
}

// ── What was written ────────────────────────────────────────────────────────

let listeners = 0
let hush: (() => void) | null = null
let _soon: ReturnType<typeof setTimeout> | undefined
/** The last write in each repository since the slots heard of one ('': it is not known in which): the person's, and others'. */
const written = new Map<string, [own: number, others: number]>()

/** Reads again, soon and once, what a write in `repo` can have changed. */
export function changed(repo: string | null, own = true): void {
  const key = (repo ?? '').toLowerCase()
  const [by, others] = written.get(key) ?? [0, 0]
  written.set(key, own ? [++order, others] : [by, ++order])
  _soon ??= setTimeout(() => {
    const all = [...written]
    written.clear()
    _soon = undefined
    for (const s of slots.values()) {
      const of = all.filter(([r]) => !r || s.repo === null || same(s.repo, r))
      const last = (i: 0 | 1) => Math.max(0, ...of.map(([, marks]) => marks[i]))
      s.old(
        last(0),
        last(1),
        of.some(([r]) => !!r),
      )
    }
  }, 350)
}

/** Hears of every write through the worker, whoever asked for it: a chat, the ADE, this app. */
function useWrites(): void {
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) return
    if (listeners++ === 0) {
      hush = iii.on<unknown>(FN.onCalled, {}, (event) => {
        // One that failed can have written something all the same; one that only read changed nothing.
        const e = api.obj(event)
        if (e?.wrote === true) changed(api.str(e.repo), false)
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

export const pendingSlot = (before?: string): Slot<api.Pending> => {
  const repos = settings().repos
  const about = repos?.join() ?? ''
  return slot({
    fn: FN.pending,
    payload: { ...(repos?.length ? { repos: [...repos] } : {}), ...(before ? { before } : {}) },
    read: api.pending,
    repo: null,
    pace: paced,
    dear: true,
    ...(before
      ? {}
      : {
          lent: () => (kept?.about === about ? kept.value : null),
          keep: (raw, value) => keepWaits(about, raw, value),
        }),
  })
}
/** What a list already says of it, and to whom, while itself is on its way. */
export function cardOf(r: api.Ref): { card: api.Card; viewer: api.Person } | null {
  for (const s of slots.values()) {
    const v = untrack(s.value) as Partial<api.Pending & api.Overview> | null
    const cards = [...(v?.repos ?? []).flatMap((x) => x.items), ...(v?.prs ?? []), ...(v?.issues ?? [])]
    const card = cards.find((c) => c.number === r.number && same(c.repo, r.repo))
    if (card && v?.viewer) return { card, viewer: v.viewer }
  }
  return null
}
export const recentSlot = (): Slot<api.Known[]> => slot({ fn: FN.recent, payload: {}, read: api.recent, repo: null })
export const itemSlot = (r: api.Ref): Slot<api.Item> =>
  slot({ fn: FN.item, payload: { repo: r.repo, number: r.number }, read: api.item, repo: r.repo, pace: itemPace })
export const overviewSlot = (repo: string, over: { closed?: boolean; search?: string }): Slot<api.Overview> => {
  const payload: JsonObject = { repo }
  if (over.closed) payload.closed = true
  if (over.search) payload.search = over.search
  return slot({ fn: FN.overview, payload, read: api.overview, repo, pace: paced, dear: true })
}
/** `number`: with whom GitHub suggests for its review. */
export const choicesSlot = (repo: string, number?: number): Slot<api.Choices> =>
  slot({ fn: FN.choices, payload: number ? { repo, number } : { repo }, read: api.choices, repo: null })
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
    read: sized(r, api.artifacts),
    repo: r.repo,
    pace: paced,
  })
export const artifactSlot = (r: api.Ref, artifact: number, version: number | null): Slot<api.Artifact> => {
  const payload: JsonObject = { repo: r.repo, number: r.number, artifact }
  if (version !== null) payload.version = version
  return slot({
    fn: FN.artifact,
    payload,
    read: sized(r, api.artifact),
    repo: r.repo,
    pace: version === null ? paced : undefined,
  })
}

// ── The shape of a picture ──────────────────────────────────────────────────

export interface Shape {
  w: number
  h: number
}
const shapes = new Map<string, Accessor<Shape | null | undefined>>()
const MAX_SHAPES = 200
const measured = (v: unknown): Shape | null => {
  const o = api.obj(v)
  const [w, h] = [api.num(o?.width), api.num(o?.height)]
  return w > 0 && h > 0 ? { w, h } : null
}
const shapeKey = (r: api.Ref, url: string) => `${r.repo} ${url}`
function keepShape(key: string, shape: Accessor<Shape | null | undefined>): void {
  shapes.set(key, shape)
  if (shapes.size > MAX_SHAPES) shapes.delete(shapes.keys().next().value as string)
}
/** Reads an answer that says of the worker's own pictures how large they are: nobody asks for that then. */
const sized =
  <T>(r: api.Ref, read: (raw: unknown) => T) =>
  (raw: unknown): T => {
    const o = api.obj(raw)
    const all = [o, ...api.list(o?.artifacts, (a) => a).slice(0, 10)]
    for (const m of all.flatMap((a) => api.list(a?.media, (m) => m))) {
      const [key, shape] = [shapeKey(r, api.text(m.url)), measured(m)]
      if (shape && !shapes.has(key)) keepShape(key, () => shape)
    }
    return read(raw)
  }

let measuring = 0
/** The shape of a picture, for which the worker reads it: it has it on its disk then, and `width` wide too. */
async function measure(r: api.Ref, url: string, width = 0): Promise<void> {
  const key = shapeKey(r, url)
  const [shape, setShape] = createSignal<Shape | null | undefined>()
  keepShape(key, shape)
  measuring++
  try {
    const { payload } = fileOf(r, url, untrack(reader), width)
    setShape(measured(await iii.call(FN.media, { ...payload, length: 1 }, { timeoutMs: 60_000 })))
  } catch (e) {
    // The picture itself says why it is not there.
    shapes.delete(key)
    setShape(null)
    // The list says who is signed in now.
    if (failOf(e).code === 'account_changed') void pendingSlot().load()
  }
  measuring--
}
/** How wide and tall the picture at `url` is: undefined while it is asked for, null when nobody knows. */
export function shapeOf(r: api.Ref, url: string): Accessor<Shape | null | undefined> {
  const key = shapeKey(r, url)
  // A text can name hundreds: those past what a page shows go by without.
  if (!shapes.has(key) && measuring < 40) void measure(r, url)
  return shapes.get(key) ?? (() => null)
}

// ── Before the press ────────────────────────────────────────────────────────

/** Two at a time: of the four that the worker fetches at once, one the person asks for finds a free place. */
const lanes = [Promise.resolve(), Promise.resolve()]
/** Has the worker fetch pictures that may be asked for next, while the calling view is on screen. */
export function useAhead(r: Accessor<api.Ref>, urls: Accessor<readonly string[]>): void {
  const onScreen = useContext(OnScreen)
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online || !onScreen()) return
    const left = [...urls()]
    onCleanup(() => {
      left.length = 0
    })
    lanes.forEach(async (_, n) => {
      while (left.length) {
        await lanes[n]
        const [at, url] = [untrack(r), left.shift()]
        if (url && !shapes.has(shapeKey(at, url))) lanes[n] = measure(at, url, SMALL[0])
      }
    })
  })
}
/** The same for a pull request: what a press on its strip opens is read, and the pictures in it. */
export function useFirst(r: Accessor<api.Ref>, all: Accessor<api.Artifacts | null>): void {
  const onScreen = useContext(OnScreen)
  const first = createMemo(() => {
    const made = all()?.artifacts ?? []
    const one = made.find((a) => a.media.length) ?? made[0]
    return one ? artifactSlot(r(), one.number, null) : null
  })
  createEffect(() => {
    const s = first()
    if (s && iii.env.visible && iii.env.online && onScreen() && !untrack(s.value)) void s.load()
  })
  useAhead(r, () => first()?.value()?.pictures ?? [])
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
/** The runs of an item that were asked for here, until the person is done with them. */
export const rerunsOf = (r: api.Ref): Rerun[] => reruns().filter((a) => a.number === r.number && same(a.repo, r.repo))
export const rerunOf = (r: api.Ref): Rerun | undefined => rerunsOf(r)[0]
export function askedAgain(a: Rerun): void {
  setReruns((all) => [...all.filter((x) => x.run !== a.run), a])
  // GitHub takes a few seconds to say that it runs.
  for (const after of [6, 20]) setTimeout(() => rerunOf(a) && changed(a.repo, false), after * SECOND)
}
export const rerunTaken = (run: number): void =>
  void setReruns((all) => all.map((a) => (a.run === run ? { ...a, taken: ++order } : a)))
export const forgetRerun = (run: number): void => void setReruns((all) => all.filter((a) => a.run !== run))

// ── What is being written ───────────────────────────────────────────────────

const words = new Map<string, [text: Signal<string>, going: Signal<boolean>]>()
/**
 * What a field holds, the way to write in it, and the way to send it: once it
 * went it is gone, but not what was written since. While it is on its way it
 * goes no second time, also from its page when that was left and came back.
 */
export type Words = [
  typed: Accessor<string>,
  write: (text: string) => void,
  send: (go: (text: string) => Promise<boolean>) => Promise<boolean>,
  going: Accessor<boolean>,
]
/** What the person writes, by who they are where `repo` lives and what it is about: it is there when its page comes back, until it is sent. */
export function useWords(repo: string | Accessor<string>, about: string): Words {
  const mine = createMemo(() => {
    const key = `${whoOn(typeof repo === 'string' ? repo : repo())} ${about}`
    const known = words.get(key) ?? [createSignal(''), createSignal(false)]
    words.set(key, known)
    return known
  })
  return [
    () => mine()[0][0](),
    (text) => void untrack(mine)[0][1](text),
    async (go) => {
      const [[typed, write], [going, setGoing]] = untrack(mine)
      if (untrack(going)) return false
      const text = untrack(typed)
      setGoing(true)
      try {
        const ok = await go(text)
        if (ok && untrack(typed) === text) write('')
        return ok
      } finally {
        setGoing(false)
      }
    },
    () => mine()[1][0](),
  ]
}

// ── What this device keeps ──────────────────────────────────────────────────

interface Settings {
  /** The repositories on the first page; null: the ones the worker finds. */
  repos: readonly string[] | null
  /** Hides the ones where nothing waits. */
  quiet: boolean
  /** The repositories that are closed on the first page. */
  folded: readonly string[]
}
/** Kept of `folded`: a storage value has an end. */
const MOST_FOLDED = 100
const SETTINGS = 'settings'
const [settings, setSettings] = createSignal<Settings>({ repos: null, quiet: false, folded: [] })
/** False until what was kept is read: the first reading asks for the right repositories. */
const [ready, setReady] = createSignal(false)

export { ready, settings }

/** What waited when the app was last open, the first page: for the one who was signed in then. */
const WAITS = 'waits'
/** A value of the storage has 64 KiB at most. */
const ROOMY = 60_000
/** `about`: the repositories that were asked for. */
let kept: { about: string; value: api.Pending } | null = null
const hostNow = () => hostOf(untrack(settings).repos?.[0] ?? '')
const bytes = (v: unknown): number => {
  const text = JSON.stringify(v)
  return text.length + 2 * (text.match(/[\u0080-\uffff]/g)?.length ?? 0)
}
let keeping: ReturnType<typeof setTimeout> | undefined
/** In a step of its own, once what was read is on screen. */
function keepWaits(about: string, raw: unknown, { host, viewer, late }: api.Pending): void {
  kept = null
  clearTimeout(keeping)
  const who = `${host}/${viewer.login}`
  if (!late && viewer.login !== api.GHOST.login) keeping = setTimeout(() => write(who, about, raw), SECOND)
}
function write(who: string, about: string, raw: unknown): void {
  // Long texts end early, and past the room there is the last rows go.
  const answer = JSON.parse(
    JSON.stringify(raw, (key, v) =>
      key === 'hunk' ? null : (key === 'excerpt' || key === 'text') && typeof v === 'string' ? v.slice(0, 300) : v,
    ),
  ) as JsonObject & { repos: { items: JsonValue[] }[] }
  let over = bytes(answer) - ROOMY
  for (const r of answer.repos.slice().reverse()) while (over > 0 && r.items.length) over -= bytes(r.items.pop())
  void iii.storage.set(WAITS, { who, about, answer }).catch(() => undefined)
}
function lend(from: unknown): void {
  const o = api.obj(from)
  const value = api.pending({ ...api.obj(o?.answer), kept: true })
  const now = untrack(logins)[hostNow()]
  if (!o || !value || (now && !same(now, api.text(o.who)))) return
  kept = { about: api.text(o.about), value }
  // Whoever is signed in now is that one until the worker says another: then it goes.
  setLogins((all) => ({ [hostNow()]: api.text(o.who).toLowerCase(), ...all }))
}
onSwitch((host) => {
  if (host !== hostNow()) return
  kept = null
  clearTimeout(keeping)
  void iii.storage.remove(WAITS).catch(() => undefined)
})

let restored: Promise<void> | null = null
export function restore(): Promise<void> {
  if (restored) return restored
  const waits = iii.storage.get(WAITS).catch(() => null)
  restored = iii.storage
    .get(SETTINGS)
    .then(
      (kept) => {
        const o = api.obj(kept)
        if (!o) return
        const repos = api.strings(o.repos)
        setSettings({
          repos: repos.length ? repos.slice(0, 30) : null,
          quiet: api.yes(o.quiet),
          folded: api.strings(o.folded),
        })
      },
      () => undefined,
    )
    .then(async () => {
      lend(await waits)
      setReady(true)
    })
  return restored
}
export function keepSettings(change: Partial<Settings>): void {
  const next = { ...untrack(settings), ...change }
  setSettings(next)
  const { repos, quiet, folded } = next
  void iii.storage.set(SETTINGS, { repos: repos && [...repos], quiet, folded: [...folded] }).catch(() => undefined)
}
export const isFolded = (repo: string): boolean => settings().folded.some((r) => same(r, repo))
export const fold = (repo: string): void => {
  const others = settings().folded.filter((r) => !same(r, repo))
  keepSettings({ folded: isFolded(repo) ? others : [...others, repo].slice(-MOST_FOLDED) })
}

/** What waits, its first page, once the device's own choice of repositories is known. */
export function usePending(): Reading<api.Pending> {
  void restore()
  return useSlot(() => (ready() ? pendingSlot() : null))
}

/** How many pages are asked for, on every page of the app that has them all. */
const [pagesAsked, askPages] = createSignal(1)
onSwitch(() => askPages(1))
/** Pages that brought nothing new and are passed over for one press. */
const EMPTY_PAGES = 4

export interface Paged extends Reading<api.Pending> {
  /** There is a page after the last one here. */
  more: Accessor<boolean>
  /** It is being read. */
  loading: Accessor<boolean>
  /** Why it is not here. */
  failed: Accessor<api.Problem | null>
  loadMore(): void
}

/**
 * What waits with the older pages the person asked for. Each begins where the
 * one before ends: when that moves, the ones after it are read again, and what
 * they had stays until then.
 */
export function usePages(): Paged {
  const first = usePending()
  const onScreen = useContext(OnScreen)
  /** The pages after the first, down to the first that is not here yet. */
  const chain = createMemo(() => {
    const out: Slot<api.Pending>[] = []
    let last = first.value()
    while (last?.next && out.length < pagesAsked() - 1) {
      const s = pendingSlot(last.next)
      out.push(s)
      last = s.value()
    }
    return out
  })
  createEffect(() => {
    for (const s of chain()) {
      s.held++
      onCleanup(() => s.held--)
    }
  })
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online || !onScreen()) return
    for (const s of chain()) onCleanup(untrack(() => s.follow()))
  })
  const end = () => chain()[chain().length - 1]
  const whole = createMemo<{ who: string; value: api.Pending | null }>(
    (was) => {
      const top = first.value()
      if (!top) return { who: '', value: null }
      const who = `${top.host}/${top.viewer.login} ${settings().repos?.join() ?? ''}`
      const read = chain().flatMap((s) => s.value() ?? [])
      const now = read.reduce(api.joined, top)
      const waits = read.length < chain().length
      if (!waits || !was.value || was.who !== who) return { who, value: now }
      return { who, value: api.joined(now, api.before(was.value, now)) }
    },
    { who: '', value: null },
  )
  const value = () => whole().value
  const more = () => !!value()?.next && !value()?.kept
  // One that failed and is asked for again is on its way, though its slot keeps the error until it is here.
  const failed = () => (end() && !end()?.value() && !end()?.busy() ? (end()?.error() ?? null) : null)
  const loading = () => !!end() && !end()?.value() && !failed()
  const many = () => value()?.repos.reduce((n, r) => n + r.items.length, 0) ?? 0
  // What one press still looks for: something that was not there.
  const [looking, look] = createSignal<{ had: number; left: number } | null>(null)
  createEffect(() => {
    const l = looking()
    if (!l || loading()) return
    if (failed() || !more() || many() > l.had || !l.left) return void look(null)
    look({ ...l, left: l.left - 1 })
    askPages(untrack(chain).length + 2)
  })
  return {
    ...first,
    value,
    more,
    failed,
    loading: () => loading() || !!looking(),
    loadMore() {
      if (failed()) return void end()?.load(true)
      if (!loading() && more()) look({ had: many(), left: EMPTY_PAGES })
    },
    async load(fresh) {
      await Promise.all([first.load(fresh), ...untrack(chain).map((s) => s.load(fresh))])
    },
  }
}
