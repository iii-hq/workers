/** Of every hundred requests, how fast: the counting, and the page. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Bars } from '../src/model/api'
import { bandAt, hourOf, quickOf, speedOf } from '../src/model/speed'
import { app, DESK, FOLD, paths, read, type Worker, worker } from './fake'
import { type Json, world } from './world'

const Q = 15 * 60_000
const bars = (within: number[][], timed: number[], errors = timed.map(() => 0)): Bars => ({
  from: 0,
  every: Q,
  requests: timed,
  errors,
  timed,
  quick: within[1],
  within,
  asOf: 1,
})
describe('of a hundred', () => {
  it('takes the bands from what came back within each', () => {
    const b = bars(
      [
        [10, 0],
        [60, 0],
        [90, 0],
        [98, 0],
      ],
      [100, 0],
    )
    const s = speedOf(b, 0, Q) as NonNullable<ReturnType<typeof speedOf>>
    expect(s.bands).toEqual([10, 50, 30, 8, 2])
    expect(quickOf(s)).toBe(60)
    expect([1, 10, 11, 60, 61, 98, 100].map((n) => bandAt(s, n))).toEqual([0, 0, 1, 1, 2, 3, 4])
    expect(speedOf(b, Q, 2 * Q)).toBe(null)
  })
  it('always makes a hundred, and never hides a single failure', () => {
    const s = speedOf(bars([[1], [2], [3], [3]], [3], [1]), 0, Q)
    expect(s?.bands.reduce((a, n) => a + n, 0)).toBe(100)
    expect(s?.failed).toBe(33)
    expect(speedOf(bars([[900], [950], [999], [1000]], [1000], [1]), 0, Q)?.failed).toBe(1)
  })
  it('says nothing where the bands weren’t read', () => {
    expect(speedOf({ ...bars([[1], [1], [1], [1]], [1]), within: undefined }, 0, Q)).toBe(null)
  })
  it('is of the hour that ends with the moment', () => {
    const b = bars(
      [[], [], [], []],
      Array.from({ length: 96 }, () => 1),
    )
    expect(hourOf(b, null)).toEqual({ from: 92 * Q, to: 96 * Q })
    expect(hourOf(b, 10 * Q + 5)).toEqual({ from: 7 * Q, to: 11 * Q })
    // A day that moved on since the moment was picked.
    expect(hourOf(b, -Q)).toEqual({ from: 92 * Q, to: 96 * Q })
    expect(hourOf(b, 200 * Q)).toEqual({ from: 92 * Q, to: 96 * Q })
  })
})

let host: TestHost
afterEach(() => {
  if (!host) return
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(env = {}, id = 'cour-prod', w: Worker = worker(world())) {
  host = await app(w, { env })
  await host.mount('speed', { id, at: 0 })
  await host.tick(300)
}
describe('the page', () => {
  it('says the hour, the one before it, and what the nth waited', async () => {
    await open()
    expect(read(host, 'speed-title')).toEqual(['55 of 100 within 0.3 s'])
    expect(read(host, 'speed-when').join('')).toMatch(/^The last hour, with #57, [\d,]+ requests$/)
    expect(read(host, 'against')[0]).toBe('With #56, in its last hour, it was 93 of 100')
    expect(read(host, 'waited')).toEqual(['The 75th waited 0.3 to 1.2 s', 'With #56 0.1 to 0.3 s'])
    await host.select('hundred', 9)
    expect(read(host, 'waited')[0]).toBe('The 10th waited up to 0.1 s')
    expect(read(host, 'failures')[0]).toMatch(/^\d of the 100 failed\. The counts don’t say which ones\.$/)
  })
  it('reads the week only to hold it against the day before', async () => {
    await open()
    const weeks = () => paths(host).length
    const before = weeks()
    await host.select('than', 1)
    await host.tick(300)
    expect(weeks()).toBe(before + 1)
    expect(read(host, 'against')).toEqual(['Nothing was timed then'])
  })
  it('is of the hour that is picked, and leads to it and to its log', async () => {
    await open()
    await host.select('requests:failed', 40)
    await host.tick(100)
    expect(read(host, 'speed-title')).toEqual(['93 of 100 within 0.3 s'])
    await host.press('hour-log')
    const { params } = host.deck.at(-1) as unknown as { params: Json }
    expect(Number(params.to) - Number(params.from)).toBe(3_600_000)
  })
  it('stands in two halves where there is room, and says so where nothing is counted', async () => {
    for (const env of [FOLD, DESK]) {
      await open(env)
      expect(host.findAll('hundred')).toHaveLength(1)
      host.dispose()
    }
    await open({}, 'docs-prod')
    expect(host.findAll('speed-uncounted')).toHaveLength(1)
    host.dispose()
    const cloud = world()
    cloud.refused['/traffic'] = { status: 503, code: 'X', message: 'busy' }
    await open({}, 'cour-prod', worker(cloud))
    expect(read(host, 'speed-failed')).toContain('iii cloud has a problem of its own.')
  })
  it('opens from the share of the page of an environment', async () => {
    host = await app(worker(world()))
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(300)
    await host.press('f-quick:open')
    expect(host.deck.at(-1)).toMatchObject({ name: 'speed' })
  })
})
