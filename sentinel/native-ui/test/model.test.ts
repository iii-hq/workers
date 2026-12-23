/** The sums and the words under the pages: what goes on, the days by hour, the lanes, one error beside another. */
import { describe, expect, it } from 'vitest'
import { type Bundle, type Hours, type Problem, readBundle, readHealth, readProblem } from '../src/model/api'
import { apart, chainOf, isSame, shapeOf, stepsOf, wholeText } from '../src/model/error'
import { dailyOf, goingUntil, hasStopped, heatOf, isGoing, likeLastWeek, paceText, stretchOf } from '../src/model/hours'
import { HUES, huesOf, readKept } from '../src/model/hues'
import { windowOf } from '../src/model/lanes'
import { cardsOf, isFound, near, silence } from '../src/model/problems'
import { DAY, HOUR, MINUTE } from '../src/model/time'
import { aboutText, firstSentence, labelOf, why } from '../src/model/words'
import { at, clockOf, GROUPS, NOW } from './data'

const clock = clockOf(NOW)
/** One that is calm, of which all was read. */
const KNOWN = { going: false, stopped: false, first: null, from: 0 }
const problem = (more: object = {}): Problem => readProblem({ ...GROUPS.smtp.row, id: 'grp_x', ...more }) as Problem
/** Hours as the worker answers them, from the moments. */
function hours(times: number[], known = true): Hours {
  const all = new Map<number, number>()
  for (const t of times) all.set(Math.floor(t / HOUR) * HOUR, (all.get(Math.floor(t / HOUR) * HOUR) ?? 0) + 1)
  return {
    problemId: 'grp_x',
    hours: [...all].map(([from, count]) => ({ at: from, count })),
    times: known ? times : null,
  } as Hours
}

describe('whether one goes on', () => {
  const stretch = (minutesAgo: number[]) =>
    stretchOf(hours(minutesAgo.map((m) => NOW - m * MINUTE).sort((a, b) => a - b)), problem())

  it('is told by its own pace, between ten minutes and an hour after the last', () => {
    const often = stretch([7, 6, 5, 4])
    expect(isGoing(often, NOW)).toBe(true)
    expect(goingUntil(often)).toBe(NOW + 6 * MINUTE)
    const slow = stretch([120, 80, 40])
    expect(goingUntil(slow)).toBe(NOW + 20 * MINUTE)
  })

  it('is not for one or two, nor for those far apart', () => {
    expect(isGoing(stretch([1]), NOW)).toBe(false)
    // The second may be a try again.
    expect(isGoing(stretch([2, 1]), NOW)).toBe(false)
    expect(isGoing(stretch([400, 200, 1]), NOW)).toBe(false)
    // A minute after it, nobody can call it quiet either.
    expect([hasStopped(stretch([1]), NOW), hasStopped(stretch([2, 1]), NOW)]).toEqual([false, false])
    expect([hasStopped(stretch([10]), NOW), hasStopped(stretch([12, 11]), NOW)]).toEqual([true, true])
  })

  it('is not known without the moments, until an hour went by', () => {
    const blind = stretchOf(hours([NOW - 4 * MINUTE], false), problem({ last_seen_ms: NOW - 4 * MINUTE }))
    expect([isGoing(blind, NOW), hasStopped(blind, NOW)]).toEqual([false, false])
    const old = stretchOf(hours([], false), problem({ last_seen_ms: NOW - 2 * HOUR }))
    expect(hasStopped(old, NOW)).toBe(true)
  })

  it('has a pace in words', () => {
    expect(paceText(stretch([36, 27, 18, 9]))).toBe('one every 9 min')
    expect(paceText(stretch([3, 2, 1]))).toBe('one a minute')
    expect(paceText(stretch([3, 2.75, 2.5, 2.25, 2, 1.75]))).toBe('4 a minute')
    // Ten seconds of them are not fifty a minute.
    expect(paceText(stretch([1, 0.95, 0.9, 0.85]))).toBe('4 in 9 s')
    expect(paceText(stretch([1]))).toBe(null)
  })
})

describe('the days by hour', () => {
  it('have six hours at least, and the ones with errors inside', () => {
    const late = heatOf(hours([at(0, 23, 30), at(-1, 23, 10)]), clock, at(0, 23, 50), KNOWN)
    expect(late?.columns).toEqual(['18', '19', '20', '21', '22', '23'])
    const wide = heatOf(hours([at(-1, 2), at(0, 13)]), clock, NOW, KNOWN)
    expect(wide?.columns.length).toBe(12)
  })

  it('are the last seven, with an error in the brightest', () => {
    const heat = heatOf(hours(Array.from({ length: 12 }, (_, d) => at(-d, 9))), clock, NOW, KNOWN)
    expect(heat?.rows).toHaveLength(7)
    expect(heat?.rows.at(-1)).toBe('Today')
    expect(heat?.cells.every((c) => c.level === 1)).toBe(true)
  })

  it('say the hours of a week ago only when they are', () => {
    const friday = (day: number, minutes: number[]) => minutes.map((m) => at(day, 10, m))
    expect(likeLastWeek(hours([...friday(-7, [0, 40]), ...friday(0, [10, 45])]), clock, NOW)).toBe('as last Friday')
    expect(likeLastWeek(hours([...friday(-7, [0]), at(0, 13)]), clock, NOW)).toBe(null)
    expect(likeLastWeek(hours(friday(0, [10])), clock, NOW)).toBe(null)
  })

  it('say of an hour what is of that hour, and of the day what is of the day', () => {
    const times = [at(-1, 10, 21), at(-1, 13, 46), at(-1, 15, 37), at(0, 9, 5), at(0, 9, 40)]
    const heat = heatOf(hours(times), clock, NOW, { ...KNOWN, first: times[0] })
    const text = (r: number, hour: number) => heat?.tell(r, hour - Number(heat.columns[0])).text
    expect(text(0, 13)).toBe('At 13:46. The first day, from 10:21 to 15:37.')
    // All of the day is in that hour.
    expect(text(1, 9)).toBe('09:05 to 09:40.')
    const later = heatOf(hours(times), clock, NOW, { ...KNOWN, first: at(-9, 1) })
    expect(later?.tell(0, 13 - Number(later.columns[0])).text).toBe('At 13:46. That day from 10:21 to 15:37.')
    // Without the moments, the hour of an error is all that is known of it.
    const rough = heatOf(hours(times, false), clock, NOW, KNOWN)
    expect(rough?.tell(0, 13 - Number(rough.columns[0])).text).toBe('That day from 10:00 to 16:00.')
  })

  it('make a habit of one that comes most days', () => {
    const nights = hours([-5, -4, -3, -2, -1, 0].map((d) => at(d, 3, 1)))
    expect(dailyOf(nights, clock, NOW)).toBe('1 a night')
    expect(dailyOf(hours([at(-20, 3), at(-10, 3), at(0, 3)]), clock, NOW)).toBe(null)
  })
})

describe('the axis of the lanes', () => {
  it('ends after now, inside the day', () => {
    const w = windowOf(1, clock, NOW)
    expect([w.from, w.to]).toEqual([at(0, 0), at(0, 16)])
    expect(windowOf(1, clock, at(0, 23, 40)).to).toBe(at(1, 0))
    expect(windowOf(2, clock, NOW).from).toBe(at(-6, 0))
    expect(windowOf(0, clock, NOW).to - windowOf(0, clock, NOW).from).toBe(6.5 * HOUR)
  })

  it('does not go before the day on a phone', () => {
    expect(windowOf(1, clock, at(0, 1, 10), true).from).toBe(at(0, 0))
  })
})

describe('a silence', () => {
  const quiet = (count: number, seen: number, from: number) =>
    problem({
      status: 'ignored',
      occurrence_count: seen,
      ignore_rule: { kind: 'occurrences', count },
      ignore_baseline: { occurrence_count: from },
    })

  it('counts from when it was asked for', () => {
    expect(silence(quiet(50, 50, 7))).toEqual({ done: 43, of: 50, left: 7 })
    expect(near(quiet(50, 50, 7))).toBeCloseTo(0.86)
  })

  it('never is past its end', () => {
    expect(silence(quiet(50, 90, 7))).toEqual({ done: 50, of: 50, left: 0 })
  })

  it('is not measured without where it began', () => {
    const old = problem({ status: 'ignored', ignore_rule: { kind: 'occurrences', count: 50 } })
    expect(silence(old)).toBe(null)
  })
})

describe('where a problem stands', () => {
  const stands = (more: object) => {
    const watch = { on: true, since: 0, lost: null }
    const around = {
      day: null,
      clock,
      looks: new Map(),
      allLooks: true,
      sent: {},
      now: NOW,
      watch,
      ignored: [],
      heard: new Map(),
    }
    const { word, detail } = labelOf(cardsOf([problem(more)], around)[0], clock, NOW)
    return `${word} ${detail}`
  }
  it('is not open once it was closed or silenced', () => {
    const silent = (ignore_rule: object) => stands({ status: 'ignored', ignore_rule })
    expect(silent({ kind: 'forever' })).toBe('Silenced for good')
    expect(silent({ kind: 'occurrences', count: 50 })).toBe('Silenced until 50 more')
    expect(silent({ kind: 'version_change' })).toBe('Silenced until a new version runs')
    const closed = { status: 'resolved', resolved_at_ms: at(0, 13, 46) }
    expect(stands(closed)).toBe('Closed at 13:46')
    expect(stands({ ...closed, resolve_until_version_change: true })).toBe('Closed until a new version runs')
    expect(stands({ status: 'new' })).toMatch(/^(New|Open|Still going) /)
  })
})

describe('what an agent found', () => {
  it('is a cause when it names one, sure enough or with a fix', () => {
    const say = (category: string, confidence: 'high' | 'low', hasFix: boolean) =>
      isFound({ category, confidence, hasFix })
    expect([say('bug', 'high', false), say('bug', 'low', true)]).toEqual([true, true])
    expect([say('unknown', 'high', true), say('unknown', 'low', true), say('bug', 'low', false)]).toEqual([
      false,
      false,
      false,
    ])
  })

  it('fits a card in its first sentence', () => {
    expect(firstSentence('It asks for 2.5 MB at once. Then it stops.')).toBe('It asks for 2.5 MB at once.')
    expect(firstSentence('a '.repeat(200), 20).length).toBeLessThanOrEqual(20)
    expect(firstSentence('')).toBe('')
  })
})

describe('one error', () => {
  const span = (id: string, parent: string | null, from: number, more: object = {}) => ({
    span_id: id,
    parent_span_id: parent,
    name: `execute ${id}`,
    service_name: 'inventory',
    start_time_unix_nano: from * 1e6,
    end_time_unix_nano: (from + 500) * 1e6,
    status: 'ok',
    attributes: {},
    events: [],
    ...more,
  })
  const bundle = (spans: object[], origin: string): Bundle =>
    readBundle({ evidence: { spans, logs: [], origin_span_id: origin, trace_tags: {} } }) as Bundle

  it('is led to by the calls it was made in, not by those beside them', () => {
    const b = bundle(
      [
        span('root', null, NOW),
        span('beside', 'root', NOW + 10),
        span('mid', 'root', NOW + 20),
        span('bad', 'mid', NOW + 30, { status: 'error' }),
      ],
      'bad',
    )
    expect(chainOf(b).map((s) => s.name)).toEqual(['execute root', 'execute mid', 'execute bad'])
    expect(stepsOf(b, clock).at(-1)).toMatchObject({ title: 'bad, after 0.5 s', state: 'failed' })
  })

  it('survives parents that turn in a circle, and a long chain', () => {
    const round = bundle([span('a', 'b', NOW), span('b', 'a', NOW + 1, { status: 'error' })], 'b')
    expect(chainOf(round)).toHaveLength(2)
    const long = Array.from({ length: 30 }, (_, i) => span(`s${i}`, i ? `s${i - 1}` : null, NOW + i))
    const steps = stepsOf(bundle(long, 's29'), clock)
    expect(steps).toHaveLength(9)
    expect(steps[2].title).toBe('22 more calls in between')
  })

  const occurrence = (message: string, version = '1') =>
    ({
      id: 'o',
      at: NOW,
      source: 'trace',
      traceId: null,
      sessionId: null,
      version,
      message,
      cut: false,
      whole: true,
    }) as const

  it('is compared by its fields, and by its words only when nothing else differs', () => {
    const b = bundle([span('bad', null, NOW, { status: 'error', attributes: { items: '40', trace_id: 'x' } })], 'bad')
    const other = bundle(
      [span('bad', null, NOW, { status: 'error', attributes: { items: '12', trace_id: 'y' } })],
      'bad',
    )
    const fields = apart(shapeOf(occurrence('no reply in 3 s'), other), shapeOf(occurrence('no reply in 4 s'), b), true)
    expect(fields.before).toMatchObject({ items: 12 })
    expect(Object.keys(fields.after)).not.toEqual(expect.arrayContaining(['said']))
    expect(Object.keys(fields.after)).not.toContain('trace_id')
    const words = apart(shapeOf(occurrence('no reply in 3 s'), b), shapeOf(occurrence('no reply in 4 s'), b), true)
    expect([words.before.said, words.after.said]).toEqual(['no reply in 3 s', 'no reply in 4 s'])
    expect(isSame(shapeOf(occurrence('a'), b), shapeOf(occurrence('a'), b))).toBe(true)
  })

  it('is compared by what both kept when one is only words', () => {
    const b = bundle([span('bad', null, NOW, { status: 'error', attributes: { items: '40' } })], 'bad')
    const { before, after } = apart(shapeOf(occurrence('a', '1'), null), shapeOf(occurrence('b', '2'), b), false)
    expect(before).toEqual({ worker: '1', said: 'a' })
    expect(after).toEqual({ worker: '2', said: 'b' })
  })

  it('is copied whole as text', () => {
    const b = bundle([span('bad', null, NOW, { status: 'error', attributes: { items: '40' } })], 'bad')
    const text = wholeText('It broke · inventory', occurrence('no reply'), b, clock)
    expect(text).toContain('What led to it:\n- 14:26 bad, after 0.5 s (inventory)')
    expect(text).toContain('"items": 40')
  })
})

describe('a colour for each worker', () => {
  it('stays when others come and go', () => {
    const five = ['mailer', 'inventory', 'checkout', 'queue', 'backup']
    const first = huesOf(five)
    expect(new Set(Object.values(first)).size).toBe(HUES.length)
    const later = huesOf(['billing', ...five.slice(1)], first)
    for (const w of five) expect(later[w]).toBe(first[w])
    // Red says that something goes on: it is no worker's.
    expect(HUES).not.toContain('rose')
  })

  it('reads back only colours', () => {
    expect(readKept({ a: 'blue', b: 'pink', c: 3 })).toEqual({ a: 'blue' })
    expect(readKept('x')).toEqual({})
  })
})

describe('what comes from outside', () => {
  it('may be anything', () => {
    for (const odd of [null, 3, 'x', [], {}, { groups: 3 }]) {
      expect(readProblem(odd)).toBe(null)
      expect(() => readHealth(odd)).not.toThrow()
      expect(() => readBundle(odd)).not.toThrow()
    }
  })

  it('a title without the marks of the worker', () => {
    expect(problem({ title: 'Error: no reply in <n> s for <str>' }).title).toBe('no reply in … s for …')
    expect(problem({ title: 'TypeError: x is <n>' }).title).toBe('TypeError: x is …')
    expect(problem({ title: 'Error: ' }).title).toBe('An error without a message')
    // As the worker's own test has them: a conversation is called what its page is.
    for (const [title, said] of [
      ['TypeError: <str> is not a function', 'TypeError: … is not a function'],
      ['SmtpError: <n> <n>.<n> too many connections from <n>', 'SmtpError: … too many connections from …'],
      ['Error: too many connections', 'too many connections'],
      ['<n> seconds without an answer', '… seconds without an answer'],
      ['Error: <n>: no such mailbox', '…: no such mailbox'],
      ['<n> of <n> workers failed', '… of … workers failed'],
      ['DiskError: <n>% used', 'DiskError: …% used'],
      ['[<n>:<n>:<n>] no route to host', 'no route to host'],
      ['<n>-<n>-<n> <n>:<n>:<n> no route to host', 'no route to host'],
      ['<n>-<n>-<n> is not a valid date', '… is not a valid date'],
      ['<n>-<n>-<n> is taken', '… is taken'],
      ['<n>:<n>:<n> is not a time', '… is not a time'],
      ['<n>-<n>-<n>T<n>:<n>:<n>Z <n> of <n> failed', '… of … failed'],
      ['DbError: [<id>] <n>.<n>:<n>: connection refused', 'DbError: connection refused'],
      ['<n>.<n>:<n> refused the connection', '… refused the connection'],
      ['shop::pay: <hex>: not found', 'shop::pay: not found'],
      ['<id> was not found', '… was not found'],
      ['<id>: ', '…:'],
      ['HttpError: <n>', 'HttpError: …'],
      ['sent <n>, <n>-<n>. <n>: again', 'sent …: again'],
      ['login of [redacted:email] failed', 'login of … failed'],
      ['a <b> and [x]', 'a <b> and [x]'],
      [`E: ${'word <id> '.repeat(20)}`.slice(0, 120), `E: ${'word … '.repeat(11)}word…`],
      // Without spaces there is no word to cut at.
      [`Error: ${'接続が多すぎます'.repeat(20)}`.slice(0, 120), `${'接続が多すぎます'.repeat(14)}…`],
      [`${'x'.repeat(116)}<path>`.slice(0, 120), `${'x'.repeat(116)}…`],
    ])
      expect(problem({ title }).title).toBe(said)
  })

  it('an error in the words of a person', () => {
    expect(why(new Error('sentinel/invalid_request: nothing to undo: something else happened'))).not.toContain(
      'invalid_request',
    )
  })

  it('lengths are said in round words', () => {
    expect(aboutText(7 * HOUR)).toBe('About 7 hours')
    expect(aboutText(3 * DAY)).toBe('About 3 days')
  })
})
