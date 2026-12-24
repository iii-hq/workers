// S2: deploys and the check. A held or running deployment always opens the screen that has its action; production
// with nothing to merge can deploy; every ended state has a way on; person words in the lists and dialogs.
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { CheckStage, deployLockReason, MergeConflict } from '../CheckStage'
import { needsYou } from '../findings'
import { boards } from '../fixtures'
import { agent, apiPath, base, failedDeploy, ready } from '../fixtures/base'
import { passed } from '../fixtures/check'
import { DEV, devDeploys, devList } from '../fixtures/deploys'
import { envPageStatus } from '../fixtures/overview'
import { startCloud, startStatus } from '../fixtures/start'
import { OnItButton } from '../miniState'
import { openDeploy } from '../openDeploy'
import type { Route } from '../route'
import { forgetText } from '../Start'
import type { Deploy, Problem, Status } from '../types'
import { fakeHost } from './host'
import {
  board,
  btn,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  homeCell,
  homeOpen,
  mount,
  root,
  text,
  ui,
  usePage,
  where,
} from './util'

usePage()

let mounts = 0
async function stage(status: Status, answers: Parameters<typeof fakeHost>[1] = {}) {
  const h = fakeHost(status, answers)
  const go = vi.fn()
  mounts += 1
  await act(async () =>
    root.render(<CheckStage key={mounts} host={h.host as unknown as Host} status={status} go={go} narrow={false} />),
  )
  await flush()
  return { ...h, go }
}

const deployButton = () =>
  [...el.querySelectorAll('button:not(.iii-cloud-pipe-step)')].find((b) =>
    /^(Deploy to \w+|Merge and deploy to \w+)/.test(b.textContent ?? ''),
  )

const dep = (over: Partial<Deploy>): Deploy => ({ ...failedDeploy, ...over })

describe('openDeploy (SC-02, UX-06)', () => {
  it('a held deployment the page never saw opens Review plan; one it started and checked opens the Deploy screen', () => {
    const d = dep({ environment_id: 'e1', id: 'd1', check_id: null, approved_by_worker: false, from_console: true })
    expect(openDeploy({ ...d, status: 'needs_action', outcome: 'running', approved_by_worker: true })).toEqual({
      at: 'deploy',
      env: 'e1',
      deploy: 'd1',
    })
    expect(openDeploy({ ...d, status: 'needs_action', outcome: 'running' })).toEqual({
      at: 'deploy',
      env: 'e1',
      deploy: 'd1',
      review: true,
    })
    expect(openDeploy({ ...d, status: 'in_progress', outcome: 'running' })).toMatchObject({ at: 'deploy' })
    expect(openDeploy({ ...d, status: 'ready', outcome: 'ready' })).toEqual({ at: 'env', env: 'e1', deploy: 'd1' })
    expect(openDeploy({ ...d, status: 'canceled', outcome: 'canceled' })).toMatchObject({ at: 'env' })
  })
})

describe('production with nothing to merge (DJ-04)', () => {
  const tipped = (tip: string | null): Status => {
    const p = base.project!
    return {
      ...base,
      check: ready,
      checks: [],
      pr: null,
      project: {
        ...p,
        cloud_projects: [
          {
            id: 'cp',
            name: 'registry',
            slug: 'registry',
            environments: [{ ...p.environment!, head: tip }],
          },
        ],
      },
    }
  }

  it('the checked commit is the branch head: Deploy is open, with the typed confirmation, and no pull request is asked', async () => {
    const h = await stage(tipped(ready.commit), { 'iii-cloud::deploy': { id: 'dep-1', number: 1 } })
    expect(btn('Ask your agent to open the pull request')).toBeNull()
    expect(text()).not.toContain('Production deploys through a pull request: open it first.')
    const b = deployButton()
    expect(b?.textContent).toBe('Deploy to production')
    expect(b?.hasAttribute('disabled')).toBe(false)
    await click(b)
    await flush()
    const dialog = el.querySelector('[role=dialog]')
    expect(dialog?.textContent).toContain('nothing to merge')
    expect(dialog?.querySelector('input')).toBeTruthy()
    void h
  })

  it('a branch that holds more than the checked commit still asks for the pull request', async () => {
    await stage(tipped('0000000000000000000000000000000000000000'))
    expect(btn('Ask your agent to open the pull request')).toBeTruthy()
  })
})

describe('a failed deploy keeps its confirmation open (UX-18)', () => {
  it('the dialog stays with the refusal in it, so the person can try again or cancel', async () => {
    const s: Status = {
      ...base,
      check: { ...passed, environment_id: base.project!.environment!.id },
      project: { ...base.project!, environment: { ...base.project!.environment!, production: false } },
    }
    await stage(s, {
      'iii-cloud::deploy': () => Promise.reject(Object.assign(new Error('Nope'), { code: 'CLOUD_ERROR' })),
    })
    await click(deployButton())
    await flush()
    await click([...el.querySelectorAll('[role=dialog] button')].find((b) => b.textContent === 'Deploy'))
    await flush()
    expect(el.querySelector('[role=dialog]')).not.toBeNull()
    expect(el.querySelector('[role=dialog]')?.textContent).toContain('Try again in a moment')
  })
})

describe('the confirm of a held deployment (SC-13)', () => {
  it('says it is confirming, never that the commit goes to GitHub', () => {
    const lock = deployLockReason(base, 'e', { stale: false, sending: true, confirming: true })
    expect(lock).toContain('Confirming')
    expect(lock).not.toContain('GitHub')
    expect(deployLockReason(base, 'e', { stale: false, sending: true })).toContain('GitHub')
  })
})

describe('a run-only item is shown once (DJ-03)', () => {
  it('LOCAL_ENGINE_VERSION on a deployable check locks nothing and is not one of the things you must do', () => {
    const engine: Problem = {
      id: 'eng',
      source: 'check_here',
      code: 'LOCAL_ENGINE_VERSION',
      cloud_code: null,
      severity: 'block',
      owner: 'person',
      title: 'The iii here is not the one iii cloud runs',
      detail: 'x',
      file: null,
      line: null,
      excerpt: null,
      fix: null,
    }
    const s: Status = { ...base, check: { ...passed, deployable: true, problems: [engine] } }
    expect(needsYou(s).items).toHaveLength(0)
    const blocked: Status = { ...base, check: { ...passed, deployable: false, problems: [engine] } }
    expect(needsYou(blocked).items).toHaveLength(1)
  })
})

describe('the button that follows the agent (SC-08)', () => {
  const label = async (state: 'stalled' | 'waiting' | 'working') => {
    await act(async () => root.render(<OnItButton status={{ ...base, agent: agent(state) }} />))
    return el.textContent
  }
  it('a stopped agent says it stopped, one that waits says so, one at work is on it', async () => {
    expect(await label('stalled')).toBe('Your agent stopped')
    expect(await label('waiting')).toBe('Your agent waits')
    expect(await label('working')).toBe('Your agent is on it')
  })
})

describe('a merge conflict with no check (SC-09)', () => {
  it('says what the person can do instead of a disabled button', async () => {
    const s: Status = { ...base, check: null }
    await act(async () =>
      root.render(
        <MergeConflict
          host={fakeHost(s).host as unknown as Host}
          status={s}
          error={{ code: 'MERGE_CONFLICT', message: 'Conflict in a.txt' }}
        />,
      ),
    )
    expect(btn('Ask your agent to bring your commits in')).toBeNull()
    expect(text()).toContain('merge')
    expect(text()).toContain('then check again')
  })

  it("with the button, it says what the button does, and nothing of the person's own merge (D-218)", async () => {
    const message = 'main and the check conflict. Conflicting files: a.txt'
    for (const [code, button, says] of [
      ['MERGE_CONFLICT', 'Ask your agent to bring your commits in', 'merges them in its own copy'],
      ['MERGE_IN_PROGRESS', 'Ask your agent to finish the merge', 'finishes it there'],
    ]) {
      const { host, calls } = fakeHost(base, { 'iii-cloud::handoff': { id: 'h', marker: '[m]', delivered: true } })
      await act(async () =>
        root.render(<MergeConflict host={host as unknown as Host} status={base} error={{ code, message }} />),
      )
      expect(text()).toContain(`Your agent ${says}`)
      expect(text()).not.toContain('yourself')
      // What the button sends is read in the chat too: in words, of the agent's copy (D-207).
      await click(btn(button))
      const sent = calls.find((c) => c.id === 'iii-cloud::handoff')?.payload as { text: string }
      expect(sent.text).toContain("the agent's copy")
      expect(sent.text).not.toContain('worktree')
    }
  })
})

describe('a rollback that is sent (GP-10)', () => {
  const DEVID = boards['env-failed'].status.project!.environment!.id
  const open = async (write: unknown) => {
    const failed = boards['env-failed']
    const answers = {
      ...cloudAnswers({
        ...failed.cloud,
        [apiPath('/deployments/dep-16', DEVID)]: (
          failed.cloud?.[apiPath('/deployments', DEVID)] as { deployments: { id: string }[] }
        ).deployments.find((d) => d.id === 'dep-16'),
        [apiPath('/deployments/dep-16/rollback', DEVID)]: {
          target: { id: 'dep-16', number: 16, commit: '6345b96' },
          returns: ['code'],
          stays: ['data'],
          side_effects: [],
          queue: null,
        },
      }),
      'iii-cloud::api::write': write,
    }
    await mount(
      failed.status,
      ctx({ at: 'env', env: DEVID, propose: { action: 'rollback', deploy: 'dep-16' } }),
      answers as never,
    )
    for (let i = 0; i < 5; i++) await flush()
  }
  const dialogButton = () =>
    [...el.querySelectorAll('[role=dialog] button')].find((b) =>
      /^(Roll back to #16|Rolling back…)/.test(b.textContent ?? ''),
    )

  it('shows "Rolling back…" with a spinner while it is sent', async () => {
    await open(() => new Promise(() => undefined))
    await click(dialogButton())
    expect(dialogButton()?.textContent).toBe('Rolling back…')
    expect(dialogButton()?.hasAttribute('disabled')).toBe(true)
  })

  it('after a timeout it says to look at Deployments, since the rollback may have started', async () => {
    await open(() => Promise.reject(Object.assign(new Error('Invocation timeout after 60000ms'), { code: 'TIMEOUT' })))
    await click(dialogButton())
    for (let i = 0; i < 5; i++) await flush()
    expect(text()).toContain('See Deployments to check whether the rollback to #16 started')
  })
})

describe('where the page sends the person on', () => {
  it('route type is kept', () => {
    const r: Route = openDeploy(dep({ outcome: 'running' }))
    expect(r.at).toBe('deploy')
  })
})

describe("Home: another project's held deployment (SC-02, UX-06)", () => {
  const b = boards['start-moving']
  const [, billing] = b.status.running_deploys ?? []
  const uses = (h: ReturnType<typeof fakeHost>) => h.calls.filter((c) => c.id === 'iii-cloud::project::use')

  it('with no path in running_deploys the panel still names it, and a plan block is not "until you approve it"', async () => {
    const blocked = {
      ...billing,
      path: null,
      deploy: {
        ...billing.deploy,
        status: 'needs_action' as const,
        error: { stage: 'validation', worker: null, code: 'PLAN', hint: 'x', action: null },
      },
    }
    await mount({ ...b.status, running_deploys: [blocked] }, ctx({ at: 'start' }), cloudAnswers(b.cloud ?? {}))
    expect(homeCell('billing', 'dev', 'now')).toBe(`#${billing.deploy.number}`)
    expect(homeCell('billing', 'dev', 'last')).toContain(
      `iii cloud's plan blocks #${billing.deploy.number}: push a fix or cancel it.`,
    )
  })

  it('a held one opens Review plan after the switch', async () => {
    const held = {
      ...billing,
      deploy: {
        ...billing.deploy,
        status: 'needs_action' as const,
        check_id: null,
        approved_by_worker: false,
        from_console: true,
      },
    }
    const h = await mount({ ...b.status, running_deploys: [held] }, ctx({ at: 'start' }), cloudAnswers(b.cloud ?? {}))
    await click(homeOpen('billing', 'dev'))
    for (let i = 0; i < 5; i++) await flush()
    expect(uses(h).length).toBe(1)
    expect(where()).toContain('/ Review plan')
  })
})

describe('Remove says what stays (DJ-07, DJ-11)', () => {
  it('its iii-cloud/ branches stay on GitHub, and the cloud project is deleted from its Settings in iii cloud', () => {
    const t = forgetText({ unsaved: [], agent_working: false } as never, '/home/you/x')
    expect(t).toContain('iii-cloud/ branches')
    expect(t).toContain('GitHub')
    expect(t).toContain('open its Settings in iii cloud')
  })
})

describe('Sign out always asks (SC-15)', () => {
  const calls = (h: { calls: { id: string }[] }) => h.calls.filter((c) => c.id === 'iii-cloud::disconnect')
  it('nothing going: it still asks, and says what really happens', async () => {
    const h = await mount(startStatus, ctx({ at: 'start', tab: 'account' }), cloudAnswers(startCloud))
    for (let i = 0; i < 5; i++) await flush()
    await click(btn('Sign out'))
    expect(calls(h)).toHaveLength(0)
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('Deployments already in iii cloud go on')
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((x) => x.textContent === 'Sign out'))
    expect(calls(h)).toHaveLength(1)
  })

  it('an agent at work: it asks first, and Stay signs nothing out', async () => {
    const h = await mount(
      { ...startStatus, agent: agent('working') },
      ctx({ at: 'start', tab: 'account' }),
      cloudAnswers(startCloud),
    )
    for (let i = 0; i < 5; i++) await flush()
    await click(btn('Sign out'))
    expect(calls(h)).toHaveLength(0)
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('Your agent is at work')
    await click(btn('Stay'))
    expect(calls(h)).toHaveLength(0)
    await click(btn('Sign out'))
    await click([...el.querySelectorAll('[role=alertdialog] button')].find((x) => x.textContent === 'Sign out'))
    expect(calls(h)).toHaveLength(1)
  })
})

describe('a deployment that ended has a way on (SC-11)', () => {
  const settle = async () => {
    for (let i = 0; i < 5; i++) await flush()
  }
  it('a replaced one says Back to the environment and See the one that replaced it', async () => {
    const replaced = devDeploys.find((d) => d.outcome === 'replaced')!
    const cloud = cloudAnswers({ [apiPath('/deployments', DEV.id)]: devList })
    await mount(envPageStatus, ctx({ at: 'deploy', env: DEV.id, deploy: replaced.id }), cloud)
    await settle()
    expect(btn('Back to dev')).toBeTruthy()
    await click(btn('See #5'))
    await settle()
    expect(where()).toContain('Deployment #5')
  })
})

describe('Deployments rows (UX-11)', () => {
  const settle = async () => {
    for (let i = 0; i < 5; i++) await flush()
  }
  const cloud = cloudAnswers({
    [apiPath('/deployments', DEV.id)]: devList,
    [apiPath('/deployments')]: { deployments: [] },
  })

  it('a row of iii cloud that this machine has no record of links to its iii cloud page', async () => {
    await mount({ ...envPageStatus, deploys: [] }, ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    const row = [...el.querySelectorAll('li.iii-cloud-dep')].find((r) => r.textContent?.startsWith('#6'))
    expect(row?.querySelector('a[aria-label="Open deployment #6 in iii cloud"]')).not.toBeNull()
  })

  it("Roll back is the row's action on the previous live one; the stages are dots; the footer counts what shows", async () => {
    await mount(envPageStatus, ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    const row = [...el.querySelectorAll('li.iii-cloud-dep')].find((r) => r.textContent?.startsWith('#5'))
    expect(row?.querySelector('button[aria-label="Roll back to #5"]')).not.toBeNull()
    expect(row?.querySelector('.cl-pips')).not.toBeNull()
    await mount({ ...envPageStatus, deploys: [] }, ctx({ at: 'deployments', env: DEV.id }, 2), cloud)
    await settle()
    expect(text()).toContain('Showing 6 of 6')
  })
})

describe('the chat card of a failed deploy (SC-17)', () => {
  it('uses the failure title, never "Workers: failed (CODE)"', async () => {
    const { failureTitle } = await import('../FailureCard')
    const { createCloudRenderer } = await import('../cards')
    const h = fakeHost(base)
    const r = createCloudRenderer(h.host as unknown as Host)
    const message = {
      functionId: 'iii-cloud::deploy',
      input: {},
      output: { content: [], details: failedDeploy },
      createdAt: 0,
    }
    await act(async () => root.render(r.tryRenderDisplay?.(message as never)))
    await flush()
    expect(text()).toContain(failureTitle(failedDeploy))
    expect(text()).not.toMatch(/failed \([A-Z_]+\)/)
  })
})

describe('opening another environment (SC-13)', () => {
  it('says Opening <env> while the switch is under way, not a bare skeleton', async () => {
    const other = { id: 'e-staging', name: 'staging', production: false, branch: 'staging' }
    const s = {
      ...envPageStatus,
      project: { ...envPageStatus.project!, environments: [...envPageStatus.project!.environments, other] },
    }
    await mount(s, ctx({ at: 'env', env: other.id }), cloudAnswers({}))
    for (let i = 0; i < 3; i++) await flush()
    expect(text()).toContain('Opening staging…')
  })
})

describe('the check start (DJ-07)', () => {
  it('says the branch the check sends the commit to GitHub as, by the name the worktree has', async () => {
    const workspace = { ...base.project!.workspace!, branch: 'iii-cloud/ready-production-0a1b2' }
    await stage({ ...base, project: { ...base.project!, workspace }, check: null, checks: [] })
    expect(text()).toContain('to GitHub as iii-cloud/ready-production-0a1b2 so')
  })
})

describe('one stop when the newer deployment is the branch tip (UX-07)', () => {
  it('the deployment and the moved branch say it once, with one action', async () => {
    const s = boards['deploy-passed'].status
    const env = s.project!.environment!
    const tip = '1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
    const newer: Deploy = {
      ...failedDeploy,
      environment_id: env.id,
      status: 'ready',
      outcome: 'ready',
      error: null,
      check_id: 'another',
      commit: { ...failedDeploy.commit, sha: tip },
      created_at: new Date(Date.parse(s.check!.checked_at) + 60_000).toISOString(),
    }
    const status: Status = {
      ...s,
      deploys: [newer],
      project: {
        ...s.project!,
        cloud_projects: [{ id: 'cp', name: 'registry', slug: 'registry', environments: [{ ...env, head: tip }] }],
      },
    }
    await stage(status)
    expect(text()).toContain('changed after the check')
    expect(text()).not.toContain('has a commit your check')
    expect(btn('Ask your agent to bring it in')).toBeNull()
    expect(btn(`Check on top of ${tip.slice(0, 7)}`)).toBeTruthy()
  })
})

describe('the phone account menu (UX-14)', () => {
  it('Sign out has a separator above it', async () => {
    ui.narrow = true
    await board('manage-home')
    for (let i = 0; i < 5; i++) await flush()
    await click(el.querySelector('button[aria-label^="Account:"]'))
    const out = [...el.querySelectorAll('[role=menuitem]')].find((i) => i.textContent === 'Sign out')
    expect(out?.previousElementSibling?.tagName).toBe('HR')
  })
})

describe('`/` on Home', () => {
  it("focuses Home's own filter when typed inside the page, and nowhere else", async () => {
    await mount(startStatus, ctx({ at: 'start' }), cloudAnswers(startCloud))
    for (let i = 0; i < 5; i++) await flush()
    const field = el.querySelector('input[aria-label="Filter by project, folder or branch"]')
    expect(field).not.toBeNull()
    const press = async (from: Element) => {
      const e = new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true })
      await act(async () => void from.dispatchEvent(e))
      return e
    }
    expect((await press(document.body)).defaultPrevented).toBe(false)
    expect((await press(el.querySelector('header button') as Element)).defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(field)
  })
})
