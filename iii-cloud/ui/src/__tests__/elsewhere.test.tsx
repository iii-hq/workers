// An environment that the project on this screen doesn't have (D-230): the page says where it is, and that it is gone
// only when iii cloud, asked now, says so.
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { base, T } from '../fixtures/base'
import { ACME, startStatus } from '../fixtures/start'
import { hubOf } from '../hub'
import type { Route } from '../route'
import type { Status } from '../types'
import { btn, click, cloudAnswers, ctx, flush, mount, text, usePage, where } from './util'

usePage()

const billing = {
  path: '/home/you/workspaces/billing',
  repository: 'iii-hq/billing',
  cloud_project_id: 'p-billing',
  cloud_project_name: 'billing',
  team_id: ACME.id,
  environment_id: 'e-billing-dev',
  environment_name: 'dev',
  mode: 'worktree' as const,
  used_at: T(60),
}
const status: Status = { ...startStatus, check: base.check, recent_projects: [billing] }
const PROD = 'e-billing-prod'
const at: (Route & { env: string })[] = [
  { at: 'deploy', env: PROD },
  { at: 'env', env: PROD },
]
const cloud = (body: unknown) => cloudAnswers({ [`/teams/${ACME.id}/environments/${PROD}`]: body })
const show = async (route: Route, answers: Parameters<typeof mount>[2]) => {
  const h = await mount(status, ctx(route), answers)
  await flush()
  return h
}

describe.each(at)('an environment of another project, on $at', (route) => {
  it('the one last used there: it says where, with the way', async () => {
    await show({ ...route, env: 'e-billing-dev' } as Route, cloudAnswers({}))
    expect(text()).toContain('dev is in billing')
    expect(btn('Open billing')).toBeTruthy()
  })

  it('another of its environments: iii cloud says whose it is, and it opens', async () => {
    const h = await show(route, cloud({ id: PROD, name: 'production', project_id: 'p-billing', status: 'active' }))
    expect(text()).toContain('production is in billing')
    await click(btn('Open billing'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::project::use')?.payload).toEqual({
      path: billing.path,
      cloud_project_id: 'p-billing',
      environment_id: PROD,
      mode: 'worktree',
    })
  })

  it('one whose project has no folder here is not said to be gone', async () => {
    await show(route, cloud({ id: PROD, name: 'production', project_id: 'p-else', status: 'active' }))
    expect(text()).toContain('iii cloud has production, and its project has no folder here.')
    expect(text()).not.toMatch(/deleted|removed/)
  })

  it('removed: only what iii cloud says', async () => {
    await show(
      route,
      cloud({ id: PROD, name: 'production', project_id: 'p-billing', status: 'active', delete_after: T(-60) }),
    )
    expect(text()).toContain('production was removed in iii cloud')
    await click(btn('Back to Home'))
    expect(where()).toBe('Projects')
  })

  it('one just made in iii cloud, of the project on this screen, opens by itself (D-369)', async () => {
    const project = status.project!
    const made = { id: 'e-new', name: 'production', production: true, branch: 'main' }
    const added = { ...status, project: { ...project, environments: [...project.environments, made] } } as Status
    const url = `/teams/${ACME.id}/environments/${made.id}`
    const answers = cloudAnswers({ [url]: { ...made, project_id: project.cloud_project!.id, status: 'active' } })
    // The machine knows of it from the first read of iii cloud on.
    let kept = status
    const read = (p: unknown) => {
      if ((p as { refresh?: boolean }).refresh) kept = added
      return kept
    }
    const h = await mount(read, ctx({ ...route, env: made.id } as Route), answers)
    for (let i = 0; i < 5; i++) await flush()
    expect(text()).not.toMatch(/Open that project|production is in/)
    const uses = h.calls.filter((c) => c.id === 'iii-cloud::project::use')
    expect(uses.map((c) => (c.payload as { environment_id: string }).environment_id)).toEqual([made.id])
  })

  it('iii cloud does not answer: it says that, and a refresh asks again', async () => {
    let up = false
    const found = cloud({ id: PROD, name: 'production', project_id: 'p-billing', status: 'active' })
    const api = (p: Record<string, unknown>) => {
      if (!up) return { status: 502, body: { code: 'CLOUD_ERROR', message: '' } }
      return found['iii-cloud::api'](p)
    }
    let st = status
    const h = await mount(() => st, ctx(route), { 'iii-cloud::api': api })
    await flush()
    expect(text()).toContain("Can't tell where this environment is")
    expect(text()).not.toMatch(/deleted|removed/)
    up = true
    st = { ...status, refreshed_at: T(-1) }
    await act(async () => hubOf(h.host).refresh(true))
    for (let i = 0; i < 5; i++) await flush()
    expect(text()).toContain('production is in billing')
  })
})
