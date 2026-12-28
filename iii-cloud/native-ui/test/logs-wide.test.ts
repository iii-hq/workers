/** With room to spare: a column for each voice on a desk, and two versions at the same age on a fold. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, read, tagged, type Worker, worker } from './fake'
import { answerLog, answerSaid, LIVE, LOGS, ROLE, TONES } from './logs'
import { answer, type Json, MINUTE, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const FATAL = 'FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory'
const speaking = (more: Worker['more'] = {}, cloud = world()): Worker =>
  worker(cloud, {
    without: new Set(),
    more: {
      ...LOGS,
      'iii-cloud::logs::follow': (p) => ({ follow_id: p.follow_id }),
      'iii-cloud::logs::unfollow': () => ({ closed: true }),
      'iii-cloud::api': (p) =>
        answerLog(String(p.path), (p.query ?? {}) as Json) ??
        answer(cloud, 'GET', String(p.path), (p.query ?? {}) as Json),
      ...more,
    },
  })
async function open(w: Worker, env: Json, id = 'cour-prod', options: Json = {}) {
  host = await app(w, { env, ...options } as never)
  await host.mount('logs', { id })
  await host.tick(1000)
  await host.select('view', 2)
  await host.tick(2500)
}
const asked = (rest = ''): Json[] =>
  called(host, 'iii-cloud::api')
    .filter((p) => String(p.path).endsWith(`/environments/cour-prod/logs${rest}`))
    .map((p) => p.query as Json)

describe('side by side', () => {
  const rows = (): Json[] => host.items('lines') as Json[]
  /** What is routine, in its column: a bar and how many. */
  const USUAL = /^▂+ \d+$/
  it('has a column for each voice, with how often it spoke, and reads the causes across', async () => {
    await open(speaking(), DESK)
    expect(host.prop('view', 'options')).toEqual(['In short', 'Every line', 'Side by side'])
    expect(read(host, 'lanes').filter((_, i) => i % 2 === 0)).toEqual(['api', 'notify', 'tracker', 'iii'])
    // The columns have the whole width until a line is picked.
    expect(tagged(host, 'panel')).toEqual([])
    await host.press('trouble-before')
    await host.tick(1500)
    const i = rows().findIndex((r) => String(r.t2) === FATAL)
    expect(i).toBeGreaterThan(-1)
    // The biggest of them, with its silence right under it, in its own column.
    expect(rows()[i]).toMatchObject({ r2: ROLE.title, r3: ROLE.small })
    const quiet = rows().find((r) => String(r.t2).startsWith('tracker said nothing for'))
    expect(quiet).toMatchObject({ r2: ROLE.strong, m2: TONES.secondary })
    // What iii says of it stands on the same row, and what the api says right under or beside it.
    expect(rows()[i]).toMatchObject({ t3: 'tracker left, exit code 134, out of memory. Starting it again' })
    expect(String(rows()[i].t0) + String(rows()[i + 1].t0)).toMatch(/503, tracker sent no reply {2}×\d+/)
    await host.itemPress('lines', String(rows()[i].key), 'lane-2')
    await host.tick(500)
    expect(read(host, 'line-text')).toEqual([FATAL])
    expect(tagged(host, 'panel')).toHaveLength(1)
    expect(host.prop('live', 'keys')).toBe('l')
  })
  it('opens what is routine where it stands', async () => {
    await open(speaking(), DESK)
    const usual = rows().find((r) => USUAL.test(String(r.t0))) as Json
    const before = rows().length
    await host.itemPress('lines', String(usual.key), 'lane-0')
    await host.tick(200)
    expect(rows().length).toBeGreaterThan(before)
  })
  it('has no more columns than fit, says how many voices are left, and reads one alone', async () => {
    const cloud = world()
    await open(
      speaking({
        'iii-cloud::api': (p) => {
          const said =
            answerLog(String(p.path), (p.query ?? {}) as Json) ??
            answer(cloud, 'GET', String(p.path), (p.query ?? {}) as Json)
          if (!String(p.path).endsWith('/facets')) return said
          const body = (said as { body: { workers: { values: Json[] } } }).body
          const values = [...body.workers.values, { value: 'maps', count: 9 }]
          return { ...said, body: { ...body, workers: { ...body.workers, values } } }
        },
      }),
      { ...DESK, width: 1080 },
    )
    expect(read(host, 'lanes').filter((_, i) => i % 2 === 0)).toEqual(['api', 'notify', 'tracker', 'maps'])
    expect(read(host, 'more-voices')).toEqual(['1 more voice below: pick one to read it alone'])
    await host.press('voice:iii')
    await host.tick(1500)
    expect(read(host, 'lanes')[0]).toBe('iii')
    expect(asked().slice(-1)[0]).toMatchObject({ source: 'engine' })
  })
  it('goes back to the lines in a window too narrow for it', async () => {
    await open(speaking(), DESK)
    await host.env(FOLD)
    await host.tick(500)
    expect(host.prop('view', 'options')).toEqual(['In short', 'Every line', 'Two versions'])
    expect(host.prop('view', 'selected')).toBe(1)
  })
})

describe('two versions', () => {
  const leaf = (side: 'new' | 'gone'): string[] =>
    (host.items(`leaf-${side}`) as Json[]).filter((r) => r.kind === 1 || r.kind === 3).map((r) => String(r.text))
  it('stand at the same age, right before this one first went wrong', async () => {
    await open(speaking(), FOLD)
    expect(read(host, 'age')).toEqual(['Both pages 16 minutes after going live'])
    expect(read(host, 'page-gone').slice(0, 2)).toEqual(['#56', 'Show the courier’s photo'])
    expect(read(host, 'page-new').slice(0, 2)).toEqual(['#57', 'Keep the route history in memory'])
    expect(leaf('new').slice(0, 5)).toContain(FATAL)
    expect(leaf('gone').join()).not.toContain('FATAL')
    const pages = asked().filter((q) => q.deployment_id && !q.level && !q.cursor)
    const [mine, before] = ['dep-cour-prod-57', 'dep-cour-prod-56'].map(
      (id) => pages.filter((q) => q.deployment_id === id).slice(-1)[0],
    )
    const age = Date.parse(String(mine.since)) - LIVE
    expect(age).toBeGreaterThan(16 * MINUTE)
    const went = world().deployments['cour-prod'].find((d) => d.number === 56)?.finished_at
    expect(Date.parse(String(before.since)) - age).toBe(Date.parse(String(went)))
    expect(tagged(host, 'back:')).toEqual(['cour-prod'])
  })
  it('go together to another age', async () => {
    await open(speaking(), FOLD)
    const said = () => read(host, 'age')[0]
    const first = said()
    await host.press('age-after')
    await host.tick(1500)
    expect(said()).not.toBe(first)
    await host.select('aged-gone', 0)
    await host.tick(1500)
    expect(said()).toMatch(/^Both pages (as they went live|\d+ (minutes?|seconds?) after going live)$/)
  })
  it('answer for each other: a line on one page, whether the other says it on the other', async () => {
    await open(speaking(), FOLD)
    const key = (side: string, text: RegExp) =>
      String((host.items(`leaf-${side}`) as Json[]).find((r) => text.test(String(r.text)))?.key)
    await host.itemPress('leaf-new', key('new', /^FATAL/), 'line-row')
    await host.tick(500)
    expect(read(host, 'says-it-too')).toEqual(['#56 never says this'])
    expect(tagged(host, 'page-')).toEqual(['new'])
    await host.press('close-answer')
    await host.tick(100)
    expect(tagged(host, 'page-')).toEqual(['gone', 'new'])
    // What is usual is folded: alone on the page it is a line again.
    await host.press('only-mine')
    await host.tick(200)
    await host.itemPress('leaf-gone', key('gone', /^kept the last 20/), 'line-row')
    await host.tick(500)
    expect(read(host, 'says-it-too')).toEqual(['#57 never says this'])
    await host.press('close-answer')
    await host.press('only-mine')
    await host.tick(200)
    await host.itemPress('leaf-gone', key('gone', /^queue near/), 'line-row')
    await host.tick(500)
    expect(read(host, 'says-it-too')).toEqual(['#57 says this too'])
  })
  it('leave only what the other never says, and claim no silence of what was left out', async () => {
    await open(speaking(), FOLD)
    await host.press('only-mine')
    await host.tick(300)
    expect(leaf('gone').length).toBeGreaterThan(0)
    expect(leaf('gone').every((t) => t.startsWith('kept the last 20 positions'))).toBe(true)
    expect(leaf('new').join()).not.toMatch(/queue near|GET \/health/)
    expect((host.items('leaf-new') as Json[]).map((r) => String(r.text)).join()).not.toContain('said nothing')
  })
  it('say nothing of the other where it can’t be told', async () => {
    await open(
      speaking({
        'iii-cloud::logs::said': (p) => {
          const said = answerSaid(p) as { groups: Json[]; compared: Json }
          for (const g of said.groups) g.state = 'unknown'
          said.compared.unknown = 'The log before this version is gone: iii cloud keeps it for 7 days.'
          return said
        },
      }),
      FOLD,
    )
    expect(tagged(host, 'only-mine')).toEqual([])
    const row = (host.items('leaf-new') as Json[]).find((r) => r.kind === 1) as Json
    await host.itemPress('leaf-new', String(row.key), 'line-row')
    await host.tick(500)
    expect(read(host, 'says-it-too')).toEqual(['Whether #56 says it too can’t be told'])
  })
  it('are not offered where only one ever went live', async () => {
    const cloud = world()
    const all = cloud.deployments['cour-prod']
    cloud.deployments['cour-prod'] = all.filter((d) => d.number === 57)
    host = await app(speaking({}, cloud), { env: FOLD })
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(1500)
    expect(host.prop('view', 'options')).toEqual(['In short', 'Every line'])
  })
})

describe('at their largest', () => {
  const budget = 100 * (Number(process.env.III_NATIVE_UI_BUDGET_SCALE) || 1)
  it('take no step longer than a tenth of a second', async () => {
    const api = (p: Json): unknown => {
      const said = speaking().more['iii-cloud::api'](p, host) as { body: { lines?: Json[] } }
      said.body.lines?.forEach((l, i) => {
        l.message = `${'abcdefghij'[i % 10]}${'klmnopqrst'[(i * 3) % 10]} ${'and more of what it had to say '.repeat(16)} ${i}`
        l.level = i % 3 ? 'error' : 'info'
      })
      return said
    }
    await open(speaking({ 'iii-cloud::api': api }), DESK, 'cour-prod', { stepBudgetMs: budget })
    for (let i = 0; i < 5; i++) {
      await host.emit('lines', 'startReached')
      await host.tick(700)
    }
    expect(host.failed).toBeNull()
    host.dispose()
    await open(speaking({ 'iii-cloud::api': api }), FOLD, 'cour-prod', { stepBudgetMs: budget })
    await host.press('age-after')
    await host.tick(2000)
    expect(host.failed).toBeNull()
  })
})
