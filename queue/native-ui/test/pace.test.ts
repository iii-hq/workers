/** How a queue moves, from the worker's counts alone. */
import { describe, expect, it } from 'vitest'
import { type Queue, readLetters, readOverview } from '../src/model/api'
import {
  clearAt,
  cutText,
  endsOf,
  lineText,
  moveOf,
  moveText,
  paceOf,
  putBackAt,
  rateText,
  readTotals,
  scaleOf,
  sentText,
  sinceBase,
  waitOf,
  waits,
  worksAgain,
} from '../src/model/pace'
import { changesOf, configOf, formOf, lastsFor, sentenceOf, triesAt, triesToOutlast } from '../src/model/rules'
import { aboutText, clockTime, MINUTE, onText, spanText, whenText } from '../src/model/time'
import { at, CLOCK, LETTERS, NAMED, NOW, type QueueRow, queues, RULES, STOCK, TOPIC, TOTALS_THEN, VISIT } from './data'
import { counted } from './fake'

const overview = (rows: unknown[] = queues()) =>
  readOverview({
    adapter: 'builtin',
    can: { dead: true, totals: true, waiting: true, replace: true },
    clock: CLOCK,
    queues: (rows as QueueRow[]).map(counted),
  })
const [emails, stock] = overview().queues
const over = (more: object): Queue => overview([{ ...queues()[0], ...more }]).queues[0]
const flow = (arrived: number, done: number, n = 30) => ({
  recent: {
    until: NOW,
    every_ms: 10_000,
    arrived: Array(n).fill(arrived),
    done: Array(n).fill(done),
    gave_up: Array(n).fill(0),
  },
})
const base = { at: VISIT, queues: TOTALS_THEN }

it('the engine’s own topics are left out while they hold nothing', () => {
  const own = { ...queues()[2], name: 'email:signup', internal: true }
  const names = (row: object) => overview([queues()[0], row]).queues.map((q) => q.name)
  expect(names(own)).toEqual(['emails'])
  expect(names({ ...own, dlq_depth: 1 })).toEqual(['emails', 'email:signup'])
  const keepers = overview([queues()[0], { ...own, depth: 1 }, { ...own, internal: false, internal_to: 'harness' }])
  expect(keepers.queues.map((q) => q.keeper)).toEqual([null, 'the engine', 'harness'])
})

describe('a line', () => {
  it('that gets shorter says by how much, and when it is gone', () => {
    expect(paceOf(emails)).toMatchObject({ span: 5 * MINUTE })
    expect(lineText(emails, NOW)).toBe('312 wait, 27 fewer each minute')
    expect(clockTime(CLOCK, clearAt(emails, NOW) as number)).toBe('14:38')
    expect(aboutText(waitOf(emails) as number)).toBe('about 9 min')
    expect(clockTime(CLOCK, putBackAt(emails, 35, NOW) as number)).toBe('14:36')
  })

  it.each([
    ['longer', flow(3, 1), '312 wait, 12 more each minute'],
    ['level', flow(2, 2), '312 wait, as many come as go'],
    ['stopped', flow(1, 0), '312 wait, 5 run, none done in the last 5 min'],
    // Two readings say nothing about a minute.
    ['counting', flow(2, 2, 2), '312 wait'],
  ])('that is %s', (move, more, said) => {
    const q = over(more)
    expect([moveOf(q, NOW), lineText(q, NOW)]).toEqual([move, said])
    expect(clearAt(q, NOW)).toBeNull()
  })

  it('that changes by more than a thousand a minute says so as one number', () => {
    expect(lineText(over(flow(300, 100)), NOW)).toBe('312 wait, 1,200 more each minute')
    const long = over({ ...flow(100, 300), depth: 24_000 })
    expect(lineText(long, NOW)).toBe('24,000 wait, 1,200 fewer each minute')
  })

  it('that a transport does not tell of says so, not zero', () => {
    const q = over({ depth: null, delivered: null, recent: undefined })
    expect(moveOf(q, NOW)).toBe('unknown')
    expect(lineText(q, NOW)).toBe('This transport doesn’t say how many wait')
    expect([waitOf(q), putBackAt(q, 3, NOW), sinceBase(q, base)]).toEqual([null, null, null])
  })

  it('that nothing times is known only by what waits', () => {
    const q = over({ delivered: null, failed: null, recent: undefined })
    expect(moveOf(q, NOW)).toBe('untimed')
    expect(lineText(q, NOW)).toBe('312 wait')
    expect(moveOf(over({ recent: undefined }), NOW)).toBe('counting')
  })

  it('where some run and none is done is not quiet', () => {
    const q = over({ ...flow(0, 0), depth: 0, running: 5 })
    expect(moveOf(q, NOW)).toBe('held')
    expect(lineText(q, NOW)).toBe('5 run, none done in the last 5 min')
    expect(waitOf(q)).toBeNull()
    // Two that came in the last minute are only on their way.
    const now = { until: NOW, every_ms: 10_000, arrived: [0, 0, 0, 0, 0, 0, 0, 0, 1, 1], done: Array(10).fill(0) }
    expect(moveOf(over({ recent: { ...now, gave_up: now.done }, depth: 0, running: 2 }), NOW)).toBe('moving')
  })

  it('another worker keeps moves while one runs, up to half an hour with some behind it', () => {
    const kept = (depth: number, running: number | null, ago?: number) => {
      const since = ago === undefined ? undefined : NOW - ago * MINUTE
      return over({ ...flow(0, 0), name: 'harness-turn', internal_to: 'harness', depth, running, running_since: since })
    }
    for (const [q, move, said] of [
      [kept(0, 0), 'quiet', 'No wait'],
      [kept(0, 1), 'moving', 'No wait, 1 runs'],
      [kept(0, 1, 300), 'moving', 'No wait, 1 runs'],
      [kept(1, 1), 'moving', '1 waits, 1 runs'],
      [kept(1, 1, 30), 'moving', '1 waits, 1 runs'],
      [kept(1, 1, 31), 'stopped', '1 waits, 1 runs, none done in the last 5 min'],
      [kept(4, 0), 'stopped', '4 wait, none done in the last 5 min'],
      // Nothing tells whether one runs.
      [kept(4, null), 'untimed', '4 wait, none done in the last 5 min'],
    ] as const) {
      expect([moveOf(q, NOW), lineText(q, NOW)]).toEqual([move, said])
    }
    // A person's own is another matter: five of theirs that finish none are worth a word.
    expect(moveOf(over({ ...flow(0, 0), depth: 0, running: 1, running_since: NOW - 25 * MINUTE }), NOW)).toBe('held')
  })

  it('whose function nobody runs says so, and stands still only after a while', () => {
    const lately = (arrived: number[]) => ({
      recent: { until: NOW, every_ms: 10_000, arrived, done: Array(30).fill(0), gave_up: Array(30).fill(0) },
    })
    const ago = (at: number) => lately(Array.from({ length: 30 }, (_, i) => (i === at ? 4 : 0)))
    const [away, turns] = [
      { nobody_runs: ['mailer::send'] },
      { nobody_runs: ['harness::turn'], internal_to: 'harness' },
    ]
    const four = { depth: 4, running: 0 }
    for (const [more, move, said] of [
      // Four came half a minute ago: the worker may be starting again.
      [{ ...four, ...ago(27), ...away }, 'untimed', '4 wait, and nobody runs mailer::send now'],
      [{ ...four, ...ago(20), ...away }, 'stopped', '4 wait, and nobody runs mailer::send now'],
      // Its worker is there: they are on their way.
      [{ ...four, ...ago(27) }, 'moving', '4 wait'],
      [{ ...four, ...ago(20) }, 'stopped', '4 wait, none done in the last 5 min'],
      // Counted for less than a minute: this worker was just started, and theirs may be starting.
      [{ ...four, ...flow(0, 0, 5), ...away }, 'untimed', '4 wait, and nobody runs mailer::send now'],
      // One that another worker keeps has all of the five minutes.
      [{ ...four, ...ago(0), ...turns }, 'untimed', '4 wait, and nobody runs harness::turn now'],
      [{ ...four, ...lately(Array(30).fill(0)), ...turns }, 'stopped', '4 wait, and nobody runs harness::turn now'],
      // They wait for long, and their function is missing for less than a minute: its worker may be starting again.
      ...[away, turns].flatMap((gone) =>
        ([59_999, 60_000] as const).map((ms) => {
          const said = `4 wait, and nobody runs ${gone.nobody_runs[0]} now`
          const more = { ...four, ...lately(Array(30).fill(0)), ...gone, nobody_runs_since: NOW - ms }
          return [more, ms < MINUTE ? 'untimed' : 'stopped', said] as const
        }),
      ),
      // Others of it go through, or nothing tells how fast.
      [{ ...flow(2, 2), depth: 2, ...away }, 'untimed', '2 wait, and nobody runs mailer::send now'],
      [
        { depth: 4, running: null, delivered: null, recent: null, ...away },
        'untimed',
        '4 wait, and nobody runs mailer::send now',
      ],
    ] as const) {
      const q = over(more)
      expect([moveOf(q, NOW), lineText(q, NOW), waits(q, NOW)]).toEqual([
        move,
        said,
        !!q.nobodyRuns.length || move === 'stopped',
      ])
    }
    // How long is not known, whatever went through before.
    const q = over({ ...flow(1, 3), ...away })
    expect([waitOf(q), clearAt(q, NOW), putBackAt(q, 3, NOW), worksAgain(q, NOW - 10 * MINUTE, null)]).toEqual(
      Array(4).fill(null),
    )
  })

  it('nobody listens to does not move, whatever it holds', () => {
    const left = { depth: 12, dlq_depth: 3 }
    const gone = over({ no_listener: true, left_behind: left, ...left, delivered: null, recent: undefined })
    expect(lineText(gone, NOW)).toBe('12 wait, and nobody listens')
    expect([waitOf(gone), gone.dead]).toEqual([null, 3])
    // With someone else listening, only what is for them moves.
    const some = over({ left_behind: left })
    expect([some.waiting, some.left]).toEqual([300, { waiting: 12, dead: 3 }])
  })

  it('slower than one a minute is counted, not divided', () => {
    expect(moveText(stock, NOW)).toBe('No wait · 1 in the last 5 min')
    expect(rateText(0, 5 * MINUTE)).toBe('none in the last 5 min')
  })
})

describe('since the last visit', () => {
  it('counts what was done', () => {
    expect(sinceBase(emails, base)).toEqual({ done: 2890, gaveUp: 41 })
    // The store began again, or the queue is new.
    expect(sinceBase(over({ delivered: 3 }), base)).toBeNull()
    expect(sinceBase(over({ name: 'new' }), base)).toBeNull()
  })

  it('it works again when others went through and none gave up', () => {
    const last = STOCK[2].failed_at as number
    expect(worksAgain(stock, last, base)).toEqual({ since: VISIT, done: 21 })
    // Failed after the visit: the last minutes say it, if they come after.
    expect(worksAgain(stock, VISIT + 1, base)).toMatchObject({ done: 1 })
    expect(worksAgain(stock, NOW - MINUTE, base)).toBeNull()
    expect(worksAgain(over({ ...flow(1, 1), failed: 999 }), last, { ...base, queues: {} })).toMatchObject({ done: 30 })
    expect(worksAgain(stock, null, base)).toBeNull()
  })

  it('reads what was stored with care', () => {
    expect(readTotals({ at: 1, queues: { a: [1, 2], b: 'no', c: [1] } })).toEqual({ at: 1, queues: { a: [1, 2] } })
    for (const bad of [null, 3, {}, { at: 'x', queues: {} }]) expect(readTotals(bad)).toBeNull()
  })
})

describe('when they were sent', () => {
  it('is one moment, or from one to another', () => {
    expect(sentText(readLetters(STOCK, TOPIC), CLOCK, NOW)).toBe('Sent at 11:30, 3 tries each.')
    expect(sentText(readLetters(LETTERS, NAMED), CLOCK, NOW)).toBe('Sent from 13:11 to 13:41, 5 tries each.')
    expect(sentText(readLetters([STOCK[0], { ...STOCK[1], retries: 1 }], TOPIC), CLOCK, NOW)).toBe(
      'Sent at 11:30, up to 3 tries each.',
    )
    expect(sentText(readLetters([{ id: 'a', payload: 1, retries: 2 }], TOPIC), CLOCK, NOW)).toBe('2 tries.')
  })

  it('has its day when it was not today', () => {
    expect(onText(CLOCK, at(-3), NOW)).toBe('yesterday at 21:00')
    expect(whenText(CLOCK, at(-50), NOW)).toBe('Tue 22:00')
    expect(whenText(CLOCK, at(-24 * 16), NOW)).toBe('2 Dec 00:00')
  })
})

describe('the rules', () => {
  const rules = overview().queues[0].rules
  if (!rules) throw new Error('emails has rules')

  it('are a sentence', () => {
    const said = (form: Parameters<typeof sentenceOf>[0]) =>
      sentenceOf(form)
        .map((p) => (typeof p === 'string' ? p : `[${p.text}]`))
        .join(' ')
        .replace(/ ([.,])/g, '$1')
    expect(said(rules)).toBe(
      'Try [5 times], wait [10 s] and double it. [5 at a time], [in any order], up to [30 min] each.',
    )
    expect(said({ ...rules, tries: 1, inOrderBy: 'to' })).toBe(
      'Try [once]. [5 at a time], [in order for each to], up to [30 min] each.',
    )
  })

  it('say when each try is, and which trouble they outlast', () => {
    expect(triesAt(rules)).toEqual([0, 10_000, 30_000, 70_000, 150_000])
    expect(spanText(lastsFor(rules))).toBe('2 min 30 s')
    expect(triesToOutlast(15 * MINUTE, 10_000)).toBe(8)
    expect(triesToOutlast(24 * 60 * MINUTE, 1000)).toBe(16)
  })

  it('go back whole, with what this screen does not show', () => {
    const form = { ...formOf(rules), tries: 8, inOrderBy: 'to' }
    expect(changesOf(rules, form)).toBe(2)
    expect(configOf(rules, form)).toEqual({ ...RULES, max_retries: 7, type: 'fifo', message_group_field: 'to' })
    expect(configOf(rules, formOf(rules))).toEqual(RULES)
  })
})

describe('one scale for the charts', () => {
  const burst = (n: number, side: 'arrived' | 'done') => {
    const q = over(flow(2, 6))
    const r = q.recent as unknown as Record<string, number[]>
    r[side] = r[side].map((v, i) => (i === 20 ? n : v))
    return q
  }

  it('is all there is, when nothing is far past the usual', () => {
    expect(scaleOf([over(flow(2, 6)), stock])).toEqual({ up: 2, down: 6 })
    expect(cutText([over(flow(2, 6))], scaleOf([over(flow(2, 6))]), CLOCK)).toBeNull()
    // Hardly anything comes at all: the one that did is not a burst.
    expect(scaleOf([stock])).toEqual({ up: 1, down: 1 })
  })

  it.each(['arrived', 'done'] as const)('cuts a burst that %s, and says it', (side) => {
    const q = burst(130, side)
    const scale = scaleOf([q])
    expect(Math.max(scale.up, scale.down)).toBe(9)
    const text = side === 'arrived' ? '130 arrived at 14:25:08' : '130 were done at 14:25:08'
    expect(cutText([q], scale, CLOCK)).toBe(text)
  })

  it('a chart that goes less deep ends sooner, with its line at the same height', () => {
    const scale = scaleOf([over(flow(2, 6)), over(flow(3, 1))])
    const [a, b] = [endsOf(over(flow(2, 6)), scale), endsOf(over(flow(3, 1)), scale)]
    expect([a, b]).toEqual([
      { up: 3, down: 6 },
      { up: 3, down: 1 },
    ])
  })
})
