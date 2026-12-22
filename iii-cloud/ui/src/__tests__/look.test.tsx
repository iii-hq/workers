// Details, in the Console: the project and the deployment its line speaks of, read without selecting anything; and
// the projects a folder of this machine is linked to, which are this machine's though the page was never on them.
import { describe, expect, it } from 'vitest'
import { base, ENV, signedOut } from '../fixtures/base'
import { running6 } from '../fixtures/deploy'
import { cloudDeploy, DEV } from '../fixtures/manage'
import { ACME, startCloud, startStatus } from '../fixtures/start'
import { routeFromContext } from '../route'
import type { Deploy, LinkedHere, Status } from '../types'
import type { Call } from './host'
import { btn, click, cloudAnswers, ctx, el, flush, homeGroup, homeNames, homeOpen, mount, text, usePage } from './util'

usePage()

const shop: LinkedHere = {
  path: '/home/you/work/loja-api',
  repository: 'ada/loja-api',
  cloud_project_id: 'p-shop',
  cloud_project_name: 'Shop',
  cloud_project_slug: 'shop',
  team_id: ACME.id,
  team_name: ACME.name,
}
const PROD = 'e-shop-prod'
const env = (id: string, name: string, production = false) => ({ id, name, production, status: 'active' })
const cloud = {
  [`/teams/${ACME.id}/projects/p-shop/environments`]: {
    environments: [env('e-shop-dev', 'dev'), env(PROD, 'production', true)],
  },
  [`/teams/${ACME.id}/environments/${PROD}/deployments`]: {
    deployments: [
      cloudDeploy(6, 'c6c6c6c6c6', 'Again', 'in_progress', 1, null),
      cloudDeploy(5, 'c5c5c5c5c5', 'New checkout', 'failed', 9, null, {
        error: {
          stage: 'workers',
          worker: 'api',
          code: 'WORKERS_NOT_READY',
          hint: 'api never listened.',
          action: null,
        },
        stages: [
          { name: 'validation', status: 'passed', detail: null, started_at: null, finished_at: null },
          { name: 'workers', status: 'failed', detail: null, started_at: null, finished_at: null },
        ],
      }),
      { ...cloudDeploy(4, 'c4c4c4c4c4', 'Taxes', 'ready', 90, null), current: true },
    ],
  },
  [`/teams/${ACME.id}/environments/${PROD}/logs?deployment_id=dep-5`]: {
    lines: [{ message: 'exit 1' }, { message: 'Error: no DATABASE_URL' }, { message: 'starting' }],
  },
}
/** Signed in, and no project was ever opened on this page. */
const first: Status = {
  ...base,
  project: null,
  check: null,
  recent_projects: [],
  deploys: [],
  connection: startStatus.connection,
  linked_projects: [shop],
}
const details = (deployment: number | null, over = {}) =>
  ctx({ at: 'env', env: PROD, cloud_project: 'p-shop', project: 'p1', deployment, ...over })
const uses = (h: { calls: Call[] }) => h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const show = async (status: Status, at: ReturnType<typeof ctx>, answers = {}) => {
  const h = await mount(status, at, { ...cloudAnswers({ ...startCloud, ...cloud }), ...answers })
  await settle()
  return h
}

describe('Details of a project this page was never on', () => {
  it('shows the deployment its line speaks of: why it failed, its lines, what still serves', async () => {
    const h = await show(first, details(5))
    expect(el.querySelector('h2')?.textContent).toContain('Deployment #5 Failed')
    expect(text()).toContain('Shop · production')
    expect(text()).toContain('The deploy failed at Workers: api')
    expect(text()).toContain('api never listened.')
    expect(text()).toContain('production still serves #4.')
    expect(el.querySelector('pre')?.textContent).toBe('Error: no DATABASE_URL\nexit 1')
    expect(el.querySelector('a[href$="/acme/shop/production/deployments/5"]')?.textContent).toContain('iii cloud')
    expect(text()).not.toContain('No projects on this machine yet')
    expect(uses(h)).toEqual([])
  })

  it('changes nothing of the project the person has open, and only Open takes the other one', async () => {
    const h = await show({ ...startStatus, linked_projects: [shop] }, details(5))
    expect(el.querySelector('h2')?.textContent).toContain('Deployment #5')
    expect(uses(h)).toEqual([])
    await click(btn('Open Shop'))
    await settle()
    expect(uses(h)).toEqual([{ path: shop.path, cloud_project_id: 'p-shop', environment_id: PROD, mode: 'worktree' }])
  })

  it('without a number, the newest; another environment of the project in use is not selected either', async () => {
    await show(first, details(null))
    expect(el.querySelector('h2')?.textContent).toContain('Deployment #6 Deploying')
    const p = startStatus.project!
    const status = { ...startStatus, project: { ...p, environments: [...p.environments, DEV] } }
    const h = await show(status, details(null, { env: DEV.id, cloud_project: p.cloud_project!.id }))
    expect(el.querySelector('[data-page=look]')).toBeTruthy()
    expect(uses(h)).toEqual([])
  })

  it('the environment in use opens its own page, and the deployment its record', async () => {
    const failed: Deploy = {
      ...running6,
      id: 'dep-41',
      number: 41,
      environment_id: ENV.id,
      outcome: 'failed',
      status: 'failed',
    }
    const status = { ...startStatus, deploys: [failed] }
    await show(status, details(41, { env: ENV.id, cloud_project: startStatus.project!.cloud_project!.id }))
    expect(el.querySelector('[data-page=record]')).toBeTruthy()
    expect(el.querySelector('[data-page=look]')).toBeNull()
  })

  it('a folder of another repository can be read, not opened; an unknown project says what to do', async () => {
    await show({ ...first, linked_projects: [{ ...shop, other_repository: true }] }, details(5))
    expect(text()).toContain('Deployment #5')
    expect(btn('Open Shop')).toBeFalsy()
    await show({ ...first, linked_projects: [] }, details(5))
    expect(text()).toContain("This project can't be shown yet")
    expect(btn('Try again')).toBeTruthy()
  })

  it('signed out, the sign-in comes first', async () => {
    await show({ ...first, connection: signedOut }, details(5))
    expect(el.querySelector('[data-page=look]')).toBeNull()
  })

  it('an older Console sends no project: its context lands where it did', () => {
    expect(routeFromContext({ at: 'env', env: PROD })).toEqual({ at: 'env', env: PROD })
    expect(routeFromContext({ at: 'env', env: PROD, cloud_project: 'p', deployment: null })).toEqual({
      at: 'env',
      env: PROD,
      of: { project: 'p' },
    })
  })
})

describe('Home, with a linked project', () => {
  it('lists it as one of this machine and opens it on its folder', async () => {
    const h = await show(first, ctx({ at: 'start' }))
    expect(homeNames()).toEqual(['Shop'])
    expect(text()).not.toContain('No projects on this machine yet')
    await click(homeOpen('Shop', 'production'))
    expect(uses(h)[0]).toMatchObject({ path: shop.path, cloud_project_id: 'p-shop', environment_id: PROD })
  })

  it('is one row with the project already there, and none without a folder', async () => {
    const twice = { ...shop, cloud_project_id: 'p-billing', cloud_project_name: 'billing' }
    await show({ ...startStatus, linked_projects: [twice, { ...shop, path: null }] }, ctx({ at: 'start' }))
    expect(homeNames().filter((n) => n === 'billing')).toHaveLength(1)
    expect(homeGroup('Shop')).toBeFalsy()
  })

  it('of another repository, its row is read, not opened', async () => {
    const h = await show({ ...first, linked_projects: [{ ...shop, other_repository: true }] }, ctx({ at: 'start' }))
    await click(homeOpen('Shop', 'production'))
    await settle()
    expect(uses(h)).toEqual([])
    expect(el.querySelector('[data-page=look]')).toBeTruthy()
  })
})
