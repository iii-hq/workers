// Review plan of a held deployment: what it shows, the confirmation's copy, the approval's request (If-Match), the
// refused write (409 stale plan, 403 role), the layout choices, and the way in from every place that pointed to
// iii cloud's website for a held deployment.
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { routeOf } from '../AlertOverlay'
import { approvalOf, deploymentRequest } from '../cloudData'
import { alerts } from '../fixtures/alerts'
import { apiPath, base, DEPLOY_BASE, ENV, NOW, planHeld31, T } from '../fixtures/base'
import { cloudData, held, heldCommit } from '../fixtures/cloud-data'
import { approvalCopy, approvesWhat, expiresIn, hasLayout, layoutOf, stalePlan } from '../HeldReview'
import { hubOf } from '../hub'
import { openDeploy } from '../openDeploy'
import { routeFromContext } from '../route'
import type { Deploy, FullPlan, PlanReview, Status } from '../types'
import { btn, click, cloudAnswers, ctx, el, flush, mount, text, type, usePage } from './util'

usePage()

const heldDeploy: Deploy = {
  ...DEPLOY_BASE,
  id: 'dep-held',
  number: 42,
  status: 'needs_action',
  outcome: 'running',
  finished_at: null,
  check_id: null,
  approved_by_worker: false,
  created_at: T(90),
  commit: { sha: heldCommit, message: 'Add analytics' },
  console_url: 'https://cloud.iii.dev/iii/registry/production/deployments/42',
}
const status: Status = { ...base, deploys: [heldDeploy] }
const route = { at: 'deploy' as const, env: ENV.id, deploy: 'dep-held', review: true }
const listed = {
  deployments: [
    {
      id: 'dep-held',
      number: 42,
      environment_id: ENV.id,
      type: 'push',
      status: 'needs_action',
      current: false,
      commit: { sha: heldCommit, branch: 'main', message: 'Add analytics' },
      triggered_by: { user_id: 'u1', api_key_id: null },
      created_at: heldDeploy.created_at,
      finished_at: null,
    },
  ],
}
const answers = (extra: Record<string, unknown> = {}) => ({
  ...cloudAnswers({ ...cloudData(), [apiPath('/deployments', ENV.id)]: listed, ...extra }),
})
/** Approve and deploy on production: the environment's name is typed, then the dialog's own button. */
const confirmApprove = async () => {
  await click(btn('Approve and deploy'))
  await type(el.querySelector('[aria-label="Type production to confirm"]'), 'production')
  await click([...el.querySelectorAll('button')].filter((b) => b.textContent === 'Approve and deploy').at(-1))
}
const writes = (h: Awaited<ReturnType<typeof mount>>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => c.payload as Record<string, unknown>)

describe('what Review plan shows', () => {
  it('the deployment, what it creates, the override and the issue', async () => {
    await mount(status, ctx(route), answers())
    await flush()
    const t = text()
    expect(t).toContain('Review plan for #42')
    expect(t).toContain(`Commit ${heldCommit.slice(0, 7)} · Add analytics`)
    expect(t).toContain('waiting since')
    expect(t).toContain('expires in 22 h')
    expect(t).toContain('a push to main replaces it')
    expect(t).toContain('What it creates')
    expect(t).toContain('analytics')
    expect(t).toContain('Postgres database')
    expect(t).toContain('Shared')
    expect(t).toContain('Settings the compose file replaces')
    expect(t).toContain('healthcheck')
    expect(t).toContain('Plan issues')
    expect(t).toContain('Queue semantics changed')
    expect(btn('Approve and deploy')).toBeTruthy()
    expect(btn('Cancel this deployment')).toBeTruthy()
    expect([...el.querySelectorAll('a')].some((a) => a.getAttribute('href') === heldDeploy.console_url)).toBe(true)
  })

  it('a deployment that no longer waits says so and offers its record', async () => {
    const done = { deployments: [{ ...listed.deployments[0], status: 'ready' }] }
    await mount({ ...status, deploys: [] }, ctx(route), answers({ [apiPath('/deployments', ENV.id)]: done }))
    await flush()
    expect(text()).toContain('#42 no longer waits for you')
    expect(btn('Approve and deploy')).toBeNull()
  })
})

describe('the confirmation says what gets created and that it deploys', () => {
  it('lists each resource and override, the commit, the environment and what it replaces', () => {
    expect(approvesWhat(held.plan)).toEqual([
      'a Postgres database named analytics (on the Shared server)',
      '1 setting the compose file replaces (healthcheck)',
    ])
    const copy = approvalCopy(held.plan, 42, 'production')
    expect(copy).toContain('Approving creates a Postgres database named analytics')
    expect(copy).toContain(`deploys commit ${heldCommit.slice(0, 7)} to production`)
    expect(copy).toContain('replaces #42')
  })

  it('opens from Approve and deploy with that copy, and sends nothing until it is confirmed', async () => {
    const h = await mount(status, ctx(route), answers())
    await flush()
    await click(btn('Approve and deploy'))
    expect(text()).toContain('Approve and deploy #42 to production?')
    expect(text()).toContain('Approving creates a Postgres database named analytics')
    expect(writes(h)).toEqual([])
  })
})

describe('approving', () => {
  it('posts the commit with the confirmations and the plan fingerprint as If-Match', async () => {
    const h = await mount(status, ctx(route), answers())
    await flush()
    await confirmApprove()
    await flush()
    const w = writes(h).find((x) => x.method === 'POST' && String(x.path).endsWith('/deployments'))
    expect(w).toMatchObject({
      body: { confirm_resources: true, confirm_overrides: true, commit: heldCommit },
      if_match: held.fingerprint,
    })
    expect(deploymentRequest(approvalOf(held), { commit: heldCommit }).ifMatch).toBe(held.fingerprint)
  })

  it('a plan that changed since it was read says why in the API words and offers to read it again', async () => {
    const stale = { code: 'CONFLICT', message: 'The plan changed since it was reviewed.' }
    const h = await mount(status, ctx(route), {
      ...answers(),
      'iii-cloud::api::write': () => ({ status: 409, body: stale }),
    })
    await flush()
    await confirmApprove()
    await flush()
    expect(text()).toContain('The plan changed since you opened it')
    expect(text()).toContain('The plan changed since it was reviewed.')
    const reads = () =>
      h.calls.filter((c) => c.id === 'iii-cloud::api' && String(c.payload?.path).endsWith('/plan')).length
    const before = reads()
    await click(btn('Read the plan again'))
    await flush()
    expect(reads()).toBeGreaterThan(before)
    expect(text()).not.toContain('The plan changed since you opened it')
  })

  it('a refused role says so in the API words', async () => {
    await mount(status, ctx(route), {
      ...answers(),
      'iii-cloud::api::write': () => ({
        status: 403,
        body: { code: 'FORBIDDEN', message: 'Only an Owner or Admin can approve a deployment of production.' },
      }),
    })
    await flush()
    await confirmApprove()
    await flush()
    expect(text()).toContain("iii cloud didn't approve it")
    expect(text()).toContain('Only an Owner or Admin can approve a deployment of production.')
  })

  it('stalePlan tells a changed plan from a full queue', () => {
    expect(stalePlan({ status: 409, message: 'The plan changed since it was reviewed.' })).toBe(true)
    expect(stalePlan({ status: 409, message: 'The queue holds 10 deployments.' })).toBe(false)
    expect(stalePlan({ status: 403, message: 'The plan changed' })).toBe(false)
  })

  it('cancel goes through the existing cancel path, after a confirmation', async () => {
    const h = await mount(status, ctx(route), answers())
    await flush()
    await click(btn('Cancel this deployment'))
    expect(writes(h)).toEqual([])
    await click(btn('Cancel deployment #42'))
    await flush()
    expect(writes(h)).toContainEqual(
      expect.objectContaining({ method: 'POST', path: expect.stringMatching(/\/deployments\/dep-held\/cancel$/) }),
    )
  })
})

const pgRes = (alias: string) => ({
  kind: 'database' as const,
  alias,
  mode: 'managed' as const,
  action: 'create' as const,
  via: 'database',
  binding: `DATABASE_${alias.toUpperCase()}_URL`,
  postgres: { database: 'new' as const, tier: 'shared' as const, placement: 'database' as const },
})

describe('the Postgres layout', () => {
  const pg = (alias: string, extra: Record<string, unknown> = {}) => ({
    kind: 'database' as const,
    alias,
    mode: 'managed' as const,
    action: 'create' as const,
    via: 'database',
    binding: `DATABASE_${alias.toUpperCase()}_URL`,
    postgres: { database: 'new' as const, tier: 'shared' as const, placement: 'database' as const, ...extra },
  })
  const two: PlanReview = {
    ...held,
    plan: { ...held.plan, resources: [pg('primary'), pg('analytics')] } as FullPlan,
  }

  it('offers presets and a choice per alias when two new databases can share one', () => {
    expect(hasLayout(two.plan)).toBe(true)
    expect(hasLayout(held.plan)).toBe(false)
    const l = layoutOf(two.plan)
    expect(l.main.alias).toBe('primary')
    expect(l.keys).toEqual(['one', 'databases'])
    expect(l.preset).toBe('databases')
    expect(l.entriesOf('one')).toEqual([{ alias: 'analytics', placement: 'same', anchor: 'primary' }])
  })

  it('a preset writes the aliases it moves, then the plan is read again', async () => {
    let layout = false
    const h = await mount(status, ctx(route), {
      ...answers({ [apiPath('/plan', ENV.id)]: two }),
      'iii-cloud::api::write': () => {
        layout = true
        return { status: 200, body: { plan: two.plan, can_deploy: true } }
      },
    })
    await flush()
    expect(text()).toContain('Postgres layout')
    await click([...el.querySelectorAll('[role=radio], button')].find((b) => b.textContent === 'One database'))
    await flush()
    expect(layout).toBe(true)
    expect(writes(h)[0]).toMatchObject({
      method: 'POST',
      body: { aliases: [{ alias: 'analytics', placement: 'same', anchor: 'primary' }] },
    })
  })
})

describe('the plan expires a day after it was made', () => {
  it('says hours, then minutes', () => {
    expect(expiresIn(new Date(NOW - 90 * 60_000).toISOString(), NOW)).toBe('22 h')
    expect(expiresIn(new Date(NOW - (24 * 60 - 20) * 60_000).toISOString(), NOW)).toBe('20 min')
  })
})

describe('every place that pointed to iii cloud for a held deployment opens Review plan', () => {
  it('the Deployments notice and row, the Overview card and Home open a held deployment as a review', () => {
    expect(openDeploy(heldDeploy)).toEqual({ at: 'deploy', env: ENV.id, deploy: 'dep-held', review: true })
    // A plan that blocks it never starts: it keeps its own screen.
    expect(openDeploy(planHeld31)).toEqual({ at: 'deploy', env: planHeld31.environment_id, deploy: planHeld31.id })
  })

  it("the alert's Review", () => {
    const a = alerts.find((x) => x.kind === 'needs_action')
    expect(a && routeOf(a)).toMatchObject({ at: 'deploy', deploy: a?.deployment?.id, review: true })
  })

  it('the route survives a page context, and only with a deployment', () => {
    expect(routeFromContext({ at: 'deploy', env: 'e', deploy: 'd', review: true })).toEqual({
      at: 'deploy',
      env: 'e',
      deploy: 'd',
      review: true,
    })
    expect(routeFromContext({ at: 'deploy', env: 'e', review: true })).toEqual({
      at: 'deploy',
      env: 'e',
      deploy: undefined,
    })
  })

  it("the Check's held state: Review plan beside Cancel and Open it in iii cloud", async () => {
    await mount(status, ctx({ at: 'deploy', env: ENV.id, deploy: 'dep-held' }), answers())
    await flush()
    expect(btn('Review plan')).toBeTruthy()
    await click(btn('Review plan'))
    await flush()
    expect(text()).toContain('Review plan for #42')
  })
})

describe('whose deployment it is, and what iii cloud says of it', () => {
  it("another environment's record never plans or approves here", async () => {
    const other = { ...heldDeploy, environment_id: 'other-env' }
    await mount(
      { ...base, deploys: [other] },
      ctx(route),
      answers({ [apiPath('/deployments', ENV.id)]: { deployments: [] } }),
    )
    await flush()
    expect(text()).toContain('Deployment not found')
    expect(btn('Approve and deploy')).toBeNull()
  })

  it("iii cloud's canceled wins over a stale needs_action in the worker's record", async () => {
    const canceled = { deployments: [{ ...listed.deployments[0], status: 'canceled' }] }
    await mount(status, ctx(route), answers({ [apiPath('/deployments', ENV.id)]: canceled }))
    await flush()
    expect(text()).toContain('#42 no longer waits for you')
    expect(btn('Approve and deploy')).toBeNull()
  })
})

describe('uploaded code', () => {
  it('shows what it is, offers only Open in iii cloud, never plans or dereferences a null commit', async () => {
    const up = {
      deployments: [
        { ...listed.deployments[0], commit: null, source: { kind: 'upload', size: 1024, upload_id: 'up-1' } },
      ],
    }
    const h = await mount(status, ctx(route), answers({ [apiPath('/deployments', ENV.id)]: up }))
    await flush()
    expect(text()).toContain('#42 waits for you')
    expect(text()).toContain('Its code came from your CI')
    expect(btn('Approve and deploy')).toBeNull()
    expect([...el.querySelectorAll('a')].some((a) => a.getAttribute('href') === heldDeploy.console_url)).toBe(true)
    expect(h.calls.some((c) => String(c.payload?.path).includes('/plan'))).toBe(false)
  })
})

describe('the way in', () => {
  it('a production approval types the name, and Go to the check is on the page', async () => {
    const h = await mount(status, ctx(route), answers())
    await flush()
    expect(btn('Go to the check')).toBeTruthy()
    await click(btn('Approve and deploy'))
    const go = [...el.querySelectorAll('button')].filter((b) => b.textContent === 'Approve and deploy').at(-1)
    expect((go as HTMLButtonElement).disabled).toBe(true)
    await type(el.querySelector('[aria-label="Type production to confirm"]'), 'production')
    expect((go as HTMLButtonElement).disabled).toBe(false)
    expect(writes(h)).toEqual([])
  })
})

describe('the confirmation belongs to the plan it was opened on', () => {
  it('closes and says the plan changed when a re-read brings another fingerprint', async () => {
    let fp = held.fingerprint
    let refreshed = status.refreshed_at
    const h = await mount(() => ({ ...status, refreshed_at: refreshed }), ctx(route), {
      ...answers(),
      'iii-cloud::api': (p: Record<string, unknown>) =>
        String(p.path).endsWith('/plan')
          ? { status: 200, body: { ...held, fingerprint: fp } }
          : (answers()['iii-cloud::api'] as (p: Record<string, unknown>) => unknown)(p),
    })
    await flush()
    await click(btn('Approve and deploy'))
    expect(text()).toContain('Approve and deploy #42 to production?')
    fp = 'f'.repeat(64)
    refreshed = new Date().toISOString()
    await act(async () => void (await hubOf(h.host).refresh(true)))
    await flush()
    expect(text()).not.toContain('Approve and deploy #42 to production?')
    expect(text()).toContain('The plan changed while you were reviewing it')
  })

  it('Approve waits for the plan to be read again after a layout choice', async () => {
    const two = {
      ...held,
      plan: { ...held.plan, resources: [pgRes('primary'), pgRes('analytics')] } as FullPlan,
    }
    let release: () => void = () => {}
    let gated = false
    await mount(status, ctx(route), {
      ...answers({ [apiPath('/plan', ENV.id)]: two }),
      'iii-cloud::api': (p: Record<string, unknown>) => {
        const out = (
          answers({ [apiPath('/plan', ENV.id)]: two })['iii-cloud::api'] as (p: Record<string, unknown>) => unknown
        )(p)
        return gated && String(p.path).endsWith('/plan')
          ? new Promise((r) => {
              release = () => r(out)
            })
          : out
      },
      'iii-cloud::api::write': () => {
        gated = true
        return { status: 200, body: { plan: two.plan, can_deploy: true } }
      },
    })
    await flush()
    await click([...el.querySelectorAll('[role=radio], button')].find((b) => b.textContent === 'One database'))
    await flush()
    expect((btn('Approve and deploy') as HTMLButtonElement).disabled).toBe(true)
    await act(async () => release())
    await flush()
    expect((btn('Approve and deploy') as HTMLButtonElement).disabled).toBe(false)
  })
})

describe("the layout is the project's", () => {
  const stagingEnv = { ...ENV, id: 'e2', name: 'staging', production: false }
  const two = {
    ...held,
    plan: { ...held.plan, resources: [pgRes('primary'), pgRes('analytics')] } as FullPlan,
  }
  it('says it is saved at once for every environment, and asks first when there are others', async () => {
    const many = {
      ...status,
      project: { ...(status.project as NonNullable<Status['project']>), environments: [ENV, stagingEnv] },
    }
    const h = await mount(many, ctx(route), {
      ...answers({ [apiPath('/plan', ENV.id)]: two }),
      'iii-cloud::api::write': () => ({ status: 200, body: { plan: two.plan, can_deploy: true } }),
    })
    await flush()
    expect(text()).toContain('Saved at once for')
    expect(text()).toContain("every environment's next deploy uses it")
    await click([...el.querySelectorAll('[role=radio], button')].find((b) => b.textContent === 'One database'))
    expect(text()).toContain('Change the Postgres layout of')
    expect(writes(h)).toEqual([])
    await click(btn('Change the layout'))
    await flush()
    expect(writes(h)[0]).toMatchObject({ method: 'POST' })
  })
})

describe('approving: the key and the page that opens', () => {
  const pending = (h: Awaited<ReturnType<typeof mount>>) =>
    writes(h).filter((x) => x.method === 'POST' && String(x.path).endsWith('/deployments'))

  it('an answered refusal retires the key; the next approval is a new ask', async () => {
    const h = await mount(status, ctx(route), {
      ...answers(),
      'iii-cloud::api::write': () => ({ status: 403, body: { code: 'FORBIDDEN', message: 'No.' } }),
    })
    await flush()
    await confirmApprove()
    await flush()
    await confirmApprove()
    await flush()
    const keys = pending(h).map((x) => x.idempotency_key)
    expect(keys).toHaveLength(2)
    expect(keys[0]).not.toBe(keys[1])
  })

  it('a timeout keeps the key', async () => {
    const h = await mount(status, ctx(route), {
      ...answers(),
      'iii-cloud::api::write': () => {
        throw new Error('timeout')
      },
    })
    await flush()
    await confirmApprove()
    await flush()
    await confirmApprove()
    await flush()
    const keys = pending(h).map((x) => x.idempotency_key)
    expect(keys).toHaveLength(2)
    expect(keys[0]).toBe(keys[1])
  })

  it('opens the new deployment only after the page read it', async () => {
    const created = { ...heldDeploy, id: 'dep-new', number: 43, status: 'in_progress' as const }
    let wrote = false
    let release: () => void = () => {}
    const slow = new Promise<void>((r) => {
      release = r
    })
    await mount(
      (() => (wrote ? slow.then(() => ({ ...status, deploys: [created, heldDeploy] })) : status)) as never,
      ctx(route),
      {
        ...answers(),
        'iii-cloud::api::write': () => {
          wrote = true
          return { status: 201, body: { ...listed.deployments[0], id: 'dep-new', number: 43 } }
        },
      },
    )
    await flush()
    await confirmApprove()
    await flush()
    expect(text()).not.toContain('Deployment not found')
    expect(text()).toContain('Review plan for #42')
    await act(async () => release())
    await flush()
    expect(text()).not.toContain('Deployment not found')
    expect(text()).not.toContain('Review plan for #42')
  })
})
