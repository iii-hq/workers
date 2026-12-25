// Details, in the Console: it opens the project its line speaks of, or reads it when it can't be opened here; and
// the projects a folder of this machine is linked to, which are this machine's though the page was never on them.
import { describe, expect, it } from 'vitest'
import { base, ENV, signedOut, T } from '../fixtures/base'
import { summary as board } from '../fixtures/cloud-data'
import { running6 } from '../fixtures/deploy'
import { cloudDeploy } from '../fixtures/manage'
import { ACME, startCloud, startStatus } from '../fixtures/start'
import { routeFromContext } from '../route'
import type { CloudDeployment, Deploy, EnvironmentSummary, LinkedHere, ProjectsSummary, Status } from '../types'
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
let press = 0
/** A press of Details: each is a `panels.open` of its own. */
const details = (deployment: number | null, over = {}) =>
  ctx({ at: 'env', env: PROD, cloud_project: 'p-shop', project: 'p1', deployment, ...over }, ++press)
const uses = (h: { calls: Call[] }) => h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const show = async (status: Status, at: ReturnType<typeof ctx>, answers = {}) => {
  const h = await mount(status, at, { ...cloudAnswers({ ...startCloud, ...cloud }), ...answers })
  await settle()
  return h
}

/** What the worker says once `project::use` took the project up: production is in use. */
const inUse = (deploys: Deploy[] = []): Status => {
  const p = startStatus.project!
  const prod = { ...p.environments[0], id: PROD, name: 'production', production: true, manifest: null, url: null }
  return {
    ...first,
    project: {
      ...p,
      path: shop.path!,
      repository: 'ada/loja-api',
      environment: prod,
      environments: [prod],
      cloud_project: { ...p.cloud_project!, id: 'p-shop', name: 'Shop' },
    },
    deploys,
  }
}
const record = (number: number, outcome: 'ready' | 'failed'): Deploy => ({
  ...running6,
  id: `dep-${number}`,
  number,
  environment_id: PROD,
  outcome,
  status: outcome,
})
/** A folder of another repository: it can be read here, never opened. */
const away: Status = { ...first, linked_projects: [{ ...shop, other_repository: true }] }

describe('Details opens the project, on the folder its line is linked to (D-95)', () => {
  /** Presses Details; `project::use` answers, and the worker's status has the project from then on. */
  const opens = async (deployment: number | null, deploys: Deploy[], from: Status = first) => {
    let st = from
    const h = await mount(() => st, details(deployment), {
      ...cloudAnswers({ ...startCloud, ...cloud }),
      'iii-cloud::project::use': () => {
        st = inUse(deploys)
        return st.project
      },
    })
    await settle()
    return h
  }
  const asked = { path: shop.path, cloud_project_id: 'p-shop', environment_id: PROD, mode: 'worktree' }

  it('what is live: straight to its production, with nothing asked', async () => {
    // The line speaks of #4, which serves and is not well: that is on the environment's page, not in #4's record.
    for (const n of [null, 4]) {
      const h = await opens(n, [record(4, 'ready')])
      expect(uses(h)).toEqual([asked])
      expect(el.querySelector('[data-page=look]')).toBeNull()
      expect(el.querySelector('[data-page=record]')).toBeNull()
      expect(el.querySelector('[role=tab][aria-selected=true], [aria-current=page]')?.textContent).toContain('Overview')
      expect(text()).not.toContain('Choose its folder')
    }
  })

  it('a deployment that failed: its record, in the project', async () => {
    const h = await opens(5, [record(5, 'failed'), record(4, 'ready')])
    expect(uses(h)).toEqual([asked])
    expect(el.querySelector('[data-page=record]')).toBeTruthy()
  })

  it('from another project too, once; if it is refused, what was read stays with the button', async () => {
    const no = Object.assign(new Error('The folder is no longer there.'), { code: 'FOLDER_MISSING' })
    const h = await show({ ...startStatus, linked_projects: [shop] }, details(5), { 'iii-cloud::project::use': no })
    expect(uses(h)).toEqual([asked])
    expect(el.querySelector('h2')?.textContent).toContain('Deployment #5')
    expect(text()).toContain('The folder is no longer there.')
    await click(btn('Open Shop'))
    await settle()
    expect(uses(h)).toHaveLength(2)
  })

  it('the folder is told a moment later: it opens then', async () => {
    let st: Status = { ...first, linked_projects: [] }
    const h = await mount(() => st, details(5), cloudAnswers({ ...startCloud, ...cloud }))
    await settle()
    expect(uses(h)).toEqual([])
    st = first
    await click(btn('Try again'))
    await settle()
    expect(uses(h)).toEqual([asked])
  })
})

describe('Details of a project that can only be read here', () => {
  it('shows the deployment its line speaks of: why it failed, its lines, what still serves', async () => {
    const h = await show(away, details(5))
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

  it('without a number, the newest', async () => {
    await show(away, details(null))
    expect(el.querySelector('h2')?.textContent).toContain('Deployment #6 Deploying')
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
    await show(away, details(5))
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
    const h = await show(away, ctx({ at: 'start' }))
    await click(homeOpen('Shop', 'production'))
    await settle()
    expect(uses(h)).toEqual([])
    expect(el.querySelector('[data-page=look]')).toBeTruthy()
  })
})

describe('Home says how what is live does, not only that its deployment went out (D-95)', () => {
  const live = { ...cloudDeploy(4, 'c4c4c4c4c4', 'Taxes', 'ready', 90, null), current: true } as CloudDeployment
  const calm = { ...cloud, [`/teams/${ACME.id}/environments/${PROD}/deployments`]: { deployments: [live] } }
  const home = async (over: Partial<EnvironmentSummary>, status: Status = first) => {
    const [p] = board.projects
    const env: EnvironmentSummary = {
      ...p.environments[0],
      id: PROD,
      health: { status: 'healthy', checked_at: '2026-12-22T12:00:00Z', crashlooping: [] },
      current: live,
      latest: null,
      waiting: 0,
      needs: [],
      ...over,
    }
    const read: ProjectsSummary = { ...board, projects: [{ ...p, id: 'p-shop', name: 'Shop', environments: [env] }] }
    const h = await show(
      status,
      ctx({ at: 'start' }),
      cloudAnswers({ ...startCloud, ...calm, [`/teams/${ACME.id}/projects/summary`]: read }),
    )
    return { h, chip: homeOpen('Shop', 'production')?.textContent }
  }
  const at = '2026-12-22T12:00:00Z'

  it('a worker in a crash loop: the row says it, Needs you counts it, and it opens production', async () => {
    const { h, chip } = await home({
      health: { status: 'degraded', checked_at: at, crashlooping: ['web'] },
      needs: [{ kind: 'crash_loop', count: 1 }],
    })
    expect(chip).toContain('#4')
    expect(chip).toContain('keeps restarting')
    expect(chip).not.toContain('ready')
    expect(text()).toContain('1 need you')
    expect(text().match(/web keeps restarting/g)).toHaveLength(1)
    expect(text()).not.toContain('keeps restarting. web')
    await click(homeOpen('Shop', 'production'))
    await settle()
    expect(uses(h)[0]).toMatchObject({ path: shop.path, environment_id: PROD })
  })

  it.each([
    ['down', { health: { status: 'down', checked_at: T(1), crashlooping: [] } }, 'down', false],
    // As of before it went live: iii cloud has not looked at it yet (D-205).
    ['one just live', { health: { status: 'down', checked_at: T(91), crashlooping: [] } }, 'ready', false],
    ['degraded', { health: { status: 'degraded', checked_at: at, crashlooping: [] } }, 'degraded', false],
    ['stopped', { status: 'stopped' }, 'stopped', false],
    ["one that didn't start", { needs: [{ kind: 'start_failed', count: 1 }] }, "didn't start", true],
    ['well', {}, 'ready', false],
    ['one whose health is not known', { health: null }, 'ready', false],
  ] as [string, Partial<EnvironmentSummary>, string, boolean][])('%s', async (_, over, word, counted) => {
    const { chip } = await home(over)
    expect(chip).toContain(word)
    expect(text().includes('need you')).toBe(counted)
  })
})
