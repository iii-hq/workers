/**
 * What the pages and the widgets share: one reading of every bank, kept
 * current by the worker's two events while something of the app is on
 * screen. One VM runs them all, so a Home with three widgets asks once.
 */

import {
  type Accessor,
  batch,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
} from '@iii-dev/native-ui'
import {
  type Banks,
  type Journal,
  keyOf,
  type Memory,
  readBanks,
  readJournal,
  readList,
  readMemory,
  readRules,
  readSource,
  type Source,
} from './model/api'
import { type Kept, type Place, placesOf, readKept, unknownPlace } from './model/places'
import { type Clock, DAY, HOUR, MINUTE, midnight, SECOND, UTC } from './model/time'
import { type Moment, untilOf } from './model/words'

export const FN = {
  banks: 'memory::bank::list',
  rules: 'memory::rule::list',
  list: 'memory::list',
  journal: 'memory::journal',
  transcript: 'memory::transcript',
  preview: 'memory::preview',
  save: 'memory::save',
  update: 'memory::update',
  correct: 'memory::correct',
  remove: 'memory::delete',
  supersede: 'memory::supersede',
  move: 'memory::move',
  restore: 'memory::restore',
  one: 'memory::get',
  onItem: 'memory::on-item-changed',
  onBank: 'memory::on-bank-changed',
} as const

/** How many days the bars go back on a phone, and in a wide window. */
export const DAYS = 14
export const FAR = 35
let back = DAYS
const PAGE = 500
/** Memories read of one bank, and of all of them: past it, the newest are here and the pages say how many are not. */
const MOST = 3000
const ALL = 5000
/** Changes read with the days. */
const CHANGES = 2000

const [banks, setBanks] = createSignal<Banks | null>(null)
const [byBank, setByBank] = createSignal<Readonly<Record<string, readonly Memory[]>>>({})
const [rulesBy, setRulesBy] = createSignal<Readonly<Record<string, readonly string[]>>>({})
const [journal, setJournal] = createSignal<Journal | null>(null)
const [loadError, setLoadError] = createSignal('')
/** Readings in a row that failed: the next one waits longer. */
const [failures, setFailures] = createSignal(0)
const failed = (e: unknown): void => {
  batch(() => {
    setLoadError(why(e))
    setFailures((n) => n + 1)
  })
}
const worked = (): void => {
  setLoadError('')
  setFailures(0)
  // A conversation that could not be read may be now.
  setSources((all) => new Map([...all].filter(([, s]) => s === 'reading' || s.missing !== 'unreadable')))
}
/** How far the device's clock is from the worker's, whose dates these are. */
let ahead = 0
const present = () => Date.now() + ahead
const [now, setNow] = createSignal(present())
/** Under this, the difference is the time an answer takes. */
const NEAR = 10 * SECOND
const readClock = (days: Journal): void => {
  const by = days.clock.now ? days.clock.now - Date.now() : 0
  ahead = Math.abs(by) < NEAR ? 0 : by
}
/** An instant of the worker's on this device's clock, for what the host counts by itself. */
export const onDevice = (at: number): number => {
  now()
  return at - ahead
}
/** Whether the device tells the worker's time, near enough for lanes of days: else what the host draws as now is not. */
export const onTime = (): boolean => Math.abs(onDevice(0)) < HOUR / 2

export { journal, loadError }

export const clock = (): Clock => journal()?.clock ?? UTC
export const moment = (): Moment => ({ clock: clock(), now: now() })
/** Whether there is something to show: every bank was read once. */
export const ready = (): boolean => banks() !== null && journal() !== null
export const settings = (): Banks => banks() ?? { banks: [], main: 'main', pins: 5, semantic: false, learns: true }
/** The changes read reach back to this instant; 0: they are all here. */
export const changesFrom = (): number => {
  const j = journal()
  return j && j.total > j.read ? (j.entries[j.entries.length - 1]?.at ?? 0) : 0
}

// ── Places ──────────────────────────────────────────────────────────────────

const HUES = 'hues'
const [keptHues, setKeptHues] = createSignal<Kept>({})
let huesRead: Promise<void> | null = null
/** The colors this device gave before: read before the first listing is shown, so none changes. */
const readHues = (): Promise<void> =>
  (huesRead ??= iii.storage.get(HUES).then(
    (stored) => void setKeptHues(readKept(stored)),
    () => undefined,
  ))

const shared = createRoot(() => {
  // The colors kept are read before the banks: what this adds to them changes no place.
  const placed = createMemo(() => placesOf(banks()?.banks ?? [], banks()?.main ?? 'main', untrack(keptHues)))
  createEffect(() => {
    const { kept } = placed()
    const before = untrack(keptHues)
    if (Object.entries(kept).every(([bank, hue]) => before[bank] === hue)) return
    const all = { ...before, ...kept }
    setKeptHues(all)
    void iii.storage.set(HUES, all as JsonObject).catch(() => undefined)
  })
  const memories = createMemo(() => Object.values(byBank()).flat())
  const index = createMemo(() => new Map(memories().map((m) => [m.key, m])))
  const learnt = createMemo(
    () =>
      new Map(
        (journal()?.entries ?? []).filter((e) => e.kind === 'learnt').map((e) => [keyOf(e.bank, e.id), e.at] as const),
      ),
  )
  return { learnt, places: createMemo(() => placed().places), memories, index }
})

/** The places there are: the person first, then repositories and agents, the largest first. */
export const places = (): readonly Place[] => shared.places()
export const place = (bank: string): Place => places().find((p) => p.bank === bank) ?? unknownPlace(bank)
/** What chats can be told, of every bank. */
export const memories = (): readonly Memory[] => shared.memories()
export const memoriesOf = (bank: string): readonly Memory[] => byBank()[bank] ?? []
/** How many it is told of, the ones not read here included. */
export const countOf = (bank: string): number => memoriesOf(bank).length + (beyond()[bank] ?? 0)
/** How many of these there are of each bank. */
export function perBank(all: readonly Memory[]): ReadonlyMap<string, number> {
  const n = new Map<string, number>()
  for (const m of all) n.set(m.bank, (n.get(m.bank) ?? 0) + 1)
  return n
}
export const rulesOf = (bank: string): readonly string[] => rulesBy()[bank] ?? []

/** How many rules a file holds: its list items, or itself. */
const rulesIn = (content: string): number => content.match(/^\s*(?:[-*+]|\d+[.)])\s+\S/gm)?.length ?? 1
export const ruleCount = (): number =>
  Object.values(rulesBy())
    .flat()
    .reduce((n, content) => n + rulesIn(content), 0)

/** Where a memory went when its words or its place changed here: its page goes with it. */
const [went, setWent] = createSignal<ReadonlyMap<string, string>>(new Map())
export function follow(from: string, to: string): void {
  setWent((all) => {
    const next = new Map(all)
    // Taken back: the way there is no way any more.
    next.delete(to)
    if (from !== to) next.set(from, to)
    return next
  })
}

/** The key it has now, told or not: of the last words, in the last place, it was given here. */
export function whereabouts(key: string): string {
  const seen = new Set<string>()
  let at = key
  while (!shared.index().has(at) && went().has(at) && !seen.has(at)) {
    seen.add(at)
    at = went().get(at) as string
  }
  return at
}

/** When one was learnt, in the days read, not only given other words then, as the week counts it; 0: not then. */
export const learntOn = (m: Memory): number => shared.learnt().get(m.key) ?? 0

/** Of ones that were not told any more, those that still are not. */
export function stillGone(all: readonly Memory[]): readonly Memory[] {
  const [index, moved] = [shared.index(), went()]
  return all.filter((m) => !index.has(m.key) && !(moved.has(m.key) && memory(m.key)))
}

/** The ones `keep` takes, of thousands: what it looks at is read once. */
export function those(
  all: readonly Memory[],
  keep: (m: Memory, at: Moment, learnt: number) => boolean,
): readonly Memory[] {
  const [at, learnt] = [moment(), shared.learnt()]
  return all.filter((m) => keep(m, at, learnt.get(m.key) ?? 0))
}

/** The memory that has this key now, or null: it is not told any more, or was never here. */
export const memory = (key: string): Memory | null => shared.index().get(whereabouts(key)) ?? null

// ── Reading ─────────────────────────────────────────────────────────────────

const read = (fn: string, payload: JsonObject) => iii.call(fn, payload, { timeoutMs: 20_000 })

const [beyond, setBeyond] = createSignal<Readonly<Record<string, number>>>({})
/** Memories there are and this did not read: the ones past the newest `MOST` of a bank. */
export const unread = (): number => Object.values(beyond()).reduce((n, x) => n + x, 0)

/** How many of each bank are read, so that all of them fit: the largest give way first. */
function shareOf(banks: Banks): number {
  const fits = (most: number) => banks.banks.reduce((n, b) => n + Math.min(b.memories, most), 0) <= ALL
  let most = MOST
  while (most > 100 && !fits(most)) most -= 100
  return most
}

interface Part {
  bank: string
  memories: Memory[]
  /** How many there are and were not read. */
  beyond: number
}

/** The newest `most` memories of a bank, page by page. */
async function readBank(bank: string, most: number, more: JsonObject = {}): Promise<Part> {
  const all = new Map<string, Memory>()
  let total = 0
  for (let offset = 0; offset < most; offset += PAGE) {
    const limit = Math.min(PAGE, most - offset)
    const page = readList(await read(FN.list, { bank, limit, offset, titles: true, until: true, ...more }), bank)
    for (const m of page.memories) all.set(m.key, m)
    total = page.total
    if (offset + limit >= total) break
  }
  return { bank, memories: [...all.values()], beyond: total > most ? total - all.size : 0 }
}

const readDays = async (): Promise<Journal> => {
  const ask = async (since: number) =>
    readJournal(await read(FN.journal, { since, zone: iii.env.timeZone, limit: CHANGES }))
  const days = await ask(present() - (back - 1) * DAY)
  const before = ahead
  readClock(days)
  // The device's clock is wrong: these are not the last days.
  return Math.abs(ahead - before) < HOUR ? days : ask(present() - (back - 1) * DAY)
}

/** Reads the days further back, for as long as the app is open. */
export async function reach(days: number): Promise<void> {
  if (days <= back) return
  back = days
  // Not read yet: the first reading takes them.
  if (!untrack(journal)) return
  try {
    const read = await readDays()
    if (days === back) setJournal(read)
  } catch {
    // The days there are stay; the next change reads them all.
  }
}

/** The days of the bars, today last. */
export const lastDays = (n: number) => journal()?.days.slice(-n) ?? []

/** What `why` says of one that was deleted for good, or never was. */
export const NOT_THERE = 'it is not there any more.'

/** Every call of the worker in words a person can act on. */
export function why(e: unknown): string {
  const { code, message } = (e ?? {}) as { code?: string; message?: string }
  if (code === 'function_not_found') return 'The memory worker is not answering. It may be starting, or need an update.'
  if (code === 'timeout') return 'The memory worker took too long to answer.'
  if (message?.includes('no live memory replaced it')) return 'it was forgotten meanwhile.'
  if (message?.includes('memory_retired')) return 'newer words took its place. Change those instead.'
  if (/(memory|bank)_not_found/.test(message ?? '')) return NOT_THERE
  // The worker's own words, without the name of their kind.
  return message?.replace(/^[a-z]+(_[a-z]+)*: /, '') || 'Something went wrong.'
}

// Bumped on each read, so an older answer never overwrites a newer one.
let generation = 0

export async function load(): Promise<void> {
  const mine = ++generation
  try {
    const [found] = await Promise.all([read(FN.banks, {}).then(readBanks), readHues()])
    const names = found.banks.map((b) => b.name)
    const most = shareOf(found)
    const [days, ...each] = await Promise.all([
      readDays(),
      ...names.map(async (bank) => {
        const [part, rules] = await Promise.all([readBank(bank, most), read(FN.rules, { bank }).then(readRules)])
        return { ...part, rules }
      }),
    ])
    if (mine !== generation) return
    batch(() => {
      setNow(present())
      setBanks(found)
      setByBank(Object.fromEntries(each.map((b) => [b.bank, b.memories])))
      setBeyond(Object.fromEntries(each.map((b) => [b.bank, b.beyond])))
      setRulesBy(Object.fromEntries(each.map((b) => [b.bank, b.rules])))
      setJournal(days)
      worked()
    })
  } catch (e) {
    if (mine === generation) failed(e)
  }
}

/** Reads again the banks that changed, and the days. */
async function reload(changed: ReadonlySet<string>): Promise<void> {
  const known = untrack(banks)
  if (!known || ![...changed].every((bank) => known.banks.some((b) => b.name === bank))) return load()
  const mine = ++generation
  try {
    const [days, ...each] = await Promise.all([
      readDays(),
      ...[...changed].map((bank) => readBank(bank, shareOf(known))),
    ])
    if (mine !== generation) return
    batch(() => {
      setNow(present())
      setByBank((all) => ({ ...all, ...Object.fromEntries(each.map((b) => [b.bank, b.memories])) }))
      setBeyond((all) => ({ ...all, ...Object.fromEntries(each.map((b) => [b.bank, b.beyond])) }))
      setJournal(days)
      worked()
    })
  } catch (e) {
    if (mine === generation) failed(e)
  }
}

/** Shows at once what a write of this app answered; the worker's event brings the rest. */
export function put(...written: Memory[]): void {
  batch(() => {
    setNow(present())
    for (const m of written) {
      const before = untrack(byBank)[m.bank] ?? []
      const old = before.find((x) => x.key === m.key)
      const others = before.filter((x) => x.key !== m.key)
      const known = { ...m, title: old?.title ?? m.title, until: untilOf(m) }
      setByBank((all) => ({ ...all, [m.bank]: m.gone === null ? [known, ...others] : others }))
    }
  })
}

// ── Following the worker ────────────────────────────────────────────────────

function watch(): () => void {
  return createRoot((dispose) => {
    let soon: ReturnType<typeof setTimeout> | undefined
    let changed = new Set<string>()
    const later = (act: () => void) => {
      clearTimeout(soon)
      soon = setTimeout(act, 150)
    }
    let whole = false
    const run = () => {
      const [all, some] = [whole, changed]
      whole = false
      changed = new Set()
      void (all ? load() : reload(some))
    }
    const items = iii.on(FN.onItem, {}, (event) => {
      const { bank } = (event ?? {}) as { bank?: unknown }
      if (typeof bank === 'string') changed.add(bank)
      else whole = true
      later(run)
    })
    const lists = iii.on(FN.onBank, {}, () => {
      whole = true
      later(run)
    })
    onCleanup(() => {
      clearTimeout(soon)
      items()
      lists()
    })
    // Observe first, then read: nothing falls between. A worker that does not tell its changes still answers.
    void Promise.allSettled([items.ready, lists.ready]).then(() => load())

    let wasOnline = iii.env.online
    createEffect(() => {
      const online = iii.env.online
      if (online && !wasOnline) void load()
      wasOnline = online
    })
    // A worker that starts again tells nobody: what is here is old until it is read.
    createEffect(() => {
      const n = failures()
      if (!n || !iii.env.online) return
      const timer = setTimeout(() => void load(), Math.min(MINUTE, 5 * SECOND * 2 ** (n - 1)))
      onCleanup(() => clearTimeout(timer))
    })
    // Today becomes yesterday, and what runs out does so without an event.
    createEffect(() => {
      const from = now()
      const nextDay = midnight(clock(), from, 1)
      const ends = memories().flatMap((m) => (m.until && m.until > from ? [m.until] : []))
      const next = Math.min(nextDay, from + HOUR, ...ends)
      const timer = setTimeout(
        () => (present() >= nextDay ? void load() : setNow(present())),
        Math.max(SECOND, next - present() + 20),
      )
      onCleanup(() => clearTimeout(timer))
    })
    return dispose
  })
}

let watchers = 0
let stop: (() => void) | null = null

/** In a page or a widget: follow the worker while it is on screen. */
export function useMemory(): void {
  createEffect(() => {
    if (!iii.env.visible) return
    if (watchers++ === 0) stop = untrack(watch)
    onCleanup(() => {
      if (--watchers > 0) return
      stop?.()
      stop = null
    })
  })
}

// ── What a screen asks for by itself ────────────────────────────────────────

const [sources, setSources] = createSignal<ReadonlyMap<string, Source | 'reading'>>(new Map())
/** The part of the conversation a memory came from, read once while the app is open. */
export function sourceOf(m: Memory | null): Source | null {
  if (!m?.session) return null
  const found = sources().get(m.key)
  if (found) return found === 'reading' ? null : found
  const set = (s: Source | 'reading') => setSources((all) => new Map(all).set(m.key, s))
  queueMicrotask(() => {
    if (untrack(sources).has(m.key)) return
    set('reading')
    read(FN.transcript, { bank: m.bank, id: m.id }).then(
      (raw) => set(readSource(raw)),
      () => set({ lines: [], title: null, missing: 'unreadable' }),
    )
  })
  return null
}

/** What a bank does not tell any more, read once until the bank changes: many rows ask for it. */
const goneOf = new Map<string, { of: unknown; part: Promise<Part> }>()
function readGone(bank: string): Promise<Part> {
  const of = untrack(byBank)[bank]
  const had = goneOf.get(bank)
  if (had && had.of === of) return had.part
  const part = readBank(bank, MOST, { include_superseded: true, until: false }).then((all) => ({
    ...all,
    memories: all.memories.filter((m) => m.gone !== null),
  }))
  goneOf.set(bank, { of, part })
  part.catch(() => goneOf.get(bank)?.part === part && goneOf.delete(bank))
  return part
}

export interface Gone {
  /** Newest first; null: not read yet. */
  all: Accessor<readonly Memory[] | null>
  /** Why the last reading gave nothing. */
  error: Accessor<string>
  /** How many records of those banks were not read, told or not. */
  beyond: Accessor<number>
}

/** What some banks do not tell any more, read while the calling scope lives and again when they change. */
export function useGone(of: Accessor<readonly string[]>): Gone {
  const [read, setRead] = createSignal<{ all: readonly Memory[]; beyond: number } | null>(null)
  const [error, setError] = createSignal('')
  const names = createMemo(() => of().join('\n'))
  let mine = 0
  createEffect(() => {
    const wanted = names()
    // The live ones changed: so may these.
    byBank()
    if (!wanted) return
    const turn = ++mine
    Promise.all(wanted.split('\n').map(readGone)).then(
      (parts) => {
        if (turn !== mine) return
        batch(() => {
          setError('')
          setRead({
            all: parts.flatMap((p) => p.memories).sort((a, b) => (b.gone ?? 0) - (a.gone ?? 0)),
            beyond: parts.reduce((n, p) => n + p.beyond, 0),
          })
        })
      },
      (e: unknown) => turn === mine && setError(why(e)),
    )
  })
  onCleanup(() => {
    mine++
  })
  return { all: () => read()?.all ?? null, error, beyond: () => read()?.beyond ?? 0 }
}

/** One memory by its key, told or not; `here`: why there is none, once that is known. */
export function useOne(from: Accessor<string>): { m: Accessor<Memory | null>; none: Accessor<string | null> } {
  const key = () => whereabouts(from())
  const bank = () => key().slice(0, key().indexOf('/'))
  const missing = createMemo(() => ready() && !memory(key()))
  const gone = useGone(() => (missing() && bank() ? [bank()] : []))
  const listed = createMemo(() => gone.all()?.find((m) => m.key === key()) ?? null)
  const [alone, setAlone] = createSignal<{ key: string; m: Memory | null; error: string } | null>(null)
  // Not among the ones read: a bank can hold more, and it is asked for by itself.
  createEffect(() => {
    const at = key()
    if (!missing() || listed() || (gone.all() === null && !gone.error())) return
    let mine = true
    onCleanup(() => {
      mine = false
    })
    read(FN.one, { bank: untrack(bank), id: at.slice(at.indexOf('/') + 1) }).then(
      (raw) => mine && setAlone({ key: at, m: readMemory((raw as JsonObject).memory, untrack(bank)), error: '' }),
      (e: unknown) => mine && setAlone({ key: at, m: null, error: why(e) }),
    )
  })
  const asked = () => (alone()?.key === key() ? alone() : null)
  const m = createMemo<Memory | null>((last) => memory(key()) ?? listed() ?? asked()?.m ?? last, null)
  return { m, none: () => (m() ? null : (asked()?.error ?? null)) }
}

/** What a memory used to say, newest first: what it took the place of, one after the other. */
export function useWas(of: Accessor<Memory | null>): Accessor<readonly Memory[]> {
  const gone = useGone(() => {
    const m = of()
    return m ? [m.bank] : []
  })
  return createMemo(() => {
    const m = of()
    const all = gone.all() ?? []
    if (!m) return []
    const out: Memory[] = []
    let at = [m.id]
    while (at.length && out.length < 20) {
      const before = all.filter((g) => g.into !== null && at.includes(g.into) && !out.includes(g))
      out.push(...before)
      at = before.map((g) => g.id)
    }
    return out.sort((a, b) => (b.gone ?? 0) - (a.gone ?? 0))
  })
}

export const keyFrom = (params: JsonObject): string => keyOf(String(params.bank ?? ''), String(params.id ?? ''))

export function toast(text: string, kind: 'info' | 'success' | 'error' = 'info'): void {
  void iii.ui.toast(text, kind)
}

export function copy(text: string, said: string): void {
  iii.clipboard.writeText(text).then(
    () => toast(said),
    (e: unknown) => toast(`Couldn’t copy it: ${why(e)}`, 'error'),
  )
}
