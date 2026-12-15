// The Overview's Health strip and chart (canvas b03 + the cloud's second strip): the numbers from the router's
// counters, red only past 1 % of a bucket, and one line (never an empty box) when there is no traffic or no answer.
import { describe, expect, it } from 'vitest'
import { apiPath } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/overview'
import { busiest, compact, erroring, latencyBound, share, totalsOf } from '../OverviewPanels'
import type { EnvTraffic, MachineUsage, TrafficBucket } from '../types'
import { board, btn, click, cloudAnswers, el, flush, usePage } from './util'

usePage()
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

const bucket = (over: Partial<TrafficBucket> = {}): TrafficBucket => ({
  start: new Date(Date.now() - 60_000).toISOString(),
  requests: 100,
  errors: 0,
  timed: 100,
  under_100ms: 60,
  under_300ms: 90,
  under_1200ms: 99,
  under_5s: 100,
  ...over,
})
const traffic = (buckets: TrafficBucket[]): EnvTraffic => ({
  period: '24h',
  step_seconds: 900,
  since: new Date(Date.now() - 86_400_000).toISOString(),
  as_of: new Date().toISOString(),
  buckets,
})
const strip = () => el.querySelector('section[aria-label="Health"]')
const cells = () => [...(strip()?.querySelectorAll('.cl-kpi') ?? [])].map((c) => c.textContent ?? '')

describe('the numbers', () => {
  it('compact, share and the latency bands', () => {
    expect([compact(999), compact(1234), compact(25_000), compact(3_400_000)]).toEqual(['999', '1.2K', '25K', '3.4M'])
    expect([share(0, 0), share(0, 50), share(3, 1200), share(5, 100), share(1, 100000)]).toEqual([
      '0%',
      '0%',
      '0.25%',
      '5%',
      '0.01%',
    ])
    const t = totalsOf([bucket(), bucket({ under_100ms: 40, under_300ms: 80, under_1200ms: 92 })])
    expect(latencyBound(t, 0.5)).toEqual({ ms: 100, over: false })
    expect(latencyBound(t, 0.95)).toEqual({ ms: 1200, over: false })
    expect(
      latencyBound(totalsOf([bucket({ under_100ms: 10, under_300ms: 20, under_1200ms: 50, under_5s: 80 })]), 0.95),
    ).toEqual({ ms: 5000, over: true })
    expect(latencyBound(totalsOf([bucket({ timed: 0 })]), 0.95)).toBeNull()
  })

  it('a bucket is red only past 1 % of its requests', () => {
    expect(erroring({ requests: 100, errors: 1 })).toBe(false)
    expect(erroring({ requests: 100, errors: 2 })).toBe(true)
    expect(erroring({ requests: 0, errors: 0 })).toBe(false)
  })

  it('the busiest replica is the highest of the groups latest readings of the last 15 minutes', () => {
    const at = new Date().toISOString()
    const point = (cpu: number, memory: number | null, when = at) => ({
      at: when,
      cpu_millicores: cpu,
      replica_cpu_millicores: cpu,
      replica_memory_bytes: memory,
      replicas: 1,
    })
    const u: MachineUsage = {
      step_seconds: 300,
      since: at,
      groups: [
        { name: 'web', points: [point(500, 1, at), point(120, 300_000_000)] },
        { name: 'jobs', points: [point(300, null)] },
        { name: 'old', points: [point(900, 1, new Date(Date.now() - 3_600_000).toISOString())] },
      ],
    }
    expect(busiest(u)).toEqual({ group: 'jobs', cpu: 300, memory: null })
    expect(busiest({ ...u, groups: [] })).toBeNull()
  })
})

describe('Health on the Overview', () => {
  const page = boards['env-page']
  const open = async (extra: Record<string, unknown>) => {
    const h = await board('env-page', {}, cloudAnswers({ ...page.cloud, ...extra }))
    await settle()
    return h
  }

  it('says in each cell that iii cloud did not answer, with one line and Try again in the chart panel', async () => {
    await open({})
    expect(cells().every((c) => c.includes('—'))).toBe(true)
    expect(cells()[0]).toContain('iii cloud did not answer')
    expect(strip()?.querySelector('[aria-label="Requests at the router"]')?.textContent).toContain('Try again')
    expect(strip()?.querySelector('.cl-ov-bars')).toBeNull()
  })

  it('no traffic: the cells say so, and the chart is one line', async () => {
    await open({ [apiPath('/traffic?period=24h', DEV.id)]: traffic([bucket({ requests: 0, timed: 0 })]) })
    expect(cells()[0]).toContain('No requests in the last 24 hours')
    expect(cells()[1]).toContain('No requests to count')
    expect(strip()?.querySelector('[aria-label="Requests at the router"]')?.textContent).toContain(
      'No requests reached the router in the last 24 hours.',
    )
  })

  it('traffic: the totals, a bar a bucket with only the erroring ones red, and the Table view', async () => {
    await open({
      [apiPath('/traffic?period=24h', DEV.id)]: traffic([
        bucket({ requests: 1000, errors: 5 }),
        bucket({ requests: 1000, errors: 30 }),
        bucket({ requests: 200, errors: 0 }),
      ]),
    })
    expect(cells()[0]).toContain('2.2K')
    expect(cells()[1]).toContain('1.6%')
    expect(cells()[1]).toContain('35 requests')
    expect(cells()[2]).toContain('< 1200')
    const bars = [...(strip()?.querySelectorAll('.cl-ov-bar') ?? [])]
    expect(bars.map((b) => b.getAttribute('data-tone'))).toEqual([null, 'alert', null])
    await click(btn('Table'))
    expect(strip()?.querySelectorAll('tbody tr')).toHaveLength(3)
    // 1 hour reads the 1h window.
    const h = await open({})
    await click(btn('1h'))
    await settle()
    expect(
      h.calls.some(
        (c) =>
          String(c.payload?.path).endsWith('/traffic') && (c.payload?.query as { period?: string })?.period === '1h',
      ),
    ).toBe(true)
    expect(strip()?.textContent).toContain('last hour')
  })
})
