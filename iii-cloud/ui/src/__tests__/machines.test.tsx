// The Machines tab: thresholds, the page, each change asked first and its write path, the route and the tab.
import { describe, expect, it } from 'vitest'
import { apiPath } from '../fixtures/base'
import { cloudData, health, machines, usage } from '../fixtures/cloud-data'
import { boards, DEV } from '../fixtures/manage'
import { downsample, groupState, NEAR, near, restartGroupAsk, restartsIn24h, SIZE_LIMITS, usageOf } from '../Machines'
import { routeFromContext } from '../route'
import type { EnvHealth, EnvMachines, MachineUsage } from '../types'
import { board, btn, click, cloudAnswers, el, flush, tab, text, usePage, where } from './util'

usePage()
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

const at = (p: string) => apiPath(p, DEV.id)
const reads = (over: Record<string, unknown> = {}) => ({
  ...boards['manage-home'].cloud,
  ...cloudData(DEV.id),
  ...over,
})
const accepted = { status: 202, body: {} }
/** Opens the Machines tab of dev; `over` replaces reads; writes are answered 202 and collected. */
async function open(
  over: Record<string, unknown> = {},
  write: (p: Record<string, unknown>) => unknown = () => accepted,
) {
  const all = reads(over)
  for (const k of Object.keys(all)) if (all[k] === undefined) delete all[k]
  const map = cloudAnswers(all)
  const h = await board(
    'manage-home',
    { panelContext: { id: 1, pageId: 'iii-cloud', context: { at: 'machines', env: DEV.id } } },
    { ...map, 'iii-cloud::api::write': write },
  )
  await settle()
  return h
}
const writes = (h: Awaited<ReturnType<typeof open>>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => [c.payload?.method, c.payload?.path])
const confirm = () => click(el.querySelector('[role=alertdialog] button'))
const dialog = () => el.querySelector('[role=alertdialog]')?.textContent ?? ''

describe('the thresholds', () => {
  it('amber from 90 % of the size, never before', () => {
    expect(NEAR).toBe(0.9)
    expect(near(0.89)).toBe(false)
    expect(near(0.9)).toBe(true)
    expect(near(null)).toBe(false)
    const p = (cpu: number, mem: number) => [
      { at: 't', cpu_millicores: cpu, replica_cpu_millicores: cpu, replica_memory_bytes: mem, replicas: 1 },
    ]
    const u = usageOf(p(450, 0.9 * SIZE_LIMITS['0.5x'].memory), '0.5x')
    expect(u.cpu?.share).toBeCloseTo(0.9)
    expect(near(u.cpu?.share ?? null)).toBe(true)
    expect(usageOf(p(100, 1), '0.5x').cpu?.share).toBeCloseTo(0.2)
    expect(usageOf([], '1x').cpu).toBeNull()
  })

  it('red is only a crash loop; a worker not ready is amber; no report is idle', () => {
    const g = machines.groups[0]
    const h = (workers: EnvHealth['workers']): EnvHealth => ({ ...health, workers })
    const w = (over: object) => ({ group: 'app', worker: 'queue', ready: true, restarts: 0, crashloop: false, ...over })
    expect(groupState(g, h([w({})]), false).tone).toBe('ok')
    expect(groupState(g, h([w({ ready: false, restarts: 9 })]), false).tone).toBe('warn')
    expect(groupState(g, h([w({ crashloop: true, ready: false })]), false)).toMatchObject({
      tone: 'alert',
      label: 'Crash loop',
    })
    expect(groupState(g, h([]), false)).toMatchObject({ tone: 'idle', label: 'Not reported' })
    expect(groupState(g, null, true).label).toBe('Stopped')
  })

  it('the sparkline keeps the spikes; restarts count the last day only', () => {
    expect(downsample([1, 9, 1, 1], 2)).toEqual([9, 1])
    expect(downsample([1, 2], 5)).toEqual([1, 2])
    const ev = (ago: number, type: 'restart' | 'scale') => ({
      at: new Date(1e12 - ago).toISOString(),
      type,
      detail: '',
    })
    expect(restartsIn24h({ ...health, events: [ev(1000, 'restart'), ev(2e8, 'restart'), ev(10, 'scale')] }, 1e12)).toBe(
      1,
    )
  })
})

describe('the tab', () => {
  it("is between Logs and Resources' place, a route a deep link reaches", async () => {
    expect(routeFromContext({ at: 'machines', env: 'e1' })).toEqual({ at: 'machines', env: 'e1' })
    await board('manage-home')
    await settle()
    const labels = [...el.querySelectorAll('.cl-tabs [role=tab], nav [role=tab], nav button')].map((b) => b.textContent)
    const names = ['Logs', 'Machines', 'Resources']
    const idx = names.map((n) => labels.findIndex((l) => l?.startsWith(n)))
    expect(idx[0]).toBeGreaterThanOrEqual(0)
    expect(idx[1]).toBe(idx[0] + 1)
    expect(idx[2]).toBe(idx[1] + 1)
    await click(tab('Machines'))
    expect(where()).toBe('Home / registry · dev / Machines')
  })
})

describe('the page', () => {
  it('has the engine, the KPIs, each group with its meters, and the scale events', async () => {
    await open()
    expect(text()).toContain('Machines')
    expect(text()).toContain(`iii ${machines.engine.version}`)
    const kpis = el.querySelector('.cl-kpis')?.textContent ?? ''
    expect(kpis).toContain('Groups')
    expect(kpis).toContain('Replicas running')
    expect(kpis).toContain('Busiest CPU')
    expect(kpis).toContain('Busiest memory')
    expect(kpis).toContain('Restarts · 24h')
    const table = el.querySelector('ul[aria-label="Machine groups"]')
    expect(table?.textContent).toContain('worker-release-control')
    expect(table?.querySelector('[role=img][aria-label^="app memory"]')).not.toBeNull()
    expect(el.querySelector('section[aria-label="Scale events"]')?.textContent).toContain('1 → 0 replicas')
    // Sizes are the customer's: a link, never a control.
    const link = [...el.querySelectorAll('a')].find((a) => a.textContent?.startsWith('Change size in iii cloud'))
    expect(link?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry/dev/machines')
    expect(el.querySelector('.cl-mch select, .cl-mch input')).toBeNull()
  })

  it('a group near its memory limit is amber in its meter and the KPI; it is not red', async () => {
    const hot: MachineUsage = {
      ...usage,
      groups: [
        {
          name: 'app',
          points: [
            {
              at: usage.since,
              cpu_millicores: 10,
              replica_cpu_millicores: 10,
              replica_memory_bytes: 0.95 * 2 ** 30,
              replicas: 1,
            },
          ],
        },
      ],
    }
    await open({
      [at('/machines/usage')]: hot,
      [at('/health')]: {
        ...health,
        workers: health.workers.map((w) => ({ ...w, crashloop: false, ready: true })),
        events: [],
      },
    })
    expect(
      el.querySelector('[role=img][aria-label^="app memory"]')?.closest('.cl-mch-meter')?.hasAttribute('data-near'),
    ).toBe(true)
    expect(
      el.querySelector('[role=img][aria-label^="app CPU"]')?.closest('.cl-mch-meter')?.hasAttribute('data-near'),
    ).toBe(false)
    expect(el.querySelector('.cl-kpi:nth-child(4) .cl-dot')?.getAttribute('data-tone')).toBe('warn')
    expect(el.querySelector('.cl-mch-group .cl-dot')?.getAttribute('data-tone')).toBe('ok')
  })

  it('a crash loop is red, in the group and in the restarts KPI', async () => {
    await open()
    expect(el.querySelector('.cl-mch-group .cl-dot')?.getAttribute('data-tone')).toBe('alert')
    expect(text()).toContain('queue in a crash loop')
    expect(el.querySelector('.cl-kpi:nth-child(5) .cl-dot')?.getAttribute('data-tone')).toBe('alert')
  })

  it("a row's peek has its workers and scale events, and a way to restart the group", async () => {
    await open()
    expect(btn('Restart app')).toBeFalsy()
    await click(el.querySelector('button[aria-label="Show app"]'))
    expect(el.querySelector('.cl-peek')?.textContent).toContain('queue')
    expect(btn('Restart app')).toBeTruthy()
    // The platform's own pod has nothing to restart.
    await click(el.querySelector('button[aria-label="Show iii"]'))
    expect(btn('Restart iii')).toBeFalsy()
  })

  it('stopped: the page says so, Start is the one action', async () => {
    await open({
      [at('/machines')]: { ...machines, status: 'stopped', engine: { ...machines.engine, status: 'stopped' } },
    })
    expect(text()).toContain('dev is stopped')
    expect(btn('Restart the engine')).toBeFalsy()
    expect(btn('Start dev')).toBeTruthy()
    expect(el.querySelector('.cl-kpis')).toBeNull()
  })

  it('no machines yet, and iii cloud not answering, each have their words', async () => {
    const none: EnvMachines = { ...machines, groups: [], current_deployment_id: null }
    await open({ [at('/machines')]: none })
    expect(text()).toContain('Nothing runs yet')
    await open({ [at('/machines')]: undefined })
    expect(text()).toContain("iii cloud didn't answer")
    expect(btn('Try again')).toBeTruthy()
  })
})

describe('the changes, asked first', () => {
  it('Restart the engine says what happens, writes nothing until confirmed, then POSTs once', async () => {
    const h = await open()
    await click(btn('Restart the engine'))
    expect(dialog()).toContain('Restart the engine on dev?')
    expect(dialog()).toContain('Calls fail for a few seconds')
    expect(writes(h)).toEqual([])
    await confirm()
    await settle()
    expect(writes(h)).toEqual([['POST', at('/machines/engine/restart')]])
  })

  it('Cancel writes nothing', async () => {
    const h = await open()
    await click(btn('Restart the engine'))
    await click(btn('Cancel'))
    expect(writes(h)).toEqual([])
  })

  it('Restart a group names every worker that restarts with it', async () => {
    const h = await open()
    await click(el.querySelector('button[aria-label="Show app"]'))
    await click(btn('Restart app'))
    expect(dialog()).toContain('Restart app on dev?')
    expect(dialog()).toContain('worker-release-control and queue restart together')
    await confirm()
    await settle()
    expect(writes(h)).toEqual([['POST', at('/machines/groups/app/restart')]])
    expect(restartGroupAsk('dev', 'a', ['w'], async () => undefined).description).toContain('w restarts and reads')
  })

  it('Stop says nothing answers until it starts again, and the data stays', async () => {
    const h = await open()
    await click(btn('Stop dev'))
    expect(dialog()).toContain('nothing answers until you start it again')
    expect(dialog()).toContain('resources and data stay')
    await confirm()
    await settle()
    expect(writes(h)).toEqual([['POST', at('/machines/stop')]])
  })

  it('Start asks first and POSTs /machines/start', async () => {
    const h = await open({
      [at('/machines')]: { ...machines, status: 'stopped', engine: { ...machines.engine, status: 'stopped' } },
    })
    await click(btn('Start dev'))
    expect(dialog()).toContain('Start dev?')
    await confirm()
    await settle()
    expect(writes(h)).toEqual([['POST', at('/machines/start')]])
  })

  it('a refusal stays in the dialog and the page reads again only after a success', async () => {
    const h = await open({}, () => ({
      status: 403,
      body: { code: 'FORBIDDEN', message: 'Production needs an Owner or Admin.' },
    }))
    await click(btn('Stop dev'))
    await confirm()
    await settle()
    expect(el.querySelector('[role=alertdialog]')).not.toBeNull()
    expect(dialog()).toContain('Owner or Admin')
    expect(writes(h)).toHaveLength(1)
  })
})

describe('a retry after a timeout', () => {
  const keys = (h: Awaited<ReturnType<typeof open>>) =>
    h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload?.idempotency_key)

  it("keeps the ask's key, so the engine restarts once", async () => {
    let n = 0
    const h = await open({}, () => {
      if (++n === 1) throw new Error('timeout')
      return accepted
    })
    await click(btn('Restart the engine'))
    await confirm()
    await settle()
    await confirm()
    await settle()
    const sent = keys(h)
    expect(sent).toHaveLength(2)
    expect(sent[0]).toBeTruthy()
    expect(sent[0]).toBe(sent[1])
  })

  it('a new opening of the dialog is a new ask', async () => {
    const h = await open()
    for (let i = 0; i < 2; i++) {
      await click(btn('Restart the engine'))
      await confirm()
      await settle()
    }
    const sent = keys(h)
    expect(sent[0]).not.toBe(sent[1])
  })
})
