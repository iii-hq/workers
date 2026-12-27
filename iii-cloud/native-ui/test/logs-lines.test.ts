/** Every line of a log as a person reads it: what repeats once, what is routine as a murmur, a silence noticed. */
import { describe, expect, it } from 'vitest'
import {
  brokeOf,
  countsText,
  isTrace,
  join,
  type LogLine,
  type LogRow,
  murmurText,
  offset,
  readFacets,
  readLogLine,
  readPage,
  readTally,
  rowsOf,
  type Slot,
  shapeOf,
  slotsOf,
  tallies,
  troubles,
  wholeLine,
} from '../src/model/logs-lines'
import { answerLog } from './logs'
import { at, HOUR, iso, type Json, MINUTE, NOW } from './world'

const T = at(0, 15, 6)
const raw = (ms: number, message: string, more: Json = {}): Json => ({
  time: iso(T + ms),
  source: 'worker',
  worker: 'api',
  level: 'info',
  message,
  ...more,
})
const line = (ms: number, message: string, more: Json = {}): LogLine => readLogLine(raw(ms, message, more)) as LogLine
const NONE = new Set<string>()
const rows = (lines: LogLine[], more: Partial<Parameters<typeof rowsOf>[1]> = {}): LogRow[] =>
  rowsOf(lines, { folded: true, open: NONE, ...more })
const told = (all: LogRow[]): string[] =>
  all.map((r) =>
    r.kind === 'line'
      ? `${r.text}${r.times > 1 ? ` ×${r.times}` : ''}`
      : r.kind === 'murmur'
        ? murmurText(r)
        : r.kind === 'note'
          ? r.text
          : 'minute',
  )

describe('a line', () => {
  it('is its first line, and what comes under it is its body', () => {
    const l = line(951, '\n\nFATAL ERROR\n    at keep (/app/a.ts:1)\n    at b\n', { worker: 'tracker', level: 'error' })
    expect(l).toMatchObject({ text: 'FATAL ERROR', body: '    at keep (/app/a.ts:1)\n    at b', who: 'tracker' })
    expect(line(0, 'one').body).toBeNull()
    expect(line(0, '  \n ').text).toBe('(an empty line)')
    expect(wholeLine(l)).toBe('FATAL ERROR\n    at keep (/app/a.ts:1)\n    at b')
  })
  it('of a stranger changes nothing on the screen, and is no line without a time', () => {
    expect(line(0, '\u202egnp.exe\u202c \u001b[31mred\u001b[0m').text).toBe('gnp.exe red')
    expect(readLogLine({ time: 'soon', message: 'x' })).toBeNull()
    expect(readLogLine({ time: iso(T) })).toBeNull()
    expect(readLogLine(null)).toBeNull()
  })
  it('has the shape of others that say the same with other values', () => {
    expect(shapeOf('GET /parcels/7698/route took 1.3 s')).toBe(shapeOf('GET /parcels/7748/route took 7.2 s'))
    expect(shapeOf('told ana@example.com')).not.toBe(shapeOf('told leo@example.com'))
  })
  it('that is the very same as another in its page is still two', () => {
    const page = readPage({ lines: [raw(0, 'x'), raw(0, 'x'), raw(0, 'y')], next_cursor: 'c1' })
    expect(page?.cursor).toBe('c1')
    expect(new Set(page?.lines.map((l) => l.key)).size).toBe(3)
    expect(readPage({ lines: 'no' })).toBeNull()
  })
})

describe('two stretches of lines', () => {
  it('are joined once, though they overlap', () => {
    const all = [0, 100, 200, 300].map((ms) => line(ms, `l${ms}`))
    expect(join(all.slice(0, 3), all.slice(1)).map((l) => l.text)).toEqual(['l0', 'l100', 'l200', 'l300'])
    expect(join([], all)).toHaveLength(4)
  })
  it('are put in order when two copies wrote at once', () => {
    expect(join([line(0, 'a'), line(300, 'd')], [line(100, 'b'), line(400, 'e')]).map((l) => l.text)).toEqual([
      'a',
      'b',
      'd',
      'e',
    ])
  })
})

describe('the rows', () => {
  it('say what repeats once, with what varies left open', () => {
    const lines = [12_008, 12_308, 13_000].map((ms, i) =>
      line(ms, `GET /parcels/${7698 + i * 50}/route 503, tracker sent no reply`, { level: 'error' }),
    )
    const all = rows([...lines, line(14_000, 'started')])
    expect(told(all)).toEqual(['minute', 'GET /parcels/…/route 503, tracker sent no reply ×3', 'started'])
    // Opened by hand, each is there; later ones too.
    const one = all[1].key
    expect(told(rows([...lines, line(14_000, 'started')], { open: new Set([one]) }))).toHaveLength(5)
  })
  it('never fold what is far apart, nor a run longer than a minute', () => {
    const slow = [0, 16_000, 32_000].map((ms) => line(ms, 'busy', { level: 'warn' }))
    expect(told(rows(slow)).filter((t) => t === 'busy')).toHaveLength(3)
    const long = Array.from({ length: 13 }, (_, i) => line(i * 10_000, 'busy', { level: 'warn' }))
    // Each run begins a new row after a minute, so that what follows it still follows it.
    expect(told(rows(long)).filter((t) => t !== 'minute')).toEqual(['busy ×6', 'busy ×6', 'busy'])
  })
  it('make a murmur of what is routine, never of what went wrong', () => {
    const usual = Array.from({ length: 6 }, (_, i) => line(i * 1000, `GET /parcels/${i} 200 in ${i} ms`))
    const all = rows([...usual, line(6000, 'odd'), line(7000, 'GET /parcels/9 200 in 9 ms')])
    expect(told(all)).toEqual(['minute', '6 usual lines from api', 'odd', 'GET /parcels/9 200 in 9 ms'])
    expect(told(rows([...usual, line(6000, 'odd')], { open: new Set([all[1].key]) }))).toHaveLength(8)
    const m = { ...(all[1] as LogRow & { kind: 'murmur' }), lines: 1041 }
    const said = (who: string[]) => murmurText({ ...m, who })
    expect([said(['api', 'iii']), said(['api', 'iii', 'notify'])]).toEqual([
      '1,041 usual lines from api and iii',
      '1,041 usual lines from 3 voices',
    ])
    const bad = usual.map((l) => ({ ...l, level: 'error' as const }))
    expect(told(rows(bad)).join()).not.toContain('usual')
    // Where a person looks for something, each line is there.
    expect(told(rows(usual, { folded: false }))).toHaveLength(7)
  })
  it('make the line that broke it bigger than its neighbours: the first after a while without any', () => {
    const fell = (ms: number, text = 'FATAL ERROR') => line(ms, text, { level: 'error', worker: 'tracker' })
    const big = (lines: LogLine[], opened: boolean) =>
      rowsOf(lines, { folded: true, open: NONE, broke: brokeOf(lines, opened) }).flatMap((r) =>
        r.kind === 'line' && r.broke ? [r.line.at - T] : [],
      )
    const all = [line(0, 'fine'), fell(1000), fell(3000, 'and so on'), fell(200_000, 'again')]
    expect(big(all, true)).toEqual([1000, 200_000])
    // The newest lines may begin in the middle of it: what came before them isn't known.
    expect(big(all, false)).toEqual([200_000])
    expect(big([line(0, 'busy', { level: 'warn' })], true)).toEqual([])
  })
  it('tell of a silence after an error, however seldom that voice speaks', () => {
    const lines = [
      line(0, 'FATAL ERROR', { level: 'error', worker: 'tracker' }),
      line(1000, 'GET /a 503', { level: 'error' }),
      line(29_600, 'started', { worker: 'tracker' }),
    ]
    expect(told(rows(lines)).slice(-2)).toEqual(['tracker said nothing for 30 seconds', 'started'])
  })
  it('notice a voice that went quiet, and only one that speaks often', () => {
    const talks = Array.from({ length: 10 }, (_, i) => line(i * 1000, `beat ${'abcdefghij'[i]}`, { worker: 'tracker' }))
    const back = line(41_902, 'started, no routes', { worker: 'tracker' })
    expect(told(rows([...talks, back]))).toContain('tracker said nothing for 33 seconds')
    expect(told(rows([talks[0], back])).join()).not.toContain('said nothing')
    // With lines left out nobody knows whether it was quiet.
    expect(told(rows([...talks, back], { whole: false })).join()).not.toContain('said nothing')
  })
  it('say where lines are missing, also after the last one', () => {
    const holes = [
      { at: T + 500, text: '12 lines were missed here' },
      { at: T + 9000, text: 'Some lines were missed here' },
    ]
    expect(told(rows([line(0, 'a'), line(1000, 'b')], { holes }))).toEqual([
      'minute',
      'a',
      '12 lines were missed here',
      'b',
      'Some lines were missed here',
    ])
  })
  it('each have their own key', () => {
    const page = readPage(
      (answerLog('/teams/acme/environments/cour-prod/logs', { until: iso(at(0, 15, 6, 40)) }) as { body: Json }).body,
    )
    const all = rows(page?.lines ?? [])
    expect(all.length).toBeGreaterThan(5)
    expect(new Set(all.map((r) => r.key)).size).toBe(all.length)
  })
})

describe('side by side', () => {
  const page = () =>
    readPage(
      (answerLog('/teams/acme/environments/cour-prod/logs', { until: iso(at(0, 15, 6, 40)) }) as { body: Json }).body,
    )?.lines ?? []
  it('each voice keeps its column, in the order of one clock', () => {
    const all = slotsOf(
      [
        line(11_700, 'queue near: 4 waiting', { worker: null, source: 'engine' }),
        line(11_951, 'FATAL ERROR', { worker: 'tracker', level: 'error' }),
        line(12_008, 'GET /a 503', { level: 'error' }),
        line(12_330, 'tracker left', { worker: null, source: 'engine', level: 'warn' }),
        line(12_400, 'POST /b 503', { level: 'error' }),
        line(15_000, 'started', { worker: 'tracker' }),
      ],
      ['tracker', 'api', 'iii'],
      { folded: true, open: NONE },
    )
    const cells = all.flatMap((s) =>
      s.kind === 'slot' ? [s.cells.map((c) => (c?.kind === 'line' ? c.text : null))] : [],
    )
    expect(cells).toEqual([
      [null, null, 'queue near: 4 waiting'],
      // Said right after, and yet not beside what was usual.
      ['FATAL ERROR', 'GET /a 503', 'tracker left'],
      [null, 'POST /b 503', null],
      ['started', null, null],
    ])
  })
  it('tells a silence in its own column, beside what the others say while it lasts', () => {
    const talks = Array.from({ length: 10 }, (_, i) => line(i * 1000, `beat ${'abcdefghij'[i]}`, { worker: 'tracker' }))
    const fell = line(9500, 'FATAL ERROR', { worker: 'tracker', level: 'error' })
    const back = line(39_500, 'started', { worker: 'tracker' })
    const said = (...others: LogLine[]) =>
      slotsOf([...talks, fell, ...others, back], ['tracker', 'api'], { folded: true, open: NONE })
        .slice(-3)
        .map((s) => (s.kind === 'slot' ? s.cells.map((c) => (c && 'text' in c ? c.text : null)) : 'minute'))
    expect(said(line(10_000, 'GET /a 503', { level: 'error' }), line(11_000, 'GET /b 200'))).toEqual([
      ['FATAL ERROR', 'GET /a 503'],
      ['tracker said nothing for 30 seconds', 'GET /b 200'],
      ['started', null],
    ])
    // With nobody else to hear it stands alone, before the voice comes back.
    expect(said()).toEqual([
      ['FATAL ERROR', null],
      ['tracker said nothing for 30 seconds', null],
      ['started', null],
    ])
  })
  it('says no more than what each of them says alone', () => {
    const voices = ['api', 'notify', 'tracker', 'iii']
    const slots = slotsOf(page(), voices, { folded: true, open: NONE }).filter((s): s is Slot => s.kind === 'slot')
    voices.forEach((who, i) => {
      const alone = rows(
        page().filter((l) => l.who === who),
        { column: true },
      ).filter((r) => r.kind !== 'minute')
      expect(slots.flatMap((s) => s.cells[i] ?? [])).toEqual(alone)
      // Two murmurs of one voice never stand one under the other within a minute.
      const kinds = rows(page().filter((l) => l.who === who)).map((r) => r.kind)
      expect(kinds.some((k, n) => k === 'murmur' && kinds[n + 1] === 'murmur')).toBe(false)
    })
    expect(new Set(slots.map((s) => s.key)).size).toBe(slots.length)
  })
})

describe('the hours above', () => {
  const part = (from: number, every: number, error: number[], warn = error.map(() => 0)): Json => ({
    step_seconds: every / 1000,
    buckets: error.map((e, i) => ({ start: iso(from + i * every), debug: 1, info: 9, warn: warn[i], error: e })),
  })
  const hour = tallies(
    [readTally(part(T, MINUTE, [0, 3, 2], [1, 0, 0])), null, readTally(part(T + 6 * MINUTE, MINUTE, [4, 0, 0]))],
    T,
    MINUTE,
    9,
  )
  it('are several answers side by side, with what wasn’t read left out', () => {
    expect(hour.error).toEqual([0, 3, 2, null, null, null, 4, 0, 0])
    expect(hour.rest[3]).toBeNull()
    expect(readTally({ buckets: [] })).toBeNull()
  })
  it('say where trouble began, and how much there was', () => {
    expect(troubles(hour)).toEqual([1, 6])
    // With no error at all, warnings are the trouble.
    expect(troubles({ ...hour, error: hour.error.map(() => 0) })).toEqual([0])
    expect(countsText(hour, 1)).toBe('3 errors and 10 other lines')
    expect(countsText(hour, 0)).toBe('1 warning and 10 other lines')
    expect(countsText(hour, 4)).toBe('Not read yet')
    expect(countsText({ rest: [0], warn: [0], error: [0] }, 0)).toBe('It said nothing')
  })
})

describe('who speaks', () => {
  it('is every worker, and iii itself', () => {
    const { body } = answerLog('/teams/acme/environments/cour-prod/logs/facets', { since: iso(NOW - 3 * HOUR) }) as {
      body: Json
    }
    const facets = readFacets(body)
    expect(facets?.voices.map((v) => v.who)).toEqual(['api', 'notify', 'tracker', 'iii'])
    expect(facets?.problems).toBeGreaterThan(400)
    expect(readFacets({})).toEqual({ problems: 0, voices: [], others: 0 })
  })
})

it('says how far a line is from another, and knows a request’s id', () => {
  expect([0, 57, -733, 1100, -1149, 120_000].map(offset)).toEqual([
    'here',
    '+57 ms',
    '−733 ms',
    '+1.1 s',
    '−1.1 s',
    '+2 min',
  ])
  expect(isTrace(' A1f09c44a1f09c44a1f09c44a1f09c44 ')).toBe(true)
  expect(isTrace('a1f09c44')).toBe(false)
})
