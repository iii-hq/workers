/** Runs as bars, and what they say (C4). */
import { describe, expect, it } from 'vitest'
import { type Run, type Runs, readClock, readRuns } from '../src/model/api'
import { barsOf, lateText, liveBars, slowing, storyOf, withRunIn } from '../src/model/runs'
import { MINUTE } from '../src/model/time'
import { noteOf, stamp } from '../src/model/words'
import { at, clockOf, listing, NOW, windowOf } from './data'

const clock = readClock(clockOf())

/** The board's: 48 runs of fifteen minutes, the last at 14:15; tenths of a second each. The 37th hung for 30 s. */
const TENTHS = [
  12, 11, 13, 12, 14, 12, 11, 12, 16, 12, 13, 11, 12, 12, 18, 13, 12, 11, 14, 12, 13, 12, 11, 12, 12, 21, 13, 12, 14,
  12, 24, 31, 38, 44, 61, 88, 300, 12, 11, 14, 11, 13, 10, 12, 18, 11, 10, 12,
]
const raw = TENTHS.map((tenths, i) => ({
  id: String(i).padStart(32, '0'),
  status: tenths === 300 ? 'failed' : 'ok',
  scheduled_at: at(0, 2, 30) + i * 15 * MINUTE,
  started_at: at(0, 2, 30) + i * 15 * MINUTE + 60,
  took_ms: tenths * 100,
  ...(tenths === 300 ? { error: 'warehouse-api sent no reply' } : {}),
}))
const answer = (rows: unknown[]): Runs => readRuns({ runs: [...rows].reverse(), totals: { ok: 47, failed: 1 } })
const bars = barsOf(answer(raw), 48, clock, NOW)

it('names a webhook in history even without a scheduled time', () => {
  const run = answer([{ id: 'delivery', status: 'ok', started_at: NOW, webhook: true }]).runs[0]
  expect(noteOf(run, clock)).toBe('From a webhook.')
  expect(noteOf({ ...run, status: 'failed', error: 'Stopped.' }, clock)).toBe('From a webhook. Stopped.')
})

describe('a run that found nothing', () => {
  it('says so, and one that found something does not', () => {
    const note = (more: object) => noteOf(answer([{ ...raw[0], ...more }]).runs[0], clock)
    expect(note({ nothing_to_do: true })).toBe('Nothing to do.')
    expect(note({ nothing_to_do: true, reason: 'no orders.' })).toBe('Nothing to do: no orders.')
    expect(note({ quiet: true })).toBe('It found nothing to report.')
    expect(note({})).not.toMatch(/nothing/)
  })
})

describe('the approved bars', () => {
  it('47 of 48 passed, the slow ones in warning, the failed one in danger', () => {
    expect(bars.passed).toBe('47 of 48 passed')
    expect(bars.usual).toBe(1200)
    expect(bars.tones.map((t, i) => (t ? `${i} ${t}` : '')).filter(Boolean)).toEqual([
      '31 warning',
      '32 warning',
      '33 warning',
      '34 warning',
      '35 warning',
      '36 danger',
    ])
    // 30 s would make the others a line: the top is five times the usual.
    expect([bars.seconds[36], bars.max]).toEqual([30, 6])
    expect([bars.labels[0], bars.labels[36]]).toEqual(['02:30', '11:30'])
    expect(lateText(bars.late)).toBe('Starts about 60 ms late')
  })

  it('the failed run’s card: the reason, and the wall it was coming to', () => {
    expect(slowing(bars, 36)).toBe(7)
    expect(storyOf(bars, 36, clock)).toEqual({
      title: 'Failed',
      note: 'warehouse-api sent no reply. The 7 runs before this one were each slower than the last.',
    })
    expect(storyOf(bars, 33, clock).title).toBe('Passed, slower than usual')
    expect(storyOf(bars, 0, clock)).toEqual({
      title: 'Passed',
      note: 'Started 60 ms after its time. Usually takes 1.2 s.',
    })
  })

  it('only the newest are drawn', () => {
    const last = barsOf(answer(raw), 10, clock, NOW)
    expect([last.runs.length, last.passed, last.labels[9]]).toEqual([10, '10 of 10 passed', '14:15'])
  })
})

describe('runs that have no length', () => {
  const one = (status: string, more = {}) => ({ id: status.padEnd(32, '0'), status, scheduled_at: at(0, 9), ...more })
  it('a missed or skipped one is a gap, a blocked one a stub, a running one not there yet', () => {
    const b = barsOf(
      answer([
        ...raw.slice(0, 4),
        one('missed', { count: 12, until: at(0, 12) }),
        one('skipped'),
        one('blocked', { error: 'billing::run is not allowed', started_at: at(0, 9) }),
        one('running', { started_at: at(0, 9) }),
      ]),
      48,
      clock,
      NOW,
    )
    expect(b.seconds.slice(4, 6)).toEqual([null, null])
    expect(b.seconds[6]).toBeGreaterThan(0)
    expect(b.runs).toHaveLength(7)
    expect(b.passed).toBe('4 of 5 passed')
    expect(storyOf(b, 4, clock)).toEqual({
      title: 'Missed 12 times',
      note: 'The computer, the engine or the cron worker was off (12 times, until 12:00).',
    })
    expect(storyOf(b, 6, clock).note).toContain('billing::run is not allowed. Nothing was called.')
  })

  it('with too few runs there is no usual, and nothing is slow', () => {
    const b = barsOf(answer(raw.slice(35, 37)), 48, clock, NOW)
    expect([b.usual, b.late, b.tones]).toEqual([null, null, [null, 'danger']])
    const none = barsOf(answer([]), 48, clock, NOW)
    expect([none.seconds, none.passed]).toEqual([[], '0 of 0 passed'])
    expect(none.max).toBeGreaterThan(0)
  })
})

it('a run that starts and ends changes one line of the answer', () => {
  const before = answer(raw.slice(0, 2))
  const run: Run = { ...before.runs[0], id: 'new', status: 'running' }
  const during = withRunIn(before, run)
  expect(during.runs.map((r) => r.id)).toEqual(['new', ...before.runs.map((r) => r.id)])
  const after = withRunIn(during, { ...run, status: 'ok' })
  expect(after.runs.map((r) => r.status)).toEqual(['ok', 'ok', 'ok'])
})

it('the live row counts the starts of each minute, from when it began to run', () => {
  const s = { ...listing(['poll']).schedules[0], since: NOW - 10 * MINUTE }
  const w = windowOf(at(-1), at(2), 400, ['poll'], { poll: [{ id: 'x', at: NOW - 5 * MINUTE, status: 'failed' }] })
  const live = liveBars(s, w, NOW)
  expect(live.at).toBe(at(0, 14, 26))
  expect(live.counts).toHaveLength(24)
  // 14:26:48: five so far in this minute. Before it began, none.
  expect(live.counts.slice(-3)).toEqual([6, 6, 5])
  expect(live.counts.slice(0, 13)).toEqual(Array(13).fill(0))
  expect(live.tones.filter((t) => t === 'danger')).toHaveLength(1)
})

it('a moment is a time today and a date before it', () => {
  expect([stamp(clock, at(0, 9), NOW), stamp(clock, at(-1, 9), NOW)]).toEqual(['09:00', '17 Dec at 09:00'])
})
