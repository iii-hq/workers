// Home's Projects tab as iii cloud's page: the KPI strip from the team summary, the filters, the traffic columns, the peek.
import { describe, expect, it } from 'vitest'
import { TEAM } from '../fixtures/base'
import { summary } from '../fixtures/cloud-data'
import { boards } from '../fixtures/start'
import { btn, click, cloudAnswers, ctx, el, flush, homeGroup, homeNames, mount, text, type, usePage } from './util'

usePage()
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const withSummary = { ...boards.home.cloud, [`/teams/${TEAM.id}/projects/summary`]: summary }
const show = async (cloud: Record<string, unknown>) => {
  const h = await mount(boards.home.status, ctx({ at: 'start' }), cloudAnswers(cloud))
  await settle()
  return h
}

describe('Projects page', () => {
  it('the KPI strip has the team summary: requests, 5xx, deployments today, environments, and what needs you', async () => {
    await show(withSummary)
    const kpis = el.querySelector('.cl-kpis')?.textContent ?? ''
    expect(kpis).toContain('Requests · 24h')
    expect(kpis).toContain('5xx · 24h')
    expect(kpis).toContain('Deployments today3')
    expect(kpis).toContain('3of 4 running')
    expect(kpis).toContain('Needs you')
    // No cost cell: usage is not the worker's to read.
    expect(kpis).not.toMatch(/\$|This month/)
    expect(el.querySelectorAll('.cl-kpi')).toHaveLength(5)
  })

  it('a project of the summary has its traffic columns; the table says its period', async () => {
    await show(withSummary)
    expect(el.querySelector('[role=table]')?.hasAttribute('data-traffic')).toBe(true)
    expect(homeGroup('release-control')?.querySelector('.iii-cloud-prow-req')?.textContent).toContain('requests')
    expect(homeGroup('release-control')?.querySelector('.iii-cloud-prow-5xx')?.textContent).toMatch(/%/)
    // A project the summary does not know has dashes, not invented numbers.
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-req')?.textContent).toBe('')
  })

  it('without the summary the page still works: no traffic columns, three cells', async () => {
    await show(boards.home.cloud)
    expect(el.querySelector('[role=table]')?.hasAttribute('data-traffic')).toBe(false)
    expect(el.querySelectorAll('.cl-kpi')).toHaveLength(3)
  })

  it('filter tabs and the field narrow the rows; the rest stay mounted', async () => {
    await show(boards.home.cloud)
    expect(homeNames()).toHaveLength(4)
    await click([...el.querySelectorAll('.cl-ftab')].find((b) => b.textContent?.startsWith('Needs you')) ?? null)
    expect(homeNames()).toEqual(['release-control'])
    await click([...el.querySelectorAll('.cl-ftab')].find((b) => b.textContent?.startsWith('All')) ?? null)
    await type(el.querySelector('input[aria-label="Filter by project, folder or branch"]'), 'billing')
    expect(homeNames()).toEqual(['billing'])
    await type(el.querySelector('input[aria-label="Filter by project, folder or branch"]'), 'zzz')
    expect(text()).toContain('No project matches "zzz"')
  })

  it("a row's peek has the environments, the folder and the agent, and the five places", async () => {
    await show(boards.home.cloud)
    await click(homeGroup('registry-2')?.querySelector('button[aria-label^="Show registry-2"]') ?? null)
    const peek = homeGroup('registry-2')?.querySelector('.iii-cloud-prow-peek')
    expect(peek?.textContent).toContain('~/workspaces/registry')
    expect(peek?.textContent).toContain('Not working on registry-2.')
    for (const label of ['Overview', 'Check', 'Deployments', 'Logs']) {
      expect([...(peek?.querySelectorAll('button') ?? [])].some((b) => b.textContent === label)).toBe(true)
    }
    // The chevron closes it.
    await click(homeGroup('registry-2')?.querySelector('button[aria-label^="Hide registry-2"]') ?? null)
    expect(homeGroup('registry-2')?.querySelector('.iii-cloud-prow-peek')).toBeNull()
    expect(btn('Add a project')).toBeTruthy()
  })
})
