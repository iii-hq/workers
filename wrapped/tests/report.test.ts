import assert from 'node:assert/strict'
import { test } from 'node:test'
import { buildHistory, type Chat } from '../src/history.ts'
import { buildReport } from '../src/report/report.ts'
import { yearBounds } from '../src/year.ts'
import { answered, at, chat, DAY, HOUR, MINUTE, madeUpYear, sent, typed } from './made-up.ts'

const report = (chats: Chat[], timeZone = 'UTC') => {
  const { from, until } = yearBounds(2026, timeZone)
  return buildReport(buildHistory(chats, from, until), 2026, timeZone)
}
const MONDAY = at('2026-05-04T10:00:00Z')
/** `count` prompts, ten minutes apart, each answered after five. */
const day = (id: string, start: number, count: number, model?: string, usd?: number) =>
  chat(
    id,
    Array.from({ length: count }, (_, n) => [
      typed(start + n * 10 * MINUTE),
      answered(start + (n * 10 + 5) * MINUTE, model, usd),
    ]).flat(),
  )

test('a year without chats has nothing to tell', () => {
  assert.deepEqual(report([]), {
    year: 2026,
    unit: 'day',
    since: null,
    prompts: 0,
    settledThreads: 0,
    daily: [],
    peakAgents: 0,
    title: 'regular',
    titleValue: 0,
  })
})

test('a handful of prompts is counted and not interpreted', () => {
  const few = report([day('a', MONDAY, 19)])
  assert.equal(few.prompts, 19)
  assert.deepEqual([few.peak, few.hours, few.spend, few.longestThread], [undefined, undefined, undefined, undefined])
})

test('every part of a full year is there', () => {
  const full = report(madeUpYear(2026))
  for (const part of [
    'families',
    'mainModel',
    'handoffs',
    'promptsPerDay',
    'hours',
    'peak',
    'longestThread',
    'away',
    'workday',
    'spend',
  ] as const)
    assert.ok(full[part], part)
  assert.equal(full.unit, 'month')
  assert.equal(full.longestThread?.threadId, 'made-up-long')
  assert.equal(full.longestThread?.prompts, 171)
  assert.equal(full.peak?.spans.length, full.peakAgents)
  assert.equal(
    full.daily.reduce((sum, { prompts }) => sum + prompts, 0),
    full.prompts,
  )
  assert.equal(
    full.hours?.prompts.reduce((sum, count) => sum + count, 0),
    full.prompts,
  )
})

test('a model without a public name is not passed over for the main model', () => {
  const days = (count: number, from: number, model: string) =>
    Array.from({ length: count }, (_, n) => day(`${model}-${n}`, MONDAY + (from + n) * DAY, 3, model))
  const named = [...days(6, 10, 'claude-opus-5-6'), ...days(5, 20, 'gpt-6-astra')]
  assert.equal(report([...days(8, 0, 'a-secret-model'), ...named]).mainModel, undefined)
  assert.deepEqual(
    report([...days(4, 0, 'a-secret-model'), ...named]).mainModel?.ranking.map((entry) => [
      entry.model.name,
      entry.days,
    ]),
    [
      ['Opus 5.6', 6],
      ['GPT-6 Astra', 5],
    ],
  )
})

test('the money adds up', () => {
  const { spend } = report([day('a', MONDAY, 20, 'gpt-6-astra', 2), day('b', MONDAY, 20, 'claude-secret-9', 1)])
  assert.equal(spend?.totalUsd, 60)
  assert.deepEqual(spend?.models, [{ model: { name: 'GPT-6 Astra', family: 'gpt' }, usd: 40 }])
  assert.equal(spend?.restUsd, 20)
  assert.deepEqual(spend?.peakDay, { day: '2026-05-04', usd: 60 })
})

test('a late night belongs to the evening before, on the person’s clock', () => {
  const night = at('2026-05-05T00:30:00Z')
  assert.deepEqual(report([day('a', night, 1)]).daily, [{ day: '2026-05-04', prompts: 1 }])
  assert.deepEqual(report([day('a', night, 1)], 'Asia/Tokyo').daily, [{ day: '2026-05-05', prompts: 1 }])
  assert.deepEqual(report([day('a', at('2026-01-01T02:00:00Z'), 1)]).daily, [{ day: '2026-01-01', prompts: 1 }])
})

test('a paste that arrives as many messages is one prompt', () => {
  const pasted = Array.from({ length: 5 }, (_, n) => typed(MONDAY + n * 500))
  assert.equal(report([chat('a', [...pasted, answered(MONDAY + MINUTE)])]).prompts, 1)
})

test('the break in which agents worked most', () => {
  const evening = at('2026-05-04T21:00:00Z')
  const nights = Array.from({ length: 4 }, (_, n) =>
    chat(`night-${n}`, [typed(evening + n * MINUTE), answered(evening + 2.9 * HOUR)]),
  )
  const { away } = report([...nights, day('b', evening + 9 * HOUR, 20)])
  assert.equal(away?.startedAt, evening + 3 * MINUTE)
  assert.equal(away?.endedAt, evening + 9 * HOUR)
  assert.equal(away?.spans.length, 4)
  assert.ok(away && away.agentHours > 11 && away.agentHours < 12)
})

test('the title comes from what stands out most', () => {
  const quiet = Array.from({ length: 12 }, (_, n) => day(`d${n}`, MONDAY + n * DAY, 5))
  assert.equal(report(quiet).title, 'regular')
  const early = Array.from({ length: 12 }, (_, n) => day(`d${n}`, MONDAY + n * DAY - 4 * HOUR, 5))
  assert.equal(report(early).title, 'openingShift')
  const late = Array.from({ length: 12 }, (_, n) => day(`d${n}`, MONDAY + n * DAY + 15 * HOUR, 5))
  assert.equal(report(late).title, 'nightShift')
  const crowd = Array.from({ length: 14 }, (_, n) => day(`d${n}`, MONDAY + n, 5))
  assert.equal(report(crowd).title, 'airTrafficController')
  const three = ['gpt-6-astra', 'claude-opus-5-6', 'gemini-3.8-flash']
  const free = Array.from({ length: 12 }, (_, n) => day(`d${n}`, MONDAY + n * DAY, 5, three[n % 3]))
  assert.equal(report(free).title, 'freeAgent')
})

test('every other title has its own way to earn it', () => {
  const calm = Array.from({ length: 12 }, (_, n) => day(`d${n}`, MONDAY + n * DAY, 5))
  const sprint = report([
    ...calm,
    day('sprint', MONDAY + 21 * DAY, 13),
    ...Array.from({ length: 9 }, (_, n) => day(`s${n}`, MONDAY + 21 * DAY + n * 1_000, 13)),
  ])
  assert.deepEqual([sprint.title, sprint.titleValue], ['speedrunner', 130])

  const weekend = report(Array.from({ length: 8 }, (_, n) => day(`w${n}`, MONDAY + (5 + n * 7) * DAY, 8)))
  assert.deepEqual([weekend.title, weekend.titleValue], ['weekendWarrior', 1])

  const boss = report(
    Array.from({ length: 80 }, (_, n) =>
      chat(`l${n}`, [typed(MONDAY + n * DAY), answered(MONDAY + n * DAY + 90 * MINUTE)]),
    ),
  )
  assert.deepEqual([boss.title, boss.titleValue], ['absenteeBoss', 90])

  const children = Array.from({ length: 50 }, (_, n) => {
    const start = MONDAY + (n % 10) * DAY + 2 * HOUR + n * MINUTE
    return chat(`c${n}`, [sent(start), answered(start + 20_000)], { metadata: { parent_session_id: 'd0' } })
  })
  const manager = report([...calm, ...children])
  assert.deepEqual([manager.title, manager.titleValue], ['middleManager', 50])
})

test('costs belong to the person’s days, also at the edges of the year', () => {
  const paid = [
    chat('first', [typed(at('2025-12-31T23:20:00Z')), answered(at('2025-12-31T23:30:00Z'), 'gpt-6-astra', 30)]),
    day('a', MONDAY, 20, 'gpt-6-astra', 1),
  ]
  assert.deepEqual(
    [report(paid, 'Europe/Zurich').spend?.since, report(paid, 'Europe/Zurich').spend?.peakDay],
    ['2026-01-01', { day: '2026-01-01', usd: 30 }],
  )
  const late = [
    day('a', MONDAY, 20, 'gpt-6-astra', 1),
    chat('last', [typed(at('2027-01-01T05:00:00Z')), answered(at('2027-01-01T06:00:00Z'), 'gpt-6-astra', 30)]),
  ]
  assert.equal(report(late, 'America/Los_Angeles').spend?.until, '2026-12-31')
})

test('the day with the most work, cut where the person’s day ends', () => {
  // Zurich's clocks went forward in this night, so 6 AM is an hour earlier than the day before.
  const start = at('2026-03-29T03:00:00Z')
  const crowd = Array.from({ length: 20 }, (_, n) => chat(`c${n}`, [typed(start), answered(start + 2.5 * HOUR)]))
  const { workday } = report(crowd, 'Europe/Zurich')
  assert.equal(workday?.day, '2026-03-29')
  assert.equal(workday?.agentHours, 30)
  assert.equal(workday?.threads.length, 20)
})

test('January 1 is one day, with the night before it', () => {
  const start = at('2026-01-01T00:00:00Z')
  const early = Array.from({ length: 10 }, (_, n) => chat(`e${n}`, [typed(start), answered(start + 3 * HOUR)]))
  const late = Array.from({ length: 10 }, (_, n) =>
    chat(`l${n}`, [typed(start + 27 * HOUR), answered(start + 30 * HOUR)]),
  )
  const { workday } = report([...early, ...late])
  assert.deepEqual([workday?.day, workday?.agentHours], ['2026-01-01', 60])
})

test('a day starts on the minute, also where clocks are not a quarter of an hour apart', () => {
  const { daily } = report(
    [
      chat('a', [
        typed(at('2026-05-04T05:58:00Z')),
        answered(at('2026-05-04T05:58:30Z')),
        typed(at('2026-05-04T05:59:00Z')),
      ]),
    ],
    '+00:01',
  )
  assert.deepEqual(daily, [
    { day: '2026-05-03', prompts: 1 },
    { day: '2026-05-04', prompts: 1 },
  ])
})

test('prompts after the last known price are not held against the money', () => {
  const paid = day('paid', MONDAY, 20, 'claude-opus-5-6', 1)
  const unpaid = day('unpaid', MONDAY + 30 * DAY, 40, 'gpt-6-astra')
  assert.equal(report([paid, unpaid]).spend?.contrast, undefined)
})

test('a long stretch cut at New Year is an agent at work, and no hours of work', () => {
  const start = at('2026-12-31T23:00:00Z')
  const crowd = Array.from({ length: 30 }, (_, n) =>
    chat(`c${n}`, [typed(start), answered(start + 30 * MINUTE), answered(start + 4 * HOUR)]),
  )
  const { peakAgents, workday } = report([...crowd, day('a', MONDAY, 20)])
  assert.deepEqual([peakAgents, workday], [30, undefined])
})
