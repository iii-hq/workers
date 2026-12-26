/** What the worker answers, read field by field: an entry that is not one is left out, never thrown. */

import { descending } from './order'
import type { Clock } from './time'

type Fields = Record<string, unknown>

export const fields = (v: unknown): Fields => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Fields) : {})
export const text = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
const number = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const texts = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [])
/** Every entry of a list that `read` can read. */
const each = <T>(v: unknown, read: (entry: Fields) => T | null): T[] =>
  Array.isArray(v) ? v.map((entry) => read(fields(entry))).filter((x): x is T => x !== null) : []

export interface Memory {
  /** The same words can be in two banks: `<bank>/<id>`. */
  key: string
  bank: string
  id: string
  revision: number
  text: string
  /** What it is about: its labels, `user` aside. */
  about: readonly string[]
  tags: readonly string[]
  /** How many times it was said. */
  said: number
  pinned: boolean
  /** An agent wrote it down first, from inside a turn. */
  agent: boolean
  /** And nobody made it theirs since, by saying it is right or giving it their words. */
  note: boolean
  session: string | null
  /** The title of the conversation it came from, when it is known. */
  title: string | null
  /** When it was learnt, and when it was last said, epoch ms. */
  first: number
  last: number
  /** When it was last written, whatever for: what one write of the worker's changed has the same instant. */
  written: number
  /** When chats stop being told it; 0: they did already. null: when a person says so. */
  until: number | null
  /** When it left, and what took its place. */
  gone: number | null
  into: string | null
}

export const keyOf = (bank: string, id: string): string => `${bank}/${id}`

/** The label of a memory that ends a week after it was said. */
export const WEEK_TAG = 'transient'

export function readMemory(raw: unknown, bank: string): Memory | null {
  const m = fields(raw)
  const [id, words] = [text(m.id), text(m.text)]
  const first = number(m.created_at)
  if (!id || !words || first === null) return null
  const source = fields(m.source)
  const again = number(m.corroboration) ?? 0
  // The first time was the agent's, not the person's.
  const agent = text(source.turn_id) !== null
  return {
    key: keyOf(bank, id),
    bank,
    id,
    revision: number(m.revision) ?? 0,
    text: words,
    about: texts(m.entities).filter((e) => e !== 'user'),
    tags: texts(m.tags),
    said: agent ? Math.max(1, again) : again + 1,
    pinned: m.pinned === true,
    agent,
    note: agent && m.confidence === 'stated' && again === 0,
    session: text(source.session_id),
    title: null,
    first,
    last: number(m.stated_at) ?? number(m.updated_at) ?? first,
    written: number(m.updated_at) ?? first,
    until: null,
    gone: number(m.invalid_at),
    into: text(m.superseded_by),
  }
}

export interface Listed {
  memories: Memory[]
  total: number
  /** How many the bank tells, whatever was asked for; null: an older worker, that also reads no `ids`. */
  live: number | null
}

export function readList(raw: unknown, bank: string): Listed {
  const answer = fields(raw)
  const [titles, until] = [fields(answer.titles), fields(answer.until)]
  const memories = each(answer.memories, (m) => readMemory(m, bank)).map((m) => ({
    ...m,
    title: m.session ? text(titles[m.session]) : null,
    until: number(until[m.id]),
  }))
  return { memories, total: number(answer.total) ?? memories.length, live: number(answer.live) }
}

export interface Bank {
  name: string
  description: string
  memories: number
}

export interface Banks {
  banks: Bank[]
  /** The bank every repository's chats read too: what is about the person. */
  main: string
  /** Pinned memories a chat is told first, at most. */
  pins: number
  /** Whether a memory also comes up by its meaning. */
  semantic: boolean
  /** Whether it is set to learn from conversations; whether it can now, `memory::providers` says. */
  learns: boolean
  /** Who compares by meaning, once one answered: a question goes there. */
  embedding: Embedding | null
  /** Whether a question can be looked for by its words alone: an older worker always asks the model. */
  words: boolean
}

/** The model that embeds a text, and where. */
export interface Embedding {
  model: string
  provider: string | null
  /** It runs on the engine itself: nothing leaves it. */
  here: boolean
}

function readEmbedding(raw: unknown): Embedding | null {
  const e = fields(raw)
  const model = text(e.model)
  return model === null ? null : { model, provider: text(e.provider), here: e.here === true }
}

export function readBanks(raw: unknown): Banks {
  const answer = fields(raw)
  const banks = each(answer.banks, (b) => {
    const name = text(b.name)
    return name === null ? null : { name, description: text(b.description) ?? '', memories: number(b.memories) ?? 0 }
  })
  return {
    banks,
    main: text(answer.default_bank) ?? 'main',
    pins: number(answer.pinned_limit) ?? 5,
    semantic: answer.semantic === true,
    learns: answer.learns !== false,
    embedding: readEmbedding(answer.embedding),
    words: 'embedding' in answer,
  }
}

/** The rules of a bank, each file's Markdown as it is told. */
export const readRules = (raw: unknown): string[] => each(fields(raw).rules, (r) => text(r.content)?.trim() || null)

export type Kind = 'learnt' | 'said' | 'changed' | 'replaced' | 'forgotten' | 'back' | 'moved'
const KINDS: readonly string[] = ['learnt', 'said', 'changed', 'replaced', 'forgotten', 'back', 'moved']
export type By = 'you' | 'agent' | 'nightly'

export interface Entry {
  at: number
  kind: Kind
  bank: string
  id: string
  text: string
  /** What took its place. */
  into: string | null
  reason: string | null
  /** Who did it; null: before the worker kept that. */
  by: By | null
}

export interface Day {
  start: number
  learnt: number
  dropped: number
}

export interface Journal {
  clock: Clock
  /** In order, today last. */
  days: Day[]
  /** Newest first. */
  entries: Entry[]
  /** The changes from this instant on are all here; 0: all of those days. */
  from: number
}

/** One journal of several banks'. */
export function joined(all: readonly Journal[]): Journal {
  const days = new Map<number, Day>()
  for (const { start, learnt, dropped } of all.flatMap((j) => j.days)) {
    const day = days.get(start)
    if (day) days.set(start, { start, learnt: day.learnt + learnt, dropped: day.dropped + dropped })
    else days.set(start, { start, learnt, dropped })
  }
  // Where one of them was cut, what the others say of before would be half of it.
  const from = Math.max(...all.map((j) => j.from))
  // They are all of one timezone: the one with the most changes of its clock knows the others'.
  const clock = all.map((j) => j.clock).reduce((a, b) => (b.offsets.length > a.offsets.length ? b : a))
  return {
    clock: { ...clock, now: Math.max(...all.map((j) => j.clock.now)) },
    days: [...days.values()].sort((a, b) => a.start - b.start),
    entries:
      all.length === 1
        ? all[0].entries
        : descending(
            all.flatMap((j) => j.entries.filter((e) => e.at >= from)),
            (e) => e.at,
          ),
    from,
  }
}

/** A journal once these memories changed, and theirs was read again: what it says of the others is as it was. */
export function renewed(had: Journal, some: Journal, ids: ReadonlySet<string>): Journal {
  // Either can be cut: before that it is not known what there was.
  const from = Math.max(had.from, some.from)
  const others = had.entries.filter((e) => !ids.has(e.id))
  const all = [...some.entries, ...others].filter((e) => e.at >= from)
  return { ...some, entries: descending(all, (e) => e.at), from }
}

export function readJournal(raw: unknown): Journal {
  const answer = fields(raw)
  const read = Array.isArray(answer.entries) ? answer.entries : []
  const clock = fields(answer.clock)
  const offsets = each(clock.offsets, (o) => {
    const [from, seconds] = [number(o.from), number(o.seconds)]
    return from === null || seconds === null ? null : { from, seconds }
  })
  return {
    from: (number(answer.total) ?? 0) > read.length ? (number(fields(read[read.length - 1]).at) ?? 0) : 0,
    clock: {
      timezone: text(clock.timezone) ?? 'UTC',
      now: number(clock.now) ?? 0,
      offsets: offsets.length ? offsets : [{ from: 0, seconds: 0 }],
    },
    days: each(answer.days, (d) => {
      const start = number(d.start)
      return start === null ? null : { start, learnt: number(d.learnt) ?? 0, dropped: number(d.dropped) ?? 0 }
    }),
    entries: each(answer.entries, (e) => {
      const [at, bank, id, words, kind] = [number(e.at), text(e.bank), text(e.id), text(e.text), text(e.kind)]
      if (at === null || !bank || !id || !words || !kind || !KINDS.includes(kind)) return null
      const by = e.by === 'you' || e.by === 'agent' || e.by === 'nightly' ? e.by : null
      return { at, kind: kind as Kind, bank, id, text: words, into: text(e.into), reason: text(e.reason), by }
    }),
  }
}

export interface Line {
  role: 'user' | 'assistant' | 'notice'
  text: string
}

/** The part of the conversation a memory came from. */
export interface Source {
  lines: Line[]
  title: string | null
  /** Why there are no lines. */
  missing: string | null
}

export function readSource(raw: unknown): Source {
  const answer = fields(raw)
  return {
    lines: each(answer.lines, (l) => {
      const [role, words] = [text(l.role), text(l.text)]
      return words && (role === 'user' || role === 'assistant' || role === 'notice') ? { role, text: words } : null
    }),
    title: text(answer.title),
    missing: text(answer.missing),
  }
}

/** A word of the question a memory was matched by. */
export interface Matched {
  word: string
  /** Its text does not hold the word: a label of it, or an earlier wording, does. */
  near: boolean
}

export type LeftOut = 'one_word' | 'weak' | 'ended' | 'newer' | 'same' | 'limit' | 'budget'
const REASONS: readonly string[] = ['one_word', 'weak', 'ended', 'newer', 'same', 'limit', 'budget']

export interface Told {
  memory: Memory
  by: Matched[]
}

/** What a chat would be told for a question. */
export interface Preview {
  bank: string
  /** The two texts, word for word: the rules at the top, and what goes with the message. */
  section: string
  message: string
  told: Told[]
  leftOut: (Told & { why: LeftOut })[]
  /** The rules were cut to fit, and how many pinned memories had no room. */
  cut: boolean
  unpinned: number
  /** Whether chats are told memories at all here, as far as the worker says. */
  injects: boolean
  /** Whether they were compared by meaning too: a model may be off, or not answer. */
  meaning: boolean
}

export function readPreview(raw: unknown): Preview {
  const answer = fields(raw)
  const bank = text(answer.bank) ?? ''
  const matched = (v: unknown) =>
    each(v, (w) => {
      const word = text(w.word)
      return word === null ? null : { word, near: w.near === true }
    })
  const told = (entry: Fields): Told | null => {
    const memory = readMemory(entry.memory, text(entry.bank) ?? bank)
    return memory && { memory, by: matched(entry.by) }
  }
  return {
    bank,
    section: text(answer.system_prompt_section) ?? '',
    message: text(answer.message) ?? '',
    told: each(answer.memories, told),
    leftOut: each(answer.left_out, (entry) => {
      const [line, why] = [told(entry), text(entry.reason)]
      return line && why && REASONS.includes(why) ? { ...line, why: why as LeftOut } : null
    }),
    cut: answer.rules_truncated === true,
    unpinned: texts(answer.pinned_skipped).length,
    // Not `retrieval`: it is `none` before a question too.
    injects: answer.injects_memories !== false,
    meaning: answer.retrieval === 'bm25-entity-semantic',
  }
}
