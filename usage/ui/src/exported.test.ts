import { describe, expect, it } from 'vitest'
import { type Exported, fileName, fileText, type ModelSum, weekRows } from './exported'

const used = (provider: string, model: string, input: number, cost_usd: number): ModelSum => ({
  provider,
  model,
  input,
  cached_input: 2000,
  cache_write: 0,
  output: 1000,
  cost_usd,
})

const exported: Exported = {
  from: '2026-12-14',
  weeks: [
    { week: '2026-W51', complete: false, days_counted: 5, by_model: [] },
    {
      week: '2026-W52',
      complete: true,
      days_counted: 7,
      by_model: [used('anthropic', 'claude-opus-5-6', 62_000, 3.1), used('other', 'other model', 1000, 0.2)],
    },
  ],
}

describe('an export', () => {
  it('is a line per week, the last one first', () => {
    const [last, first] = weekRows(exported)
    expect(last).toMatchObject({ week: '2026-W52', from: '2026-12-21', tokens: 69_000, complete: true })
    expect(last.cost).toBeCloseTo(3.3)
    expect(first).toMatchObject({ week: '2026-W51', from: '2026-12-14', tokens: 0, complete: false, missing: false })
  })

  it('is the answer itself as JSON', () => {
    expect(JSON.parse(fileText(exported, 'json'))).toEqual(exported)
  })

  it('has a line per week and model as CSV, and one for a week without use', () => {
    expect(fileText(exported, 'csv').split('\n')).toEqual([
      'week,days_counted,complete,provider,model,input,cached_input,cache_write,output,cost_usd',
      '2026-W51,5,false,,,0,0,0,0,0',
      '2026-W52,7,true,anthropic,claude-opus-5-6,62000,2000,0,1000,3.1',
      '2026-W52,7,true,other,other model,1000,2000,0,1000,0.2',
      '',
    ])
  })

  /** Prevents: a column whose sum has every token twice. */
  it('has the days instead of the weeks as CSV, not both', () => {
    const day = { day: '2026-12-22', complete: true, by_model: [used('xai', 'grok-4.7', 5000, 0.5)] }
    const none = { week: '2026-W51', complete: false, days_counted: 0, by_model: [], days: [] }
    const weeks = [none, { ...exported.weeks[1], complete: false, days_counted: 1, days: [day] }]
    expect(fileText({ ...exported, weeks }, 'csv').split('\n')).toEqual([
      'week,days_counted,day,complete,provider,model,input,cached_input,cache_write,output,cost_usd',
      '2026-W51,0,,false,,,0,0,0,0,0',
      '2026-W52,1,2026-12-22,true,xai,grok-4.7,5000,2000,0,1000,0.5',
      '',
    ])
  })

  it('is called after its weeks alone', () => {
    const name = (...names: string[]) => fileName({ weeks: names.map((week) => ({ week })) }, 'json')
    expect(name('2026-W50', '2026-W51', '2026-W52')).toBe('iii-usage-2026-W50-W52.json')
    expect(name('2026-W53', '2027-W01')).toBe('iii-usage-2026-W53-2027-W01.json')
    expect(name('2026-W52')).toBe('iii-usage-2026-W52.json')
    expect(name('../x', '2026-W52')).not.toContain('/')
    expect(fileName(exported, 'csv')).toBe('iii-usage-2026-W51-W52.csv')
  })
})
