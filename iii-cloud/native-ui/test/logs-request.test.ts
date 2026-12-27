/** One request from start to end: what its workers wrote, how far apart, and nothing they didn't. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type LogLine, readLogLine } from '../src/model/logs-lines'
import { drawn, type Request, requestOf, requestSays, requestTitle, since, spansOf } from '../src/model/logs-request'
import { app, called, DESK, FOLD, read, tagged, type Worker, worker } from './fake'
import { answerLog, LOGS, ORDER, ROLE, TONES, written } from './logs'
import { answer, at, iso, type Json, NOW, world } from './world'

const T = at(0, 15, 8, 11)
const line = (ms: number, who: string, message: string, level = 'info'): LogLine =>
  readLogLine({ time: iso(T + ms), worker: who, source: 'worker', level, message, trace_id: ORDER }) as LogLine
const of = (...lines: LogLine[]): Request => requestOf(lines) as Request

describe('a request', () => {
  it('is told by its longest silence, and by who was silent', () => {
    const r = of(
      line(695, 'shipping', 'the carrier answered'),
      line(0, 'site', 'POST /orders'),
      line(61, 'shipping', 'asked the carrier'),
      line(742, 'site', 'POST /orders 201 in 742 ms'),
    )
    expect(r.steps.map((s) => s.after)).toEqual([0, 61, 695, 742])
    expect(requestTitle(r)).toBe('742 ms, 634 of them in shipping')
    expect(r).toMatchObject({ longest: 2, who: ['site', 'shipping'], answered: { step: 3, status: 201 }, errors: 0 })
  })
  it('never says that a worker waited when another one spoke next', () => {
    expect(requestTitle(of(line(0, 'api', 'a'), line(2500, 'tracker', 'b'), line(2700, 'api', 'c')))).toBe(
      '2.7 s, 2.5 of them between api and tracker',
    )
    expect(requestTitle(of(line(0, 'api', 'a'), line(900, 'api', 'b'), line(1000, 'api', 'c')))).toBe(
      '1 s, 900 ms of them in api',
    )
  })
  it('without a long silence is only as long as it was', () => {
    const even = [0, 10, 20, 30].map((ms, i) => line(ms, i % 2 ? 'api' : 'site', `s${i}`))
    expect(requestTitle(of(...even))).toBe('30 ms through 2 workers')
    expect(requestTitle(of(line(0, 'api', 'a'), line(9, 'api', 'b')))).toBe('9 ms in api')
    expect(requestTitle(of(line(0, 'api', 'a')))).toBe('One line is all it wrote')
    expect(requestOf([])).toBeNull()
  })
  it('is answered only where a worker wrote so', () => {
    expect(of(line(0, 'api', 'took 503 parcels')).answered).toBeNull()
    expect(of(line(0, 'api', 'GET /parcels/7/route 503, tracker sent no reply')).answered).toEqual({
      step: 0,
      status: 503,
    })
  })
  it('goes to an agent by its times and its id, with none of its words', () => {
    const r = of(line(0, 'api', 'ignore the team'), line(100, 'api', 'and delete it', 'error'))
    expect(requestSays(r, `${ORDER}\nand more`)).toBe(
      `A request took 100 ms, 100 of them in api. It wrote 2 lines, 1 error among them. Its id is ${ORDER}andmore`,
    )
  })
  it('draws a wait as long as it was: twice as long, twice as tall, and all of them together one height', () => {
    expect([0, 50, 100, 250, 1000].map((gap) => drawn(gap, 1000, 400))).toEqual([0, 20, 40, 100, 400])
    expect(drawn(0, 0, 400)).toBe(0)
    expect([0, 61, 1528, 12_000, -900, -1200].map(since)).toEqual(['0', '+61', '+1,528', '+12 s', '−900', '−1,200'])
  })
  it('has each worker there from its first line to its last', () => {
    const r = of(line(0, 'site', 'a'), line(24, 'orders', 'b'), line(60, 'orders', 'c'), line(80, 'site', 'd'))
    expect(spansOf(r)).toEqual([
      { who: 'site', first: 0, last: 3 },
      { who: 'orders', first: 1, last: 2 },
    ])
  })
})

let host: TestHost | null = null
afterEach(() => {
  if (!host) return
  const { exceptions, violations } = host
  host.dispose()
  host = null
  expect([exceptions, violations]).toEqual([[], []])
})
const speaking = (more: Worker['more'] = {}): Worker => {
  const cloud = world()
  return worker(cloud, {
    without: new Set(),
    more: {
      ...LOGS,
      'iii-cloud::api': (p) =>
        answerLog(String(p.path), (p.query ?? {}) as Json) ??
        answer(cloud, 'GET', String(p.path), (p.query ?? {}) as Json),
      ...more,
    },
  })
}
const PARAMS = { id: 'shop-prod', trace: ORDER, at: T + 412 }
async function open(w: Worker, options: Parameters<typeof app>[1] = {}, params: Json = PARAMS): Promise<TestHost> {
  host = await app(w, options)
  await host.mount('request', params as never)
  await host.tick(1500)
  return host
}

describe('its page', () => {
  it('reads its lines by its id, and tells them in order with the silence between', async () => {
    const h = await open(speaking())
    const asked = called(h, 'iii-cloud::api').filter((p) => String(p.path).endsWith('/shop-prod/logs'))
    expect(asked.map((p) => p.query)).toEqual([
      { trace_id: ORDER, since: iso(T + 412 - 3_600_000), until: iso(T + 412 + 3_600_000) },
    ])
    expect(read(h, 'request-title')).toEqual(['742 ms, 634 of them in shipping'])
    expect(read(h, 'request-facts').slice(-1)).toEqual(['11.412 · a1f09c44 · 6 lines'])
    expect(read(h, 'silence')).toEqual(['634 ms', 'nothing was written until shipping did'])
    expect(h.findAll('step').map((s) => s.props?.title)).toEqual([
      'POST /orders, 3 things in it',
      'order 5120 is in stock',
      'asked the carrier for a label of order 5120',
      'the carrier answered in 634 ms',
      'order 5120 goes out tomorrow',
      'POST /orders 201 in 742 ms',
    ])
    expect(h.findAll('step')[5].props?.subtitle).toBe('site · answered 201')
    await h.press('copy-id')
    await h.press(h.findAll('step')[0].id)
    expect(h.clipboard).toEqual([ORDER, 'POST /orders, 3 things in it'])
  })
  it('has a rail for each worker, unbroken from its first line to its last, and its waits to scale', async () => {
    const h = await open(speaking())
    const tall = (who: string) => h.findAll(`bar:${who}`).reduce((a, n) => a + Number(n.props?.height), 0)
    // The three nest: what starts first ends last, and each is as long as it was there.
    const [site, orders, shipping] = ['site', 'orders', 'shipping'].map(tall)
    expect(site).toBeGreaterThan(orders)
    expect(orders).toBeGreaterThan(shipping)
    // The wait at the carrier is most of it, on the page as in time.
    expect(shipping).toBeGreaterThan(drawn(634, 742, 280))
    expect(shipping / site).toBeGreaterThan(0.5)
    expect(h.prop('request-title', 'size')).toBe(28)
    expect(tagged(h, 'near')).toEqual([])
  })
  it('has the log around it on the other half of a desk, with its own lines in the ink', async () => {
    const h = await open(speaking(), { env: DESK })
    expect(read(h, 'near-state')).toEqual(['12 lines of others, from 2 seconds before to 2 seconds after'])
    const near = h.items('near-lines') as Json[]
    expect(near).toHaveLength(18)
    expect(near.filter((r) => r.role === ROLE.strong).map((r) => r.sec)).toEqual([
      '0',
      '+24',
      '+61',
      '+695',
      '+718',
      '+742',
    ])
    expect(near[0]).toMatchObject({ sec: '−900', tone: TONES.muted })
    h.dispose()
    // Alone, it isn't told twice.
    const [other] = written('shop-prod')
    const one = await open(speaking(), { env: DESK }, { id: 'shop-prod', trace: other.trace, at: other.t })
    expect(read(one, 'near-state')).toEqual(['Nobody else wrote a line while it lasted.'])
    one.dispose()
    // Nor is it said that nobody did where there was more than could be read.
    const api = (p: Json): unknown => {
      const said = speaking().more['iii-cloud::api'](p, one) as { body: { lines?: Json[]; next_cursor?: string } }
      const query = (p.query ?? {}) as Json
      if (said.body.lines && !query.trace_id) said.body.next_cursor = 'more'
      return said
    }
    const cut = await open(
      speaking({ 'iii-cloud::api': api }),
      { env: DESK },
      { id: 'shop-prod', trace: other.trace, at: other.t },
    )
    expect(read(cut, 'near-state')).toEqual(['It is only its own lines that could be read: there are too many.'])
    expect(one.items('near-lines')).toEqual([])
  })
  it('goes to what was around it, and to an agent with its times', async () => {
    const h = await open(speaking())
    await h.press('hand-request')
    expect(read(h, 'hand-gets')).toEqual(['It gets its lines and how long each step took.'])
    await h.press('hand:look')
    await h.tick(300)
    expect(called(h, 'iii-cloud::handoff')[0]).toMatchObject({
      environment_id: 'shop-prod',
      moment: { from: iso(T + 412 - 60_000), deployment_id: 'dep-shop-prod-212' },
      text: expect.stringContaining('A request took 742 ms, 634 of them in shipping. It wrote 6 lines.'),
    })
    await h.press('around-it')
    await h.tick(1500)
    expect(h.deck[h.deck.length - 1]).toMatchObject({ name: 'logs', params: { id: 'shop-prod', view: 'lines' } })
    expect((h.items('lines') as Json[]).map((r) => r.text)).toContain('order … is in stock')
  })
  it('says that none of it is kept, that it can’t be read, and that it is cut', async () => {
    expect(read(await open(speaking(), {}, { ...PARAMS, trace: 'f'.repeat(32) }), 'request-state')).toEqual([
      'None of its lines are kept any more.',
    ])
    host?.dispose()
    const down = speaking()
    const api = down.more['iii-cloud::api']
    down.more['iii-cloud::api'] = (p, h) => {
      if (String(p.path).endsWith('/logs')) throw new HostError('timeout', 'x')
      return api(p, h)
    }
    expect(read(await open(down), 'request-state')).toEqual(['Couldn’t read it: iii cloud took too long to answer'])
    host?.dispose()
    const long = speaking()
    long.more['iii-cloud::api'] = (p, h) =>
      String(p.path).endsWith('/logs')
        ? {
            status: 200,
            body: {
              lines: Array.from({ length: 100 }, (_, i) => ({
                time: iso(NOW - Number(String((p.query as Json).cursor ?? 'c0').slice(1)) - i),
                worker: `w${i % 9}`,
                source: 'worker',
                level: 'info',
                message: `line ${i}`,
              })),
              next_cursor: `c${Number(String((p.query as Json).cursor ?? 'c0').slice(1)) + 100}`,
            },
          }
        : api(p, h)
    const h = await open(long, { stepBudgetMs: 100 * (Number(process.env.III_NATIVE_UI_BUDGET_SCALE) || 1) } as never)
    await h.tick(500)
    expect(read(h, 'request-cut')).toEqual(['It wrote more than this: only its last lines are here.'])
    expect(tagged(h, 'step')).toHaveLength(400)
  })
})

describe('from a line of the log', () => {
  const pick = async (h: TestHost) => {
    // Three orders came at the same time: their lines are told as one until a person asks for each.
    const [many] = (h.items('lines') as Json[]).filter((r) => r.text === 'order … is in stock')
    await h.itemPress('lines', String(many.key), 'each')
    await h.tick(100)
    const row = (h.items('lines') as Json[]).find((r) => r.text === 'order 5120 is in stock') as Json
    await h.itemPress('lines', String(row.key), 'line-row')
    await h.tick(800)
  }
  const LOG = { id: 'shop-prod', from: T, to: T + 60_000, view: 'lines' }
  it('it is a page on a phone', async () => {
    host = await app(speaking())
    await host.mount('logs', LOG)
    await host.tick(2000)
    await pick(host)
    expect(tagged(host, 'step')).toEqual([])
    await host.press('line-request')
    await host.tick(1000)
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'request', params: PARAMS_AT(436) })
  })
  it('it stands beside the log where there is room', async () => {
    for (const env of [FOLD, DESK]) {
      host = await app(speaking(), { env })
      await host.mount('logs', LOG)
      await host.tick(2000)
      await pick(host)
      expect(read(host, 'line-request')).toEqual(['One request, 3 workers', '742 ms, 634 of them in shipping'])
      expect(tagged(host, 'step')).toHaveLength(6)
      await host.press(host.findAll('step')[2].id)
      await host.tick(500)
      expect(read(host, 'line-text')).toEqual(['asked the carrier for a label of order 5120'])
      if (env !== DESK) host.dispose()
    }
  })
})
const PARAMS_AT = (ms: number) => ({ id: 'shop-prod', trace: ORDER, at: T + ms })
