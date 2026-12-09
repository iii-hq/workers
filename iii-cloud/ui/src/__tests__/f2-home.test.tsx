// Fix round 2, F2: Home. The teams read at sign-in only word a 404; a held deployment only iii cloud's list knows
// opens its page in iii cloud; Switch account on a row asks first; the agent's question is clamped.
import { describe, expect, it, vi } from 'vitest'
import { agent, ENV, TEAM } from '../fixtures/base'
import { cloudDeploy } from '../fixtures/manage'
import { ACME, billing, startCloud, startStatus } from '../fixtures/start'
import type { Status } from '../types'
import type { Call } from './host'
import { btn, click, cloudAnswers, ctx, flush, homeGroup, homeRow, mount, text, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const showStart = async (status: Status = startStatus, answers = {}) => {
  const h = await mount(status, ctx({ at: 'start' }), { ...cloudAnswers(startCloud), ...answers })
  await settle()
  return h
}
const callsOf = (h: { calls: Call[] }, id: string) => h.calls.filter((c) => c.id === id)

describe("Home: a team added after sign-in is not 'Not in team'", () => {
  it('the project is read anyway; the team list words only a 404', async () => {
    const added = { ...billing, team_id: 't-new', team_name: 'New' }
    const cloud = {
      ...startCloud,
      '/teams/t-new/projects/p-billing/environments': startCloud[`/teams/${ACME.id}/projects/p-billing/environments`],
      '/teams/t-new/environments/e-billing-dev/deployments':
        startCloud[`/teams/${ACME.id}/environments/e-billing-dev/deployments`],
    }
    await mount({ ...startStatus, recent_projects: [added] }, ctx({ at: 'start' }), cloudAnswers(cloud))
    await settle()
    const group = homeGroup('billing')
    expect(group?.textContent).not.toContain('Not in team')
    expect(homeRow('billing', 'dev')).toBeTruthy()
  })

  it('Switch account asks first while something is going on', async () => {
    const left = startStatus.recent_projects!.map((r) =>
      r.cloud_project_id === 'p-old' ? { ...r, team_id: 't-left' } : r,
    )
    const h = await showStart({ ...startStatus, recent_projects: left, agent: agent('working') })
    await click(homeGroup('old')?.querySelector('button') ?? null)
    expect(callsOf(h, 'iii-cloud::disconnect')).toHaveLength(0)
    expect(document.body.textContent).toContain('Switch account?')
    await click(
      [...document.querySelectorAll('[role=alertdialog] button, [role=dialog] button')].find(
        (b) => b.textContent === 'Switch account',
      ),
    )
    await settle()
    expect(callsOf(h, 'iii-cloud::disconnect')).toHaveLength(1)
  })
})

describe('SC-02: a held deployment only iii cloud knows', () => {
  it("its row opens the deployment's page in iii cloud", async () => {
    const open = vi.spyOn(window, 'open').mockImplementation(() => null)
    const held = { ...cloudDeploy(41, 'f'.repeat(40), 'Held', 'needs_action', 1, 'u1'), environment_id: ENV.id }
    const cloud = {
      ...startCloud,
      [`/teams/${TEAM.id}/environments/${ENV.id}/deployments`]: { deployments: [held] },
    }
    await showStart({ ...startStatus, deploys: [], running_deploys: [] }, cloudAnswers(cloud))
    expect(text()).toContain('iii cloud holds #41: open it in iii cloud')
    await click(document.querySelector('button[aria-label^="Open registry · production"]'))
    expect(open).toHaveBeenCalledTimes(1)
    expect(String(open.mock.calls[0][0])).toMatch(/\/deployments\/41$/)
    open.mockRestore()
  })
})

describe('UX-10: the agent question on Home is not cut', () => {
  it('its sentence is whole, with its title', async () => {
    const q = 'Keep path:// for http and storage, or download the binaries in the build? '.repeat(5)
    await showStart({
      ...startStatus,
      secrets: [],
      agent: { ...agent('waiting_for_you'), question: q, question_source: 'agent' as const },
    })
    // No clamp that hides the end of the question in a nowrap cell: the sentence is whole, and its title says it all.
    expect(document.querySelector('.iii-cloud-clamp2')).toBeNull()
    expect(document.querySelector('.iii-cloud-home-last[title]')?.getAttribute('title')).toContain(q.trim())
  })
})
void btn
