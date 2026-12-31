import { describe, expect, it } from 'vitest'
import { agentName, modelName } from './names'
import { type Source, sourceOf, told } from './source'
import {
  amount,
  atLeast,
  bandsOf,
  cacheHit,
  chart,
  type ModelUsed,
  only,
  OTHER,
  outOf,
  percent,
  period,
  type Report,
  rows,
  shown,
  takes,
  toggled,
  tokens,
  top,
} from './usage'

const used = (model: string, cost: number, input = 10): ModelUsed => ({
  model,
  turns: 1,
  input_tokens: input,
  output_tokens: 1,
  cache_read_tokens: 2,
  cache_write_tokens: 3,
  cost_usd: cost,
})

const report = (more: Partial<Report> = {}): Report => ({
  from: '2026-12-26',
  to: '2026-12-28',
  calls: {
    complete: false,
    total: 1234,
    days: [
      { day: '2026-12-27', calls: 34, complete: false },
      { day: '2026-12-28', calls: 1200, complete: true },
    ],
    groups: [],
    groups_left_out: 0,
    functions: [],
    functions_left_out: 0,
  },
  models: {
    ...used('', 6),
    complete: false,
    by_model: [used('a::x', 1), used('b::y', 3), used('a::z', 2)],
    days: [
      { day: '2026-12-27', complete: true, by_model: [] },
      { day: '2026-12-28', complete: false, by_model: [used('b::y', 3), used('a::z', 2), used('a::x', 1)] },
    ],
  },
  ...more,
})

describe('the chart', () => {
  it('tells a day without use from one nobody counted', () => {
    for (const view of ['cost', 'calls'] as const) {
      const columns = chart(report(), view)?.columns ?? []
      expect(columns.map((column) => column.day)).toEqual(['2026-12-26', '2026-12-27', '2026-12-28'])
      expect(columns[0].bands).toBeUndefined()
      expect(columns[1].bands).toBeDefined()
    }
    expect(chart(report(), 'cost')?.columns.map((column) => column.complete)).toEqual([false, true, false])
  })

  it('adds up models by agent and draws the many small ones together', () => {
    const day = chart(report(), 'cost')?.columns[2]
    expect(day?.total).toBe(6)
    expect(day?.bands).toEqual([
      { name: 'a', value: 3 },
      { name: 'b', value: 3 },
    ])
    const many = report()
    // One of them has the name the rest is shown under.
    const by_model = Array.from({ length: 9 }, (_, n) => used(`${n ? `agent${n}` : 'Other'}::m`, 9 - n, 90 - n))
    if (many.models) Object.assign(many.models, { by_model, days: [{ day: '2026-12-28', complete: true, by_model }] })
    const drawn = chart(many, 'cost')
    expect(drawn?.names).toHaveLength(7)
    expect(drawn?.columns[2].bands?.at(-1)).toEqual({ name: OTHER, value: 3 + 2 + 1 })
    expect(drawn?.columns[2].bands?.[0]).toEqual({ name: 'Other', value: 9 })
    expect(drawn?.columns[2].total).toBe(45)
  })

  it('keeps the order of the agents, and so their colours, in every view', () => {
    const cheap = report()
    const by_model = [used('dear::m', 9, 10), used('acp-codex::m', 0, 9000)]
    if (cheap.models) Object.assign(cheap.models, { by_model, days: [{ day: '2026-12-28', complete: true, by_model }] })
    expect(chart(cheap, 'cost')?.names).toEqual(['acp-codex', 'dear'])
    expect(chart(cheap, 'tokens')?.names).toEqual(['acp-codex', 'dear'])
  })

  it('has no days with an older harness, and none without one', () => {
    const old = report()
    if (old.models) old.models.days = undefined
    expect(chart(old, 'cost')).toBeNull()
    expect(chart(report({ models: null }), 'tokens')).toBeNull()
    expect(chart(report({ models: null }), 'calls')).not.toBeNull()
  })

  it('draws many days as weeks, and each day once', () => {
    const { from, to } = period(364, Date.UTC(2026, 11, 28))
    const days = [
      { day: '2026-12-27', calls: 30, complete: true },
      { day: '2026-12-28', calls: 12, complete: true },
      { day: '2026-12-15', calls: 5, complete: true },
    ]
    const columns = chart(report({ from, to, calls: { ...report().calls, days } }), 'calls')?.columns ?? []
    expect(columns).toHaveLength(52)
    expect(columns[51]).toMatchObject({ day: '2026-12-22', to, total: 42, complete: false })
    expect(columns[49]).toMatchObject({ day: '2026-12-08', to: '2026-12-14', bands: undefined })
    expect(columns[50].total).toBe(5)
    const uneven = chart(report({ from: '2026-09-03', to, calls: { ...report().calls, days } }), 'calls')?.columns ?? []
    expect(uneven[0]).toMatchObject({ day: '2026-09-03', to: '2026-09-07' })
    expect(uneven.reduce((sum, column) => sum + column.total, 0)).toBe(47)
  })

  it('ends on a round number that no bar passes', () => {
    expect([0, 0.03, 1, 7, 12, 199, 200, 5001].map(top)).toEqual([1, 0.05, 1, 10, 20, 200, 200, 10_000])
  })
})

describe('the table', () => {
  it('has the highest first, and the newest day', () => {
    const { models } = report()
    if (!models) throw new Error('no models')
    expect(rows(models, 'model', 'cost').map((row) => row.name)).toEqual(['b::y', 'a::z', 'a::x'])
    expect(rows(models, 'agent', 'tokens').map((row) => [row.name, row.tokens])).toEqual([
      ['a', 32],
      ['b', 16],
    ])
    expect(rows(models, 'day', 'cost').map((row) => [row.name, row.cost, row.complete])).toEqual([
      ['2026-12-28', 6, false],
      ['2026-12-27', 0, true],
    ])
  })
})

describe('what was used outside iii', () => {
  const source: Source = {
    worker: 'other',
    title: 'All my\u202etools',
    until_ms: Date.UTC(2026, 11, 28, 15, 4),
    providers: ['claude'],
    in_iii: { providers: ['claude', 'codex'], tokens: 12, of: 100 },
    fits: true,
    iii_from: '2026-12-20',
  }

  it('is taken from nobody while there are several and none was picked', () => {
    expect(sourceOf(['a'], undefined)).toBe('a')
    expect(sourceOf(['a', 'b'], undefined)).toBeNull()
    expect(sourceOf(['a', 'b'], 'b')).toBe('b')
    expect(sourceOf(['a', 'b'], 'gone')).toBeNull()
    expect(sourceOf([], 'gone')).toBeNull()
  })

  it('says whose numbers they are, and no share where it does not fit', () => {
    expect(told(source, '2026-12-20')).toEqual([
      'From All my\\u{202e}tools (other), up to 2026-12-28 15:04 UTC.',
      'Of Claude, Codex, 12% of the tokens were in iii, on the days that both know.',
    ])
    const wrong = told({ ...source, in_iii: null, fits: false }, '2026-12-01').join(' ')
    expect(wrong).not.toContain('%')
    expect(wrong).toContain('less than iii counted')
    expect(wrong).toContain('since 2026-12-20')
    const none = { ...source, title: 'Mine', until_ms: 0, in_iii: null }
    expect(told(none, '2026-12-20')).toEqual(['Mine (other) has no numbers yet.'])
    expect(told({ ...source, in_iii: null, iii_missing: 'No.' }, '2026-12-20')[1]).toBe(
      'What only iii counted is not in it: No.',
    )
  })
})

describe('what is written', () => {
  it('names agents as the model picker does, and strangers as text', () => {
    const all = ['acp-codex', 'claude-code', 'x\u200b', 'constructor']
    expect(all.map((agent) => agentName(agent, all))).toEqual(['Codex', 'Claude Code', 'x\\u{200b}', 'constructor'])
    const both = ['acp-codex', 'openai-codex']
    expect(both.map((agent) => agentName(agent, both))).toEqual(['Codex (acp-codex)', 'Codex (openai-codex)'])
    expect(modelName('acp-codex::gpt-5.5', all)).toBe('Codex · gpt-5.5')
    expect(modelName('openrouter::a::b\u202e', all)).toBe('OpenRouter · a::b\\u{202e}')
    expect(modelName('alone', all)).toBe('alone')
  })

  it('shows a name as text with an end', () => {
    expect(shown('acp-codex::gpt 5.5')).toBe('acp-codex::gpt 5.5')
    expect(shown('a\u202eb\u200bc\nd\u00a0e')).toBe('a\\u{202e}b\\u{200b}c\\u{a}d\\u{a0}e')
    expect(shown('<b>x</b>')).toBe('<b>x</b>')
    for (const unseen of ['\u3164', '\u115f', '\u034f', '\ufe0f', '\u{e0100}', '\u2800']) {
      expect(shown(`state${unseen}`)).toBe(`state\\u{${unseen.codePointAt(0)?.toString(16)}}`)
    }
    expect(shown('😀'.repeat(81))).toBe(`${'😀'.repeat(80)}…`)
    expect(shown('x'.repeat(5000))).toBe(`${'x'.repeat(80)}…`)
  })

  it('marks what is known at least', () => {
    expect(atLeast(0, 'cost', false)).toBe('None reported')
    expect(atLeast(0, 'cost', true)).toBe('$0.00')
    expect(atLeast(0, 'calls', false)).toBe('≥ 0')
    // Never more than is known.
    expect(atLeast(0.0046, 'cost', false)).toBe('≥ $0.0046')
    expect(atLeast(0.00459999995, 'cost', false)).toBe('≥ $0.0045')
    expect(atLeast(12.3499999999, 'cost', false)).toBe('≥ $12.34')
    expect(atLeast(0.00001, 'cost', false)).toBe('> $0')
    expect(atLeast(12.349, 'cost', false)).toBe('≥ $12.34')
    expect(atLeast(0.29, 'cost', false)).toBe('≥ $0.29')
    expect(atLeast(1999, 'cost', false)).toBe('≥ $1.9K')
    expect(atLeast(19_990, 'tokens', false)).toBe('≥ 19.9K')
    expect(atLeast(12.5, 'cost', true)).toBe('$12.50')
    expect(amount(0.004, 'cost')).toBe('<$0.01')
    expect(amount(7_120_400, 'tokens')).toBe('7.1M')
    expect(amount(9_999, 'calls')).toBe('9,999')
  })

  it('says how many days and calls are thrown away', () => {
    expect(takes(report())).toBe('1,234 counted calls on 2 days, 2026-12-27 to 2026-12-28')
  })

  it('counts days in UTC, today among them', () => {
    expect(period(7, Date.UTC(2026, 11, 28, 23, 59))).toEqual({ from: '2026-12-22', to: '2026-12-28' })
    expect(period(90, Date.UTC(2026, 11, 28)).from).toBe('2026-09-30')
  })
})

describe('some of the models', () => {
  const day = (label: string, ...by_model: ModelUsed[]) => ({ day: label, complete: true, by_model })
  const one = used('a::one', 1, 300)
  const two = used('b::two', 2, 100)
  const all = [used('a::one', 1, 200), used('a::one', 0, 100), used('b::two', 2, 100)]
  const report: Report = {
    from: '2026-12-27',
    to: '2026-12-28',
    calls: { complete: true, total: 0, days: [], groups: [], groups_left_out: 0, functions: [], functions_left_out: 0 },
    models: {
      ...used('', 3, 400),
      complete: true,
      by_model: [one, two],
      days: [day('2026-12-27', all[0], all[2]), day('2026-12-28', all[1])],
    },
  }
  const models = report.models as NonNullable<Report['models']>

  it('have their own sums, by day too', () => {
    const left = only(models, (model) => model === 'b::two')
    expect(tokens(left)).toBe(tokens(two))
    expect(left.cost_usd).toBe(2)
    expect(left.days?.map((d) => d.by_model.length)).toEqual([1, 0])
  })

  /** Prevents: another colour for an agent once one before it is left out. */
  it('keep the places of all', () => {
    const bands = bandsOf(models)
    expect(bands.names).toEqual(['a', 'b'])
    const drawn = chart({ ...report, models: only(models, (model) => model === 'b::two') }, 'cost', bands)
    expect(drawn?.names).toEqual(['a', 'b'])
    expect(drawn?.columns.map((column) => column.total)).toEqual([2, 0])
  })

  /** Prevents: an agent that comes back by itself, or can't come back, in another period. */
  it('leave the agents out that were chosen, whatever colour they have', () => {
    const agents = (first: string) => [first, 'b', 'c', 'd', 'e', 'f', 'last']
    const bandsFor = (list: string[]) => {
      const by_model = list.map((agent, at) => used(`${agent}::m`, 1, 1000 - at))
      return bandsOf({ ...used('', 1), complete: true, by_model })
    }
    const here = agents('a')
    const hidden = toggled(bandsFor(here), here, new Set(), 'a')
    expect([...hidden]).toEqual(['a'])
    expect([...outOf(bandsFor(here), here, hidden)]).toEqual(['a'])
    // In the next period it is among the others, of which one is still there.
    const there = [...agents('x'), 'a']
    expect(bandsFor(there).of('a')).toBe(OTHER)
    expect([...outOf(bandsFor(there), there, hidden)]).toEqual([])
    const both = toggled(bandsFor(there), there, hidden, OTHER)
    expect([...both].sort()).toEqual(['a', 'last'])
    expect([...outOf(bandsFor(there), there, both)]).toEqual([OTHER])
    expect([...toggled(bandsFor(there), there, both, OTHER)]).toEqual([])
    // Alone it is still out, and a click takes it in again.
    expect([...outOf(bandsFor(['a']), ['a'], hidden)]).toEqual(['a'])
    expect([...toggled(bandsFor(['a']), ['a'], hidden, 'a')]).toEqual([])
    // The last one brings all of them back.
    expect([...toggled(bandsFor(['a', 'b']), ['a', 'b'], hidden, 'b')]).toEqual([])
  })

  it('say how much of the input came from the cache', () => {
    const cached = { ...one, input_tokens: 100, cache_read_tokens: 800, cache_write_tokens: 100 }
    expect(cacheHit(cached)).toBe(0.8)
    expect(cacheHit({ ...cached, input_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0 })).toBeNull()
  })

  it('are never all of it, nor nothing, when others are there', () => {
    expect([0, 0.004, 0.125, 0.999, 1].map(percent)).toEqual(['0%', '<1%', '13%', '99%', '100%'])
  })
})
