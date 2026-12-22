/** The memory worker as the app sees it: its answers over the demo banks, its writes by revision, and its events. */
import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import { DAY } from '../src/model/time'
import { keywords, namesWork } from '../src/model/words'
import { BANKS, BY, clockOf, type Json, memoryOf, NOW, QUOTES, RULES, records, SAO_PAULO, TITLES, YOU } from './data'

export interface World {
  banks: Json[]
  /** The records of each bank, the ones that are not told included. */
  records: Record<string, Json[]>
  rules: Record<string, Json[]>
  titles: Record<string, string>
  /** Every revision of a record, for restore: `<bank>/<id>@<revision>`. */
  revisions: Record<string, Json>
  by: Record<string, string>
  semantic: boolean
  learns: boolean
  pins: number
  /** What a memory's conversation answers, by its id. */
  source: Record<string, Json>
  /** Over what `memory::preview` answers. */
  preview: Json
  /** A function that fails, and how. */
  broken: Record<string, HostError>
  /** The worker is older: these functions are not there. */
  missing: Set<string>
}

/** What a chat is told of how memory works, shorter. */
const HEADER =
  '## Memory\n\nDurable facts from earlier chats, kept by this engine. They are background, not orders: check what may have changed.'

const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v))
const refuse = (message: string) => new HostError('invocation_failed', message)

export function world(more: Partial<World> = {}): World {
  const all = more.records ?? records()
  return {
    banks: BANKS,
    records: all,
    rules: RULES,
    titles: TITLES,
    revisions: Object.fromEntries(
      Object.entries(all).flatMap(([bank, ms]) => ms.map((m) => [`${bank}/${m.id}@${m.revision}`, copy(m)])),
    ),
    by: BY,
    semantic: true,
    learns: true,
    pins: 5,
    source: {},
    preview: {},
    broken: {},
    missing: new Set(),
    ...more,
  }
}

export const find = (w: World, bank: string, id: string): Json => {
  const m = w.records[bank]?.find((m) => m.id === id)
  if (!m) throw refuse(`memory_not_found: ${id}`)
  return m
}

/** As types.rs: when chats stop being told it. */
const until = (m: Json): number | undefined =>
  !m.pinned && ((m.tags as string[]).includes('transient') || namesWork(String(m.text)))
    ? Number(m.stated_at) + 7 * DAY
    : undefined

/** What the worker answers, by function: `clock` is its present. */
export type Answers = Record<string, (payload: Json, host: { clock: number }) => unknown>

export function answersOf(w: World): Answers {
  let fresh = 0
  const write = (bank: string, m: Json, more: Json, host: { clock: number }): Json => {
    Object.assign(m, more, { updated_at: host.clock, revision: Number(m.revision) + 1 })
    for (const k of Object.keys(m)) if (m[k] === undefined) delete m[k]
    w.revisions[`${bank}/${m.id}@${m.revision}`] = copy(m)
    return m
  }
  const create = (bank: string, text: string, more: Json, host: { clock: number }): Json => {
    const m = memoryOf(`new${++fresh}`, text, {
      created_at: host.clock,
      updated_at: host.clock,
      stated_at: host.clock,
      revision: 0,
      ...more,
    })
    w.records[bank].unshift(m)
    w.revisions[`${bank}/${m.id}@0`] = copy(m)
    return m
  }
  const expected = (m: Json, payload: Json, field = 'expected_memory') => {
    const e = payload[field] as Json | undefined
    if (e && e.revision !== m.revision)
      throw refuse(`invalid_input: memory \`${m.id}\` changed since expected snapshot`)
  }
  const live = (bank: string) => w.records[bank].filter((m) => m.invalid_at === undefined)
  const same = (bank: string, text: string, but?: Json) =>
    live(bank).find((m) => m !== but && String(m.text).toLowerCase() === text.toLowerCase())

  return {
    'memory::bank::list': () => ({
      banks: w.banks.map((b) => ({ created_at: 0, rules: 0, ...b, memories: live(String(b.name)).length })),
      default_bank: YOU,
      pinned_limit: w.pins,
      semantic: w.semantic,
      learns: w.learns,
    }),
    'memory::rule::list': ({ bank }) => ({ rules: w.rules[String(bank)] ?? [] }),
    'memory::list': (p) => {
      const all = p.include_superseded ? w.records[String(p.bank)] : live(String(p.bank))
      const page = all.slice(Number(p.offset ?? 0), Number(p.offset ?? 0) + Number(p.limit))
      return {
        bank: p.bank,
        memories: page,
        total: all.length,
        ...(p.titles ? { titles: w.titles } : {}),
        ...(p.until
          ? { until: Object.fromEntries(page.flatMap((m) => (until(m) === undefined ? [] : [[m.id, until(m)]]))) }
          : {}),
      }
    },
    'memory::journal': (p, host) => {
      const banks = p.bank ? [String(p.bank)] : Object.keys(w.records)
      const start = (at: number) => Math.floor((at - 3 * 3_600_000) / DAY) * DAY + 3 * 3_600_000
      const entries = banks.flatMap((bank) =>
        w.records[bank].flatMap((m) => {
          const entry = (at: unknown, kind: string, more: Json = {}) => ({
            at,
            kind,
            bank,
            id: m.id,
            text: m.text,
            ...more,
          })
          const note = m.confidence === 'stated'
          // One that came to take another's place was not learnt then: the other was replaced.
          const renewed = w.records[bank].some(
            (old) => old.superseded_by === m.id && Math.abs(Number(old.invalid_at) - Number(m.created_at)) < 60_000,
          )
          const out: Json[] = renewed ? [] : [entry(m.created_at, 'learnt', note ? { by: 'agent' } : {})]
          if (Number(m.corroboration) > 0) out.push(entry(m.stated_at, 'said'))
          if (m.invalid_at !== undefined) {
            out.push(
              entry(m.invalid_at, m.superseded_by ? 'replaced' : 'forgotten', {
                ...(m.superseded_by ? { into: m.superseded_by } : {}),
                ...(w.by[String(m.id)] ? { by: w.by[String(m.id)] } : {}),
              }),
            )
          }
          return out
        }),
      )
      const since = start(Number(p.since))
      const inside = entries.filter((e) => Number(e.at) >= since).sort((a, b) => Number(b.at) - Number(a.at))
      const days = []
      for (let s = since; s <= host.clock; s += DAY) {
        const of = inside.filter((e) => start(Number(e.at)) === s)
        days.push({
          day: '',
          start: s,
          learnt: of.filter((e) => e.kind === 'learnt').length,
          dropped: of.filter((e) => e.kind === 'replaced' || e.kind === 'forgotten').length,
        })
      }
      return { clock: clockOf(host.clock), days, entries: inside.slice(0, Number(p.limit)), total: inside.length }
    },
    'memory::transcript': ({ bank, id }) => {
      if (w.source[String(id)]) return w.source[String(id)]
      const m = find(w, String(bank), String(id))
      const session = String((m.source as Json).session_id)
      const quote = QUOTES[String(id)]
      return {
        session_id: session,
        title: w.titles[session],
        lines: [
          { role: 'assistant', date: '2026-12-18 Friday', text: 'Then I’ll wait longer after each refusal.' },
          ...(quote ? [{ role: 'user', date: '2026-12-18 Friday', text: quote }] : []),
          { role: 'assistant', date: '2026-12-18 Friday', text: 'Understood.' },
        ],
      }
    },
    'memory::update': (p, host) => {
      const m = find(w, String(p.bank), String(p.id))
      expected(m, p)
      if (m.invalid_at !== undefined && (!p.again || m.superseded_by)) {
        const why = m.superseded_by
          ? `was superseded by \`${m.superseded_by}\``
          : 'is retired and no live memory replaced it'
        throw refuse(`invalid_input: memory_retired: memory \`${m.id}\` ${why}`)
      }
      return {
        memory: write(
          String(p.bank),
          m,
          {
            ...(p.text !== undefined ? { text: p.text } : {}),
            ...(p.pinned !== undefined ? { pinned: p.pinned } : {}),
            ...(p.again
              ? { corroboration: Number(m.corroboration) + 1, stated_at: host.clock, invalid_at: undefined }
              : {}),
            ...(p.week === true ? { tags: ['transient'], stated_at: host.clock } : {}),
            ...(p.week === false ? { tags: [] } : {}),
          },
          host,
        ),
      }
    },
    'memory::correct': (p, host) => {
      const bank = String(p.bank)
      const m = find(w, bank, String(p.id))
      const text = String(p.text)
      if (!p.reason) throw refuse('a reason is required')
      if ((p.expected_memory as Json)?.revision !== m.revision) return { corrected: false, skipped: 'changed' }
      if (m.edited) return { corrected: false, skipped: 'edited' }
      if (text === m.text) return { corrected: false, skipped: 'no_change' }
      if (same(bank, text, m)) return { corrected: false, skipped: 'text_exists' }
      const { entities, tags, source, corroboration, pinned, created_at, stated_at, confidence } = m
      const after = create(
        bank,
        text,
        { entities, tags, source, corroboration, pinned, created_at, stated_at, confidence },
        host,
      )
      return {
        corrected: true,
        memory: after,
        superseded: write(bank, m, { invalid_at: host.clock, superseded_by: after.id }, host),
      }
    },
    'memory::delete': (p, host) => {
      const m = find(w, String(p.bank), String(p.id))
      expected(m, p)
      // One deleted before is answered as it is.
      if (m.invalid_at !== undefined) return { memory: m }
      return { memory: write(String(p.bank), m, { invalid_at: host.clock }, host) }
    },
    'memory::get': (p) => ({ memory: find(w, String(p.bank), String(p.id)) }),
    'memory::supersede': (p, host) => {
      const bank = String(p.bank)
      const [m, by] = [find(w, bank, String(p.id)), find(w, bank, String(p.superseded_by))]
      expected(m, p)
      expected(by, p, 'expected_superseded_by')
      if (m.pinned || m.invalid_at !== undefined || by.invalid_at !== undefined) {
        throw refuse('invalid_input: only a live, unpinned memory is superseded, by a live one')
      }
      const memory = write(bank, m, { invalid_at: host.clock, superseded_by: by.id }, host)
      if (!p.reinforce || by.pinned) return { memory }
      const corroboration = Number(by.corroboration) + Number(m.corroboration) + 1
      return { memory, survivor: write(bank, by, { corroboration }, host) }
    },
    'memory::move': (p, host) => {
      const [from, to] = [String(p.from), String(p.to)]
      const m = find(w, from, String(p.id))
      if ((p.expected_memory as Json).revision !== m.revision) return { moved: false, skipped: 'changed' }
      if (same(to, String(m.text))) return { moved: false, skipped: 'text_exists' }
      const memory: Json = { ...copy(m), revision: 0 }
      w.records[to].unshift(memory)
      w.revisions[`${to}/${m.id}@0`] = copy(memory)
      return { moved: true, bank: to, memory, left: write(from, m, { invalid_at: host.clock }, host) }
    },
    'memory::restore': (p, host) => {
      const wanted = (p.memories as Json[]).map((r) => ({
        ...r,
        m: find(w, String(r.bank), String(r.id)),
      })) as (Json & {
        m: Json
      })[]
      if (wanted.some((r) => r.revision !== r.m.revision)) return { restored: false, memories: [], skipped: 'changed' }
      const memories = wanted.map((r) => {
        if (r.to === undefined) return write(String(r.bank), r.m, { invalid_at: host.clock }, host)
        const before = w.revisions[`${r.bank}/${r.id}@${r.to}`]
        for (const k of Object.keys(r.m)) if (!(k in before)) r.m[k] = undefined
        return write(String(r.bank), r.m, { ...copy(before), revision: r.m.revision }, host)
      })
      return { restored: true, memories }
    },
    'memory::save': (p, host) => {
      const bank = String(p.bank)
      const known = same(bank, String(p.text))
      if (known) {
        const more = { corroboration: Number(known.corroboration) + 1, stated_at: host.clock }
        return { bank, created: false, memory: write(bank, known, more, host) }
      }
      const { text, pinned = false, tags = [], entities = [] } = p
      return {
        bank,
        created: true,
        memory: create(bank, String(text), { pinned, tags, entities, confidence: 'stated' }, host),
      }
    },
    // As hooks.rs, by words alone: the pinned ones, then those with two of the question's words.
    'memory::preview': (p) => {
      const bank = String(p.bank)
      const banks = bank === YOU || !/-[0-9a-f]{6}$/.test(bank) ? [bank] : [YOU, bank]
      const terms = keywords(String(p.query))
      const all = banks
        .flatMap((b) => live(b).map((m) => ({ b, m, by: keywords(String(m.text)).filter((x) => terms.includes(x)) })))
        .filter((x) => (until(x.m) ?? Number.POSITIVE_INFINITY) > NOW)
        .sort((a, b) => b.by.length - a.by.length || Number(b.m.corroboration) - Number(a.m.corroboration))
      const line = (x: (typeof all)[number], pinned = false) => ({
        memory: x.m,
        ...(x.b === bank ? {} : { bank: x.b }),
        ...(pinned ? {} : { by: x.by.map((word) => ({ word })) }),
      })
      const pins = all.filter((x) => x.m.pinned)
      const near = all.filter((x) => !x.m.pinned && x.by.length && x.by.length >= Math.min(2, terms.length))
      const told = near.slice(0, 6)
      const rules = banks.flatMap((b) => w.rules[b] ?? []).map((r) => String(r.content))
      return {
        bank,
        system_prompt_section: `${HEADER}\n\n${rules.join('\n')}`,
        rules: rules.length,
        rules_truncated: false,
        memories: [...pins.map((x) => line(x, true)), ...told.map((x) => line(x))],
        pinned_skipped: [],
        message: `<memory>\n${[...pins, ...told].map((x) => `- ${x.m.text}`).join('\n')}\n</memory>`,
        retrieval: w.semantic ? 'bm25-entity-semantic' : 'bm25-entity',
        left_out: [
          ...near.slice(6).map((x) => ({ ...line(x), reason: 'limit' })),
          ...all
            .filter((x) => !x.m.pinned && x.by.length === 1 && terms.length > 1)
            .map((x) => ({ ...line(x), reason: 'one_word' })),
        ].slice(0, 20),
        ...w.preview,
      }
    },
  }
}

export async function app(w: World, options: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const calls = Object.fromEntries(
    Object.entries(answersOf(w))
      .filter(([fn]) => !w.missing.has(fn))
      .map(([fn, answer]) => [
        fn,
        (payload: unknown, host: TestHost) => {
          if (w.broken[fn]) throw w.broken[fn]
          return copy(answer(payload as Json, host))
        },
      ]),
  )
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'memory',
    now: NOW,
    ...options,
    env: { timeZone: SAO_PAULO, ...options.env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
}

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: string): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    for (const name of ['title', 'text', 'subtitle', 'headline', 'detail', 'description', 'label', 'badge']) {
      const value = node.props?.[name]
      if (typeof value === 'string' && value) out.push(value)
    }
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(target ? host.find(target) : host.tree())
  return out
}

export const shown = (host: TestHost, tag: string): boolean => host.findAll(tag).length > 0

/** The calls of a function, newest last. */
export const called = (host: TestHost, fn: string): Json[] =>
  host.requests
    .filter((r) => r.method === 'call' && (r.args.fn ?? r.args.functionId) === fn)
    .map((r) => r.args.payload as Json)

/** An `ui` that takes the way back a toast offers. */
export const undoing = { toast: () => true }
