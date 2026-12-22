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
  readRules,
  readSource,
  type Source,
} from './model/api'
import { type Kept, type Place, placesOf, readKept, unknownPlace } from './model/places'
import { type Clock, DAY, HOUR, midnight, SECOND, UTC } from './model/time'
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
  onItem: 'memory::on-item-changed',
  onBank: 'memory::on-bank-changed',
} as const

/** How many days the bars go back on a phone, and in a wide window. */
export const DAYS = 14
export const FAR = 35
let back = DAYS
const PAGE = 500
/** Memories read of one bank: past it, the newest are here and Find says so. */
const MOST = 3000

const [banks, setBanks] = createSignal<Banks | null>(null)
const [byBank, setByBank] = createSignal<Readonly<Record<string, readonly Memory[]>>>({})
const [rulesBy, setRulesBy] = createSignal<Readonly<Record<string, readonly string[]>>>({})
const [journal, setJournal] = createSignal<Journal | null>(null)
const [loadError, setLoadError] = createSignal('')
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

export { journal, loadError }

export const clock = (): Clock => journal()?.clock ?? UTC
export const moment = (): Moment => ({ clock: clock(), now: now() })
/** Whether there is something to show: every bank was read once. */
export const ready = (): boolean => banks() !== null && journal() !== null
export const settings = (): Banks => banks() ?? { banks: [], main: 'main', pins: 5, semantic: false }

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
  const placed = createMemo(() => placesOf(banks()?.banks ?? [], banks()?.main ?? 'main', keptHues()))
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

/** Learnt in the days read, not only given other words then, as the week counts it. */
export const learntOn = (m: Memory): number => shared.learnt().get(m.key) ?? 0

/** The memory that has this key now, or null: it is not told any more, or was never here. */
export const memory = (key: string): Memory | null => shared.index().get(whereabouts(key)) ?? null

// ── Reading ─────────────────────────────────────────────────────────────────

const read = (fn: string, payload: JsonObject) => iii.call(fn, payload, { timeoutMs: 20_000 })

const [beyond, setBeyond] = createSignal<Readonly<Record<string, number>>>({})
/** Memories there are and this did not read: the ones past the newest `MOST` of a bank. */
export const unread = (): number => Object.values(beyond()).reduce((n, x) => n + x, 0)

/** The memories of a bank, page by page. */
async function readBank(bank: string, more: JsonObject = {}): Promise<Memory[]> {
  const all = new Map<string, Memory>()
  let total = 0
  for (let offset = 0; offset < MOST; offset += PAGE) {
    const page = readList(await read(FN.list, { bank, limit: PAGE, offset, titles: true, until: true, ...more }), bank)
    for (const m of page.memories) all.set(m.key, m)
    total = page.total
    if (offset + PAGE >= total) break
  }
  if (!Object.keys(more).length) setBeyond((now) => ({ ...now, [bank]: total > MOST ? total - all.size : 0 }))
  return [...all.values()]
}

const readDays = async (): Promise<Journal> => {
  const ask = async (since: number) =>
    readJournal(await read(FN.journal, { since, zone: iii.env.timeZone, limit: 2000 }))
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

/** Every call of the worker in words a person can act on. */
export function why(e: unknown): string {
  const { code, message } = (e ?? {}) as { code?: string; message?: string }
  if (code === 'function_not_found') return 'The memory worker is not answering. It may be starting, or need an update.'
  if (code === 'timeout') return 'The memory worker took too long to answer.'
  if (message?.includes('memory_retired')) return 'newer words took its place. Change those instead.'
  return message || 'Something went wrong.'
}

// Bumped on each read, so an older answer never overwrites a newer one.
let generation = 0

export async function load(): Promise<void> {
  const mine = ++generation
  try {
    const [found] = await Promise.all([read(FN.banks, {}).then(readBanks), readHues()])
    const names = found.banks.map((b) => b.name)
    const [days, ...each] = await Promise.all([
      readDays(),
      ...names.map(async (bank) => {
        const [memories, rules] = await Promise.all([readBank(bank), read(FN.rules, { bank }).then(readRules)])
        return { bank, memories, rules }
      }),
    ])
    if (mine !== generation) return
    batch(() => {
      setNow(present())
      setBanks(found)
      setByBank(Object.fromEntries(each.map((b) => [b.bank, b.memories])))
      setRulesBy(Object.fromEntries(each.map((b) => [b.bank, b.rules])))
      setJournal(days)
      setLoadError('')
    })
  } catch (e) {
    if (mine === generation) setLoadError(why(e))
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
      ...[...changed].map(async (bank) => [bank, await readBank(bank)] as const),
    ])
    if (mine !== generation) return
    batch(() => {
      setNow(present())
      setByBank((all) => ({ ...all, ...Object.fromEntries(each) }))
      setJournal(days)
      setLoadError('')
    })
  } catch (e) {
    if (mine === generation) setLoadError(why(e))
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

/** What a bank does not tell any more, newest first, read while the calling scope lives and again when it changes. */
export function useGone(of: Accessor<readonly string[]>): Accessor<readonly Memory[] | null> {
  const [gone, setGone] = createSignal<readonly Memory[] | null>(null)
  const names = createMemo(() => of().join('\n'))
  let mine = 0
  createEffect(() => {
    const wanted = names()
    // The live ones changed: so may these.
    byBank()
    if (!wanted) return
    const turn = ++mine
    Promise.all(wanted.split('\n').map((bank) => readBank(bank, { include_superseded: true, until: false }))).then(
      (all) => {
        if (turn !== mine) return
        setGone(
          all
            .flat()
            .filter((m) => m.gone !== null)
            .sort((a, b) => (b.gone ?? 0) - (a.gone ?? 0)),
        )
      },
      // What was read before stays; the page says the rest.
      () => turn === mine && untrack(gone) === null && setGone([]),
    )
  })
  onCleanup(() => {
    mine++
  })
  return gone
}

/** What a memory used to say, newest first: what it took the place of, one after the other. */
export function useWas(of: Accessor<Memory | null>): Accessor<readonly Memory[]> {
  const gone = useGone(() => {
    const m = of()
    return m ? [m.bank] : []
  })
  return createMemo(() => {
    const m = of()
    const all = gone() ?? []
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
