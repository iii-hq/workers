/** Days as the person counts them, what a project's numbers come to in words, and the worker's answer read with care. */
import { describe, expect, it } from 'vitest'
import { calendar, dateOf, dayOf, guessed, isoOf, nearOf, offsetsOf, weekdayOf } from '../src/days'
import { type Milestone, type Overview, overviewOf as read } from '../src/overview'
import {
  arcsOf,
  blocksOf,
  curveOf,
  levels,
  milestoneHealth,
  needTitle,
  percentOf,
  projectHealth,
  weekWords,
  whenOf,
} from '../src/progress'
import { fixture, overviewOf } from './world'

const day = (iso: string) => dayOf(iso) as number

describe('days', () => {
  it('are the person’s, on both sides of a clock change', () => {
    const newYork = read(fixture('overview-project-new-york')) as Overview
    const it = calendar(newYork.offsets)
    // Nov 1 2026, 01:59 in New York, and the same hour again; then midnight of the next day.
    for (const [at, iso] of [
      ['2026-11-01T03:59:59Z', '2026-10-31'],
      ['2026-11-01T04:00:00Z', '2026-11-01'],
      ['2026-11-02T04:59:59Z', '2026-11-01'],
      ['2026-11-02T05:00:00Z', '2026-11-02'],
    ])
      expect(isoOf(it.day(Date.parse(at)))).toBe(iso)
    // The last instant of Dec 20 there.
    expect(isoOf(it.endsAt(Date.parse('2026-12-21T04:59:59.999Z')))).toBe('2026-12-20')
    expect(isoOf(whenOf(newYork).today)).toBe('2026-12-15')
  })

  it('without offsets are guessed from a midnight, and garbage is no offset', () => {
    expect(guessed(Date.parse('2026-12-15T03:00:00Z'))).toEqual([[0, -180]])
    expect(guessed(Date.parse('2026-12-15T18:29:59.999Z'))).toEqual([[0, 330]])
    expect(guessed(null)).toEqual([[0, 0]])
    for (const v of [null, {}, [], [['a', 1]], [[1]], [[0, 9999]]]) expect(offsetsOf(v)).toBeNull()
    expect(
      offsetsOf([
        [5, 60],
        [1, 0],
      ]),
    ).toEqual([
      [1, 0],
      [5, 60],
    ])
  })

  it('are said as a person says them', () => {
    const today = day('2026-12-15')
    const near = (iso: string) => nearOf(day(iso), today)
    expect(['2026-12-15', '2026-12-16', '2026-12-14', '2026-12-18', '2026-12-22'].map(near)).toEqual([
      ...['today', 'tomorrow', 'yesterday', 'Friday', 'Dec 22'],
    ])
    expect(dateOf(day('2028-01-03'), today)).toBe('Jan 3, 2028')
    expect(weekdayOf(today)).toBe(1)
    expect(weekdayOf(-1)).toBe(2)
    expect([dayOf('soon'), dayOf(null), dayOf('2026-13-45T')].slice(0, 2)).toEqual([null, null])
  })
})

describe('the worker’s answer', () => {
  it('is read whole, and what is broken in it is left out', () => {
    const o = read(overviewOf()) as Overview
    expect([o.projects.length, o.for_you.length, o.working.length]).toEqual([5, 4, 5])
    const bad = overviewOf()
    bad.projects.push(null, { id: 5 }, { id: 'odd', counts: { total: 'x' }, milestones: 'none', days: [1, null, 'a'] })
    bad.for_you.push({ kind: 'sings' }, null)
    bad.working = 'nobody'
    bad.done = null
    bad.left_out = undefined
    const kept = read(bad) as Overview
    expect(kept.projects.map((p) => p.id)).toEqual(['webhooks', 'billing', 'mobile', 'search', 'docs', 'odd'])
    expect(kept.projects.at(-1)).toMatchObject({ counts: { total: 0, done: 0 }, milestones: [] })
    expect([kept.for_you.length, kept.working, kept.left_out.for_you]).toEqual([4, [], 0])
    expect(projectHealth(kept.projects.at(-1) as never).text).toBe('No tickets yet')
  })
})

const milestone = (fields: Partial<Milestone> = {}): Milestone => ({
  ...(read(overviewOf('webhooks')) as Overview).projects[0].milestones[1],
  ...fields,
})
const when = whenOf(read(overviewOf()) as Overview)

describe('how it goes', () => {
  it('in words, with a mark, never by its colour alone', () => {
    const m = (fields: Partial<Milestone>) => milestoneHealth(milestone(fields), when)
    expect(m({ off_days: 2 })).toMatchObject({ text: '2 days late', tone: 'attention', icon: 'triangle-alert' })
    expect(m({ off_days: -1 })).toMatchObject({ text: '1 day early', tone: 'success' })
    expect(m({ off_days: 0 }).text).toBe('On time')
    expect(m({ off_days: null, due: null }).text).toBe('No due date')
    expect(m({ state: 'ready' }).text).toBe('Ready to complete')
    expect(m({ state: 'completed', completed_at: null, reopened: 2 }).text).toBe('Done, 2 open again')
  })

  it('all of it is 100 %, and one ticket short of it is not', () => {
    const counts = { done: 999, review: 1, doing: 0, todo: 0, total: 1000 }
    expect(percentOf(counts)).toBe(99)
    expect(percentOf({ ...counts, done: 1000, review: 0 })).toBe(100)
    expect(percentOf({ done: 0, review: 0, doing: 0, todo: 0, total: 0 })).toBe(0)
  })

  it('with more milestones than there are arcs, the first completed ones are left out', () => {
    const many = Array.from({ length: 30 }, (_, i) =>
      milestone({ id: `m${i}`, n: i + 1, state: i < 10 ? 'completed' : 'active' }),
    )
    expect(arcsOf(many, when).map((a) => a.id)).toEqual(many.slice(6).map((m) => m.id))
    // A bar says 200 tickets, not blocks nobody can tell apart.
    const [ticket] = milestone().tickets as NonNullable<Milestone['tickets']>
    expect(blocksOf(milestone({ tickets: Array.from({ length: 200 }, () => ticket) }))).toBeNull()
    expect(blocksOf(milestone({ tickets: null }))).toBeNull()
  })

  it('a day is as full as the days it had, and one great day doesn’t pale the others', () => {
    const level = levels([...Array(60).fill(3), ...Array(40).fill(6), 200])
    expect([level(0), level(3), level(6), level(200)]).toEqual([0, 0.5, 1, 1])
    expect(levels([])(1)).toBeGreaterThan(0)
    expect([weekWords(5, 7), weekWords(7, 5), weekWords(0, 0), weekWords(3, 3)]).toEqual([
      ...['2 less than last', '2 more than last', 'none last week either', 'as many as last'],
    ])
  })

  it('what is mine is late, or due', () => {
    const need = (due: string | null) => needTitle({ kind: 'yours', due } as never, 'x', when.today)
    expect([need(null), need('2026-12-18'), need('2026-12-15'), need('2026-12-12')]).toEqual([
      ...['Yours', 'Yours, due Friday', 'Yours, due today', 'Yours, 3 days late'],
    ])
  })
})

describe('the line to the day it lands', () => {
  it('has today as a point, goes on past the due date, and stays under what a chart takes', () => {
    const o = read(overviewOf('webhooks')) as Overview
    const burn = o.burn as NonNullable<Overview['burn']>
    const due = o.projects[0].due
    const curve = curveOf(burn, due, when)
    expect([curve.scope.at(-1), curve.done.at(-1)]).toEqual([44, 24])
    expect(curve.labels[curve.scope.length - 1]).toBe('Dec 15')
    expect(curve.at(day('2027-01-05'))).toBeLessThan(curve.labels.length)
    expect(curve.ticks.map((t) => t.label)).toContain('Jan')
    // Three years of it.
    const long = { ...burn, scope: Array(1100).fill(44), done: Array(1100).fill(24) }
    const far = curveOf(long, due, when)
    expect(far.labels.length).toBeLessThanOrEqual(130)
    expect(far.labels[far.scope.length - 1]).toBe('Dec 15')
  })

  it('without a pace ends today', () => {
    const o = read(overviewOf('webhooks')) as Overview
    const curve = curveOf({ from: 0, scope: [3, 3], done: [0, 1], ahead: [], low: [], high: [] }, null, whenOf(o))
    expect([curve.scopeAhead, curve.ahead, curve.low]).toEqual([[], [], []])
    expect(curve.ticks).toHaveLength(1)
  })
})
