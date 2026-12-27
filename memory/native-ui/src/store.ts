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
  type Embedding,
  type Journal,
  joined,
  keyOf,
  type Memory,
  readBanks,
  readJournal,
  readList,
  readMemory,
  readRules,
  readSource,
  renewed,
  type Source,
} from './model/api'
import { type Goes, readSends, type Sends } from './model/goes'
import { descending } from './model/order'
import { type Kept, type Place, placesOf, readKept, unknownPlace } from './model/places'
import { type Clock, DAY, HOUR, MINUTE, midnight, SECOND, UTC } from './model/time'
import { type Moment, untilOf } from './model/words'
import { nextStep } from './slices'
import {
  byBank,
  isAside,
  mark,
  memory,
  setByBank,
  setLately,
  settle,
  settleAll,
  toldOf,
  under,
  whatIs,
  whoAt,
  whoOf,
  words,
} from './who'

export { mark, memory }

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
  providers: 'memory::providers',
  localOnly: 'memory::local-only',
  onItem: 'memory::on-item-changed',
  onBank: 'memory::on-bank-changed',
  onConfig: 'memory::on-config-change',
} as const

/** How many days the bars go back on a phone, and in a wide window. */
export const DAYS = 14
export const FAR = 35
let back = DAYS
const PAGE = 500
/** A bank's first page, asked for before anybody knows how long its memories are. */
const FIRST = 100
/** Memories read of one bank, and of all of them: past it, the newest are here and the pages say how many are not. */
const MOST = 3000
const ALL = 5000
/** Changes read with the days, of all the banks; and of one, however many there are. */
const CHANGES = 2000
const SOME = 300
/** Memories read by themselves when they change; more of one bank, and it is read whole. */
const FEW = 200

const [banks, setBanks] = createSignal<Banks | null>(null)
const [rulesBy, setRulesBy] = createSignal<Readonly<Record<string, readonly string[]>>>({})
/** What each bank learnt and dropped, by its name. */
const [daysOf, setDaysOf] = createSignal<Readonly<Record<string, Journal>> | null>(null)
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
/** What is on screen says days, and at most minutes: within one, no row is written again. */
const goOn = (): void => {
  if (Math.abs(present() - untrack(now)) >= MINUTE) setNow(present())
}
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

export { loadError }
/** What was learnt and dropped, of every bank. */
export const journal = (): Journal | null => shared.journal()

export const clock = (): Clock => shared.clock()
export const moment = (): Moment => ({ clock: clock(), now: now() })
/** Whether there is something to show: every bank was read once. */
export const ready = (): boolean => banks() !== null && journal() !== null
export const settings = (): Banks => banks() ?? NONE
const NONE: Banks = {
  banks: [],
  main: 'main',
  pins: 5,
  semantic: false,
  learns: true,
  embedding: null,
  words: true,
}

/** Where its text goes; null: not known now, and `untold` says why, or a worker that does not say. */
export const [sends, setSends] = createSignal<Sends | null>(null)
const [silence, setSilence] = createSignal<{ why: string; absent: boolean } | null>(null)
/** Why nobody can tell now where it goes; '': it is told, or the worker is one of before, that never says it. */
export const untold = (): string => {
  const no = silence()
  return no && !(no.absent && !settings().words) ? no.why : ''
}
let asks = 0
/** How often it is asked again while a page is on screen: nobody tells when the router picks another. */
const OFTEN = 30 * SECOND
/** And while there is no answer to go by. */
const SOON = 5 * SECOND
let pages = 0
let soon: ReturnType<typeof setTimeout> | undefined
/** Reads it by itself: it asks the router, which may be slow, and nothing waits for it. */
export async function readWhere(): Promise<void> {
  const mine = ++asks
  clearTimeout(soon)
  let found: Sends | null = null
  let no = { why: 'The memory worker answered something else.', absent: false }
  try {
    found = readSends(await iii.call(FN.providers, {}, { timeoutMs: 10_000 }))
  } catch (e) {
    no = { why: why(e), absent: (e as { code?: string } | null)?.code === 'function_not_found' }
  }
  if (mine !== asks) return
  batch(() => {
    setSends(found)
    setSilence(found ? null : no)
  })
  if (pages) soon = setTimeout(() => void readWhere(), found ? OFTEN : SOON)
}
/** In a page: where its text goes stays what it is now, also when the person is back from one over it. */
export function useWhere(): void {
  createEffect(() => {
    if (!iii.env.visible) return
    // The first time it is read with all the rest.
    if (pages++ === 0 && asks) void readWhere()
    onCleanup(() => {
      pages--
      if (!pages) clearTimeout(soon)
      else if (untrack(() => iii.env.visible)) void readWhere()
    })
  })
}
/** Where it would go with any provider allowed: a draft, which changes nothing. */
export const wouldSend = (): Promise<Sends | null> =>
  iii.call(FN.providers, { local_only: false }, { timeoutMs: 10_000 }).then(readSends, () => null)

/** Whether its text may go only to models on the engine's computer: in force once the worker answers. Why not, or ''. */
export async function onlyThere(on: boolean): Promise<string> {
  try {
    await iii.call(FN.localOnly, { on }, { timeoutMs: 20_000 })
  } catch (e) {
    return why(e)
  } finally {
    await readWhere()
  }
  return ''
}

const UNNAMED: Embedding = { model: 'a model it can’t name', provider: null, here: false }
/** Who compares by meaning, once one answered. Where it runs is the router's word, when the worker tells it. */
export function embedder(): Embedding | null {
  const { embedding } = settings()
  const goes: Goes | undefined = sends()?.meaning
  if (!embedding || !(goes || untold())) return embedding
  // Who answered last need not be who answers next.
  if (!goes || (goes.state === 'ready' && !goes.name)) return UNNAMED
  if (goes.state !== 'ready') return null
  const here = goes.where === 'local'
  const model = goes.model ?? (goes.id === embedding.provider ? embedding.model : null)
  // The next one it goes to never answered: its name is all there is.
  return model ? { model, provider: goes.name, here } : { model: goes.name ?? embedding.model, provider: null, here }
}

/** The changes read reach back to this instant; 0: they are all here. */
export const changesFrom = (): number => journal()?.from ?? 0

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
  const journal = createMemo(() => {
    const all = daysOf()
    return all && joined(Object.values(all))
  })
  // Each reading brings it again: while it says the same it is the same.
  const clock = createMemo<Clock>((was) => {
    const read = journal()?.clock ?? UTC
    const same = was.timezone === read.timezone && JSON.stringify(was.offsets) === JSON.stringify(read.offsets)
    return same ? was : read
  }, UTC)
  const memories = createMemo(() => Object.values(byBank()).flat())
  const learnt = createMemo(
    () =>
      new Map(
        (journal()?.entries ?? []).filter((e) => e.kind === 'learnt').map((e) => [keyOf(e.bank, e.id), e.at] as const),
      ),
  )
  return { journal, clock, learnt, places: createMemo(() => placed().places), memories }
})

/** The places there are: the person first, then repositories and agents, the largest first. */
export const places = (): readonly Place[] => shared.places()
export const place = (bank: string): Place => places().find((p) => p.bank === bank) ?? unknownPlace(bank)
/** What chats can be told, of every bank. */
export const memories = (): readonly Memory[] => shared.memories()
/** The same, the last said first: put in order when something asks for it, once. */
export const recent = (): readonly Memory[] => {
  const all = memories()
  if (all !== ordered.of) {
    ordered = { of: all, by: descending(all, (m) => m.last) }
  }
  return ordered.by
}
let ordered: { of: readonly Memory[]; by: readonly Memory[] } = { of: [], by: [] }
export const memoriesOf = (bank: string): readonly Memory[] => byBank()[bank] ?? []

/** How many it is told of, the ones not read here included. */
export const countOf = (bank: string): number => memoriesOf(bank).length + (beyond()[bank] ?? 0)
export const rulesOf = (bank: string): readonly string[] => rulesBy()[bank] ?? []

/** How many rules a file holds: its list items, or itself. */
const rulesIn = (content: string): number => content.match(/^\s*(?:[-*+]|\d+[.)])\s+\S/gm)?.length ?? 1
export const ruleCount = (): number =>
  Object.values(rulesBy())
    .flat()
    .reduce((n, content) => n + rulesIn(content), 0)

/** When one was learnt, in the days read, not only given other words then, as the week counts it; 0: not then. */
export const learntOn = (m: Memory): number => shared.learnt().get(m.key) ?? 0
/** The same of all of them, by their key. */
export const learning = (): ReadonlyMap<string, number> => shared.learnt()

// ── Where one went ──────────────────────────────────────────────────────────

/** Where one went that left with no word of where: the key it has there, by its mark as it left. */
const ways = new Map<string, string>()
const LEFT: readonly string[] = ['forgotten', 'replaced', 'moved']

/**
 * How it left, by the worker's journal, which keeps saying so whatever is written elsewhere since; null: what made it
 * was taken back, as if it had never been, or as it had left once before.
 */
async function howLeft(m: Memory): Promise<string | null> {
  if (m.written !== m.gone) return null
  const day = { since: m.gone, zone: iii.env.timeZone, ids: [m.id], limit: FEW }
  const { entries } = readJournal(await read(FN.journal, { bank: m.bank, ...day }))
  return entries.find((e) => LEFT.includes(e.kind))?.kind ?? null
}
/** The records of these ids in these banks, told or not. */
async function recordsOf(ids: string[], banks: readonly string[]): Promise<Memory[]> {
  const asked = { ids, include_superseded: true, titles: true, until: true }
  const letters = ids.length * LONGEST
  const all = await Promise.all(
    banks.map((bank) => inTurn(letters, async () => readList(await read(FN.list, { bank, ...asked }), bank).memories)),
  )
  // An older worker answers a page instead.
  return all.flat().filter((m) => ids.includes(m.id))
}
/**
 * The key it has in the place it was taken to, which the journal does not name. The worker writes there in the instant
 * it leaves here; written again since, it is the only one of that memory that was, but for places it only went
 * through or came back from. With two of them nobody can tell which, and it is not followed.
 */
async function wayOf(m: Memory, banks: readonly string[], told: Told): Promise<string | null> {
  const how = await howLeft(m)
  if (how === null) return backAs(m, told())
  if (how !== 'moved') return null
  const at = m.gone ?? 0
  const others = await recordsOf(
    [m.id],
    banks.filter((bank) => bank !== m.bank),
  )
  const since = others.filter((x) => x.first === m.first && x.written >= at)
  // Another one can have been written in that very instant.
  const there = since.filter((x) => x.gone === null && x.written === at)
  if (there.length === 1) return there[0].key
  const through = await Promise.all(
    since.map(async (x) => x.gone !== null && !x.into && (await howLeft(x)) !== 'forgotten'),
  )
  const stays = since.filter((_, i) => !through[i])
  return stays.length === 1 ? stays[0].key : null
}
/** What is told, as this reading found it. */
type Told = () => readonly Memory[]
/** What one is again whose making was taken back: the only one told since that was learnt when it was. */
function backAs(m: Memory, told: readonly Memory[]): string | null {
  const back = told.filter((x) => x.gone === null && x.first === m.first && x.written >= m.written)
  return back.length === 1 ? back[0].key : null
}
/** Goes after one that left, from record to record, as far as it is sure; `became` takes the same way. Where it is told now. */
async function goAfter(m: Memory, banks: readonly string[], told: Told): Promise<Memory | null> {
  const seen = new Set<string>()
  let at: Memory | undefined = m
  while (at && at.gone !== null && !seen.has(at.key)) {
    seen.add(at.key)
    const way = at.into ? keyOf(at.bank, at.into) : await wayOf(at, banks, told)
    if (!way) return null
    if (!at.into) ways.set(mark(at), way)
    const [bank, id] = [way.slice(0, way.indexOf('/')), way.slice(way.indexOf('/') + 1)]
    const [next]: Memory[] = await recordsOf([id], [bank])
    if (next && next.gone !== null) setLately((all) => new Map(all).set(way, next))
    at = next
  }
  return at?.gone === null ? at : null
}
/**
 * Of what was just read, the ones that left with words begun for them: where they are told now, those that are. One that
 * can't be looked for stays where it was.
 */
async function lookFor(some: readonly Memory[], banks: readonly string[], told: Told): Promise<readonly Memory[]> {
  const left = some.filter((m) => m.gone !== null && words().some(({ from }) => from.first === m.first))
  const found = left.map(async (m) => {
    try {
      return (await goAfter(m, banks, told)) ?? []
    } catch {
      return []
    }
  })
  return (await Promise.all(found)).flat()
}
/** How long what was read waits for where the ones that left went, so that both are drawn in one step. */
const A_MOMENT = 500
/** Those, when they come soon; null: they are looked for still, and what was read is not kept from being drawn. */
const inAMoment = (found: Promise<readonly Memory[]>): Promise<readonly Memory[] | null> =>
  new Promise((resolve) => {
    const late = setTimeout(() => resolve(null), A_MOMENT)
    void found.then((all) => {
      clearTimeout(late)
      resolve(all)
    })
  })
/** They came after that was drawn: the words go along then. With all of it read again since, that looks for itself. */
function follow(found: Promise<readonly Memory[]>): void {
  const before = wholes
  void found.then((all) => {
    if (wholes !== before) return
    batch(() => {
      goOn()
      arrive(all)
      settleAll(untrack(now))
    })
  })
}
/** Its new place may be read later than the one it left: it is shown there in one step with that. */
function arrive(found: readonly Memory[]): void {
  for (const m of found) {
    // There already, or written here since that was asked for.
    if ((untrack(() => under(m.key))?.revision ?? -1) >= m.revision) continue
    const others = untrack(byBank)[m.bank]?.filter((x) => x.key !== m.key)
    if (others) setByBank((all) => ({ ...all, [m.bank]: [m, ...others] }))
  }
}
/** What one that is not told any more became, whoever did it: other words, the same elsewhere, or what it was. */
export function became(m: Memory): Memory | null {
  const seen = new Set<string>()
  let at: Memory | undefined = m
  while (at && at.gone !== null && !seen.has(at.key)) {
    seen.add(at.key)
    const way: string | undefined = at.into ? keyOf(at.bank, at.into) : ways.get(mark(at))
    at = way === undefined ? undefined : under(way)
  }
  // One that others took the place of was learnt another day: that is not this one.
  return at?.gone === null && at.first === m.first ? at : null
}

/** Where else the very same words are told: of one that left, that may be it, and nobody can say so for sure. */
export const elsewhere = (m: Memory): string => {
  if (m.gone === null || m.into) return ''
  // By the words: one whose words were changed in place has the id of the ones before.
  const banks = memories().flatMap((x) => (x.text === m.text ? [place(x.bank).where] : []))
  return [banks.slice(0, -1).join(', '), ...banks.slice(-1)].filter(Boolean).join(' and ')
}

/** What this app wrote: `<key> <revision>`. */
const ours = new Set<string>()
export const isOurs = (m: Memory): boolean => ours.has(mark(m))

// ── Reading ─────────────────────────────────────────────────────────────────

const read = (fn: string, payload: JsonObject) => iii.call(fn, payload, { timeoutMs: 20_000 })

/**
 * Letters of answers that may be on their way at once. The host hands over all
 * that came in one step, and a megabyte takes some 40 ms of a computer: past
 * this, one waits for the other.
 */
const ROOM = 600_000
let room = ROOM
const line: { letters: number; go: () => void }[] = []
async function inTurn<T>(expected: number, ask: () => Promise<T>): Promise<T> {
  const letters = Math.min(expected, ROOM)
  if (line.length || letters > room) await new Promise<void>((go) => line.push({ letters, go }))
  else room -= letters
  try {
    return await ask()
  } finally {
    room += letters
    while (line.length && line[0].letters <= room) {
      const next = line.shift()
      room -= next?.letters ?? 0
      next?.go()
    }
  }
}
/** What a memory takes in an answer besides its words, and what one takes at most. */
const AROUND = 400
const LONGEST = 2000 + AROUND
/** Letters a memory of each bank takes, as read last: how many are asked for at once. */
const each = new Map<string, number>()
const lettersIn = (some: readonly Memory[]): number =>
  some.reduce((n, m) => n + m.text.length + AROUND, 0) / Math.max(1, some.length)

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
  memories: readonly Memory[]
  /** How many there are and were not read. */
  beyond: number
}
const byName = <K extends 'memories' | 'beyond'>(parts: readonly Part[], of: K): Record<string, Part[K]> =>
  Object.fromEntries(parts.map((p) => [p.bank, p[of]]))

/** The newest `most` memories of a bank, page by page: as many at once as their letters allow. */
async function readBank(bank: string, most: number, more: JsonObject = {}): Promise<Part> {
  const all = new Map<string, Memory>()
  const there = untrack(banks)?.banks.find((b) => b.name === bank)?.memories ?? PAGE
  let [offset, total] = [0, 0]
  while (offset < most) {
    const letters = each.get(bank) ?? LONGEST
    const fit = each.has(bank) ? Math.floor(ROOM / 2 / letters) : FIRST
    const limit = Math.max(1, Math.min(PAGE, fit, most - offset))
    const asked = { bank, limit, offset, titles: true, until: true, ...more }
    const page = await inTurn(Math.min(limit, there) * letters, async () => readList(await read(FN.list, asked), bank))
    for (const m of page.memories) all.set(m.key, m)
    if (page.memories.length) each.set(bank, lettersIn(page.memories))
    total = page.total
    offset += limit
    if (offset >= total) break
  }
  return { bank, memories: [...all.values()], beyond: total > most ? total - all.size : 0 }
}

interface Whole extends Part {
  /** Of the ones words were begun for, those that left. */
  gone: readonly Memory[]
}
/** A bank read whole, and how the memories words were begun for left it: no event may have said it. */
async function readWhole(bank: string, most: number): Promise<Whole> {
  const part = await readBank(bank, most)
  const there = new Set(part.memories.map((m) => m.id))
  const ids = words().flatMap(({ who }) => {
    const m = whatIs(who)
    // One that is aside comes back when its key is its own again.
    const id = m && (isAside(m) ? m.into : m.id)
    return m?.bank === bank && id && !there.has(id) ? [id] : []
  })
  if (!ids.length) return { ...part, gone: [] }
  const left = await recordsOf([...new Set(ids)], [bank])
  // Told still: it is among the ones past the newest.
  const more = left.filter((m) => m.gone === null)
  return {
    ...part,
    memories: [...part.memories, ...more],
    beyond: Math.max(0, part.beyond - more.length),
    gone: left.filter((m) => m.gone !== null),
  }
}
/** The same, as it is when it is drawn. */
function wholeNow(part: Whole): Part {
  const { bank, memories, beyond, gone } = part
  left(bank, new Set(gone.map((m) => m.id)), gone)
  return { bank, memories: fresh(bank, memories), beyond }
}

/** What changed of a bank: these memories; null: too many, or not known which. */
type Changed = Set<string> | null

/** Those, and what had taken their place: with the old one back, the new one was learnt that day after all. */
function besides(ids: Changed, had: Journal): Changed {
  const into = had.entries.flatMap((e) => (e.into && ids?.has(e.id) ? [e.into] : []))
  return ids && new Set([...ids, ...into])
}

/** The days of these banks; `''`: of all, when there is none. Of one read before, only what changed. */
async function readDays(of: ReadonlyMap<string, Changed>): Promise<Record<string, Journal>> {
  const names = [...of.keys()]
  const share = Math.max(SOME, Math.floor(CHANGES / Math.max(1, names.length)))
  const reached = back
  const ask = async () => {
    const since = present() - (reached - 1) * DAY
    const all = names.map((bank) => {
      const letters = each.get(bank) ?? AROUND
      const limit = Math.min(share, Math.floor(ROOM / letters))
      const asked: JsonObject = { since, zone: iii.env.timeZone, limit, ...(bank ? { bank } : {}) }
      const had = untrack(daysOf)?.[bank]
      const ids = had && besides(of.get(bank) ?? null, had)
      if (ids && ids.size <= FEW) {
        return inTurn(ids.size * letters, async () => {
          const some = readJournal(await read(FN.journal, { ...asked, ids: [...ids] }))
          return [bank, renewed(had, some, ids)] as const
        })
      }
      return inTurn(limit * letters, async () => [bank, readJournal(await read(FN.journal, asked))] as const)
    })
    return Promise.all(all)
  }
  let days = await ask()
  const before = ahead
  if (days.length) readClock(days[0][1])
  // The device's clock is wrong: these are not the last days.
  if (Math.abs(ahead - before) >= HOUR) days = await ask()
  // A wider page opened meanwhile.
  if (back !== reached) for (const bank of names) stale.days.set(bank, null)
  return Object.fromEntries(days)
}

/** Reads the days further back, for as long as the app is open. */
export function reach(days: number): void {
  if (days <= back) return
  back = days
  // Not read yet: the first reading takes them.
  for (const bank of Object.keys(untrack(daysOf) ?? {})) stale.days.set(bank, null)
  void catchUp()
}

/** The days of the bars, today last. */
export const lastDays = (n: number) => journal()?.days.slice(-n) ?? []

/** What `why` says of one that was deleted for good, or never was. */
export const NOT_THERE = 'it is not there any more.'
export const PLACE_GONE = 'that place was deleted.'

/** Every call of the worker in words a person can act on. */
export function why(e: unknown): string {
  const { code, message } = (e ?? {}) as { code?: string; message?: string }
  if (code === 'function_not_found') return 'The memory worker is not answering. It may be starting, or need an update.'
  if (code === 'timeout') return 'The memory worker took too long to answer.'
  if (message?.includes('no live memory replaced it')) return 'it was forgotten meanwhile.'
  if (message?.includes('memory_retired')) return 'newer words took its place. Change those instead.'
  if (message?.includes('bank_not_found')) return PLACE_GONE
  if (message?.includes('memory_not_found')) return NOT_THERE
  // The worker's own words, without the name of their kind.
  return message?.replace(/^[a-z]+(_[a-z]+)*: /, '') || 'Something went wrong.'
}

/**
 * What is old here and is read again. One reading at a time takes all of it;
 * what changes meanwhile is the next one's, and what a failed one took is put
 * back: no change is dropped, whatever page asked and whether it is still open.
 */
interface Stale {
  /** Everything: at first, after an outage, when the banks change. */
  whole: boolean
  /** The memories of a bank that changed. */
  banks: Map<string, Changed>
  rules: Set<string>
  /** The memories whose days changed, by bank: read while something shows days. */
  days: Map<string, Changed>
  /** Banks whose memories that are not told any more are wanted. */
  gone: Set<string>
}
const nothing = (): Stale => ({
  whole: false,
  banks: new Map(),
  rules: new Set(),
  days: new Map(),
  gone: new Set(),
})
let stale = nothing()
/** How many pages and widgets on screen show days. */
let showingDays = 0
/** What this app wrote since the reading that runs began, which may answer what was there before. */
let since: Memory[] = []
let reading = false
/** How many times all of it began to be read, or was. */
let wholes = 0
export const readings = (): number => wholes

const waits = (): boolean =>
  stale.whole || stale.banks.size + stale.rules.size + stale.gone.size > 0 || (showingDays > 0 && stale.days.size > 0)

/** Reads what is old until nothing is; when a reading runs already, it takes this next. */
async function catchUp(): Promise<void> {
  if (reading) return
  reading = true
  try {
    while (waits()) {
      const take = stale
      stale = nothing()
      since = []
      if (!showingDays && !take.whole) stale.days = take.days
      // Those have their own words for a failure, and spoil nothing else.
      const gone = readGone(take.gone)
      try {
        if (take.whole) await readAll()
        else if (take.banks.size + take.rules.size + (showingDays && take.days.size)) await readSome(take)
        if (!stale.whole) worked()
      } catch (e) {
        // Its events may have been lost with it: all of it is old.
        stale.whole = true
        failed(e)
        return
      } finally {
        await gone
      }
    }
  } finally {
    reading = false
  }
}

/** Reads all of it again. */
export function load(): Promise<void> {
  void readWhere()
  stale.whole = true
  return catchUp()
}

/** What was just read, but for what this app wrote after asking: that is newer. */
function fresh(bank: string, read: readonly Memory[]): Memory[] {
  const mine = new Map(since.filter((m) => m.bank === bank).map((m) => [m.key, m]))
  const newer = read.filter((m) => m.revision >= (mine.get(m.key)?.revision ?? 0))
  for (const m of newer) mine.delete(m.key)
  const own = [...mine.values()].filter((m) => m.gone === null)
  return mine.size ? [...own, ...newer.filter((m) => !mine.has(m.key))] : [...read]
}

async function readAll(): Promise<void> {
  wholes++
  const [found] = await Promise.all([read(FN.banks, {}).then(readBanks), readHues()])
  const names = found.banks.map((b) => b.name)
  const most = shareOf(found)
  const [rules, ...parts] = await Promise.all([readRulesOf(names), ...names.map((bank) => readWhole(bank, most))])
  const looking = lookFor(
    parts.flatMap((p) => p.gone),
    names,
    () => parts.flatMap((p) => p.memories),
  )
  // After them: how long theirs are says how many changes fit.
  const days = await readDays(new Map((names.length ? names : ['']).map((bank) => [bank, null])))
  const elsewhere = await inAMoment(looking)
  // What came last is taken in; what is drawn with all of it is another step.
  await nextStep()
  batch(() => {
    setNow(present())
    setBanks(found)
    setByBank(byName(parts.map(wholeNow), 'memories'))
    setBeyond(byName(parts, 'beyond'))
    setRulesBy(rules)
    setDaysOf(days)
    arrive(elsewhere ?? [])
    settleAll(untrack(now))
  })
  wholes++
  if (!elsewhere) follow(looking)
  forgetGone(names)
}

async function readRulesOf(names: readonly string[]): Promise<Record<string, string[]>> {
  const all = names.map(async (bank) => [bank, readRules(await read(FN.rules, { bank }))] as const)
  return Object.fromEntries(await Promise.all(all))
}

/** Reads again only what changed. */
async function readSome(take: Stale): Promise<void> {
  const known = untrack(banks)
  const named = [...take.banks.keys(), ...take.rules]
  if (!known || !named.every((bank) => known.banks.some((b) => b.name === bank))) return readAll()
  const whole: string[] = []
  const seen: Memory[] = []
  // An answer is merged when it is drawn, not when it comes: a write of this app can land between the two.
  const part = async ([bank, ids]: [string, Changed]): Promise<() => Part> => {
    if (ids && ids.size <= FEW) {
      const more = { include_superseded: true, titles: true, until: true }
      const letters = ids.size * (each.get(bank) ?? LONGEST)
      const some = await inTurn(letters, async () =>
        readList(await read(FN.list, { bank, ids: [...ids], ...more }), bank),
      )
      const { live } = some
      if (live !== null) {
        seen.push(...some.memories)
        return () => patched(bank, ids, some.memories, live)
      }
      // An older worker, that answers a page instead.
    }
    whole.push(bank)
    const all = await readWhole(bank, shareOf(known))
    seen.push(...all.memories, ...all.gone)
    return () => wholeNow(all)
  }
  const days = showingDays ? take.days : new Map<string, Changed>()
  const [some, rules, ...merges] = await Promise.all([
    readDays(days),
    readRulesOf([...take.rules]),
    ...[...take.banks].map(part),
  ])
  const looking = lookFor(
    seen,
    known.banks.map((b) => b.name),
    () => {
      const read = new Set(seen.map((m) => m.key))
      return [...untrack(memories).filter((m) => !read.has(m.key)), ...seen]
    },
  )
  const found = await inAMoment(looking)
  await nextStep()
  batch(() => {
    goOn()
    const parts = merges.map((merged) => merged())
    if (parts.length) {
      setByBank((all) => ({ ...all, ...byName(parts, 'memories') }))
      setBeyond((all) => ({ ...all, ...byName(parts, 'beyond') }))
      arrive(found ?? [])
      settleAll(untrack(now))
    }
    if (take.rules.size) setRulesBy((all) => ({ ...all, ...rules }))
    if (days.size) setDaysOf((all) => ({ ...all, ...some }))
  })
  if (!found) follow(looking)
  forgetGone(whole)
}

/** A bank with these memories of it read again, told or not. */
function patched(bank: string, ids: ReadonlySet<string>, read: readonly Memory[], live: number): Part {
  const now = fresh(bank, read).filter((m) => ids.has(m.id))
  const memories = [
    ...now.filter((m) => m.gone === null),
    ...(untrack(byBank)[bank] ?? []).filter((m) => !ids.has(m.id)),
  ]
  left(bank, ids, read)
  return { bank, memories, beyond: Math.max(0, live - memories.length) }
}

/**
 * Shows at once what a write of this app answered; the worker's event brings the rest. An answer that comes after what
 * somebody wrote since was read says nothing any more.
 */
export function put(...written: Memory[]): void {
  batch(() => {
    goOn()
    for (const m of written) {
      if ((untrack(() => under(m.key))?.revision ?? 0) > m.revision) continue
      const before = untrack(byBank)[m.bank] ?? []
      const old = before.find((x) => x.key === m.key)
      const others = before.filter((x) => x.key !== m.key)
      // A ticket that is closed stays closed, whatever is said of it.
      const over = old?.until === 0 && old.text === m.text && !m.pinned
      const known = { ...m, title: old?.title ?? m.title, until: over ? 0 : untilOf(m) }
      since.push(known)
      ours.add(mark(known))
      setByBank((all) => ({ ...all, [m.bank]: m.gone === null ? [known, ...others] : others }))
      left(m.bank, new Set([m.id]), [known])
    }
    settle(untrack(now))
  })
}

// ── What is not told any more ───────────────────────────────────────────────

/** Of the banks a page asked about, what they do not tell any more; the changes keep it current. */
const [goneBy, setGoneBy] = createSignal<Readonly<Record<string, Part>>>({})
const [goneErrors, setGoneErrors] = createSignal<Readonly<Record<string, string>>>({})
/** How many pages on screen show those of a bank. */
const wanted = new Map<string, number>()
/** The banks whose are being read. */
let coming: ReadonlySet<string> = new Set()

async function readGone(names: ReadonlySet<string>): Promise<void> {
  coming = names
  const all = [...names].map(async (bank) => {
    try {
      const part = await readBank(bank, MOST, { include_superseded: true, until: false })
      const mine = new Set(since.filter((m) => m.bank === bank).map((m) => m.id))
      const own = since.filter((m) => m.bank === bank && m.gone !== null)
      const memories = [...own, ...part.memories.filter((m) => m.gone !== null && !mine.has(m.id))]
      batch(() => {
        setGoneBy((by) => ({ ...by, [bank]: { ...part, memories } }))
        setGoneErrors(({ [bank]: _, ...others }) => others)
        // One that left, with another memory under its key since.
        const again = new Map(memories.map((m) => [m.key, m]))
        setLately((all) => new Map([...all].map(([key, m]) => [key, again.get(key) ?? m])))
        settleAll(untrack(now))
      })
    } catch (e) {
      setGoneErrors((by) => ({ ...by, [bank]: why(e) }))
    }
  })
  await Promise.all(all)
  coming = new Set()
}

/** These banks were read whole: what is kept of the ones nobody told us of is read again where it is shown. */
function forgetGone(names: readonly string[]): void {
  for (const bank of names) if (wanted.has(bank)) stale.gone.add(bank)
  setGoneBy((by) => Object.fromEntries(Object.entries(by).filter(([b]) => !names.includes(b) || wanted.has(b))))
}

/** How many of those are kept. */
const LATELY = 200
/** These changed: the ones that left are kept as they left, and in the list of a bank that shows them. */
function left(bank: string, ids: ReadonlySet<string>, now: readonly Memory[]): void {
  const gone = now.filter((m) => m.gone !== null)
  if (gone.length) {
    setLately((all) => {
      const others = [...all].filter(([key]) => !gone.some((m) => m.key === key))
      return new Map([...others, ...gone.map((m) => [m.key, m] as const)].slice(-LATELY))
    })
  }
  const part = untrack(goneBy)[bank]
  if (!part) {
    if (wanted.has(bank)) stale.gone.add(bank)
    return
  }
  const memories = [...gone, ...part.memories.filter((m) => !ids.has(m.id))]
  setGoneBy((by) => ({ ...by, [bank]: { ...part, memories } }))
}

// ── Following the worker ────────────────────────────────────────────────────

function watch(): () => void {
  return createRoot((dispose) => {
    let soon: ReturnType<typeof setTimeout> | undefined
    const later = () => {
      clearTimeout(soon)
      soon = setTimeout(() => void catchUp(), 150)
    }
    const items = iii.on(FN.onItem, {}, (event) => {
      const { bank, memory } = (event ?? {}) as {
        bank?: unknown
        memory?: { id?: unknown; superseded_by?: unknown }
      }
      if (typeof bank !== 'string') stale.whole = true
      else {
        const id = memory?.id
        for (const old of [stale.banks, stale.days]) {
          const ids = old.has(bank) ? old.get(bank) : new Set<string>()
          old.set(bank, ids && typeof id === 'string' ? ids.add(id) : null)
        }
        // What took its place was not learnt that day any more, and nothing else says so.
        const into = memory?.superseded_by
        if (typeof into === 'string') stale.days.get(bank)?.add(into)
      }
      later()
    })
    const lists = iii.on(FN.onBank, {}, (event) => {
      const { bank, event_type } = (event ?? {}) as { bank?: unknown; event_type?: unknown }
      if (typeof bank === 'string' && event_type === 'rules-changed') stale.rules.add(bank)
      else stale.whole = true
      later()
    })
    // Turned here, in the ADE or on another device, once it is in force.
    const set = iii.on(FN.onConfig, {}, () => void load())
    onCleanup(() => {
      clearTimeout(soon)
      items()
      lists()
      set()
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
      let next = Math.min(nextDay, from + HOUR)
      for (const { until } of memories()) if (until && until > from && until < next) next = until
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

/** In a page or a widget that shows days: they follow the changes while it is on screen. */
export function useJournal(): void {
  createEffect(() => {
    if (!iii.env.visible) return
    showingDays++
    if (stale.days.size) void catchUp()
    onCleanup(() => {
      showingDays--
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

export interface Gone {
  /** Newest first; null: not read yet. */
  all: Accessor<readonly Memory[] | null>
  /** Why the last reading gave nothing. */
  error: Accessor<string>
  /** How many records of those banks were not read, told or not. */
  beyond: Accessor<number>
}

/** What some banks do not tell any more, read when the calling scope asks and current while it lives. */
export function useGone(of: Accessor<readonly string[]>): Gone {
  const joinedNames = createMemo(() => of().join('\n'))
  const names = createMemo(() => joinedNames().split('\n').filter(Boolean))
  createEffect(() => {
    const mine = names()
    for (const bank of mine) {
      wanted.set(bank, (wanted.get(bank) ?? 0) + 1)
      if (!untrack(goneBy)[bank] && !coming.has(bank)) stale.gone.add(bank)
    }
    if (stale.gone.size) void catchUp()
    onCleanup(() => {
      for (const bank of mine) {
        const n = (wanted.get(bank) ?? 1) - 1
        if (n) wanted.set(bank, n)
        else wanted.delete(bank)
      }
    })
  })
  const parts = createMemo(() => names().map((bank) => goneBy()[bank]))
  const all = createMemo<readonly Memory[] | null>((last) => {
    const read = parts()
    if (!read.length || read.some((p) => !p)) return last
    return descending(
      read.flatMap((p) => p.memories),
      (m) => m.gone ?? 0,
    )
  }, null)
  const error = () => {
    const errors = goneErrors()
    return (
      names()
        .map((bank) => errors[bank])
        .find(Boolean) ?? ''
    )
  }
  return { all, error, beyond: () => parts().reduce((n, p) => n + (p?.beyond ?? 0), 0) }
}

/** One memory a page is opened on by its key, told or not; `none`: why there is none, once that is known. */
export function useOne(first: string): { m: Accessor<Memory | null>; none: Accessor<string | null> } {
  /** Who it is, once it was found: from there on the page is of that one. */
  const [who, setWho] = createSignal(untrack(() => whoAt(first)))
  const here = createMemo(() => (who() ? whatIs(who()) : null))
  const key = () => here()?.key ?? first
  const bank = () => key().slice(0, key().indexOf('/'))
  const missing = createMemo(() => ready() && !(here() ? toldOf(who()) : memory(first)))
  const gone = useGone(() => (missing() && bank() ? [bank()] : []))
  const isThis = (m: Memory) => m.key === key() && (here()?.first ?? m.first) === m.first
  const listed = createMemo(() => gone.all()?.find(isThis) ?? null)
  const [alone, setAlone] = createSignal<{ key: string; m: Memory | null; error: string } | null>(null)
  // Not among the ones read: a bank can hold more, and it is asked for by itself.
  createEffect(() => {
    const at = key()
    const it = here()
    if (!missing() || (it && isAside(it)) || listed() || (gone.all() === null && !gone.error())) return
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
  const m = createMemo<Memory | null>((last) => {
    if (!missing()) return here() ?? memory(first)
    const it = asked()?.m
    return listed() ?? (it && isThis(it) ? it : null) ?? here() ?? last
  }, null)
  createEffect(() => {
    const it = m()
    if (it && !untrack(who)) setWho(whoOf(it))
  })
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
