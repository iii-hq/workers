// The shell (U1; frozen with CloudPage.tsx): the router, the step rail, the Manage sidebar, env header and tabs.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { CloudPage } from '../CloudPage'
import { boards } from '../fixtures'
import { agent, apiPath, base, ENV, earlierReady, signedOut } from '../fixtures/base'
import { cloudDeploy } from '../fixtures/manage'
import { DEV, FILE } from '../fixtures/setup'
import { hubOf } from '../hub'
import { drafts } from '../model'
import type { ChangeEvent, Status } from '../types'
import { fakeHost } from './host'
import {
  board,
  btn,
  click,
  cloudAnswers,
  ctx,
  el,
  envItem,
  flush,
  homeCell,
  homeGroup,
  homeOpen,
  mount,
  place,
  root,
  tab,
  text,
  ui,
  usePage,
  where,
} from './util'

usePage()

const main = base
const dev = { id: 'e-dev', name: 'dev', production: false, branch: 'develop' }
/** Live once, with a second environment that is not selected. */
const live: Status = {
  ...main,
  project: {
    ...main.project!,
    environments: [ENV, dev],
    checkout: { ...main.project!.checkout, not_served: [{ sha: 'a'.repeat(40), message: 'Fix the migration' }] },
  },
  deploys: [earlierReady],
}
const rail = (label: string) =>
  [...el.querySelectorAll(`aside[aria-label="${label}"] [role=row]`)].map((r) => r.getAttribute('data-step'))
const tabs = () => [...el.querySelectorAll('[role=tab]')].map((t) => t.textContent)
const fire = (h: ReturnType<typeof fakeHost>, ev: ChangeEvent) =>
  act(async () => h.handlers.get('iii::iii-cloud-ui::events::console-test')?.(ev))
/** Who is signed in: the account button's name in the frame's header; setup keeps the pane's own header line. */
const description = () =>
  el
    .querySelector('.cl-head button[aria-label^="Account:"]')
    ?.getAttribute('aria-label')
    ?.replace(/^Account: /, '') ?? el.querySelector('header [data-slot=description]')?.textContent
const path = where
const side = () => el.querySelector('aside[aria-label="registry"]')
/** The environment the sidebar marks as the page. */
const current = () =>
  envItem('production')?.getAttribute('aria-checked') === 'true'
    ? 'production'
    : envItem('dev')?.getAttribute('aria-checked') === 'true'
      ? 'dev'
      : undefined
const uses = (h: ReturnType<typeof fakeHost>) => h.calls.filter((c) => c.id === 'iii-cloud::project::use')

describe('Manage', () => {
  it("opens on Start; Open goes to the project's environment: the sidebar lists the environments, one is the page", async () => {
    const h = await mount(
      live,
      {},
      cloudAnswers({
        [apiPath('/deployments')]: { deployments: [] },
        [apiPath('/deployments', 'e-dev')]: { deployments: [] },
      }),
    )
    expect(path()).toBe('Projects')
    // No project sidebar on Projects; its column beside the cards is the machine's.
    expect(side()).toBeNull()
    await click(homeOpen('registry', 'production'))
    expect(uses(h)).toEqual([])
    // A project's places have the top bar (canvas Ov1): the team and role, the project, the environment.
    expect(description()).toBe('you@example.com · team iii')
    const top = [...el.querySelectorAll('nav[aria-label=Location] button[aria-haspopup]')].map((b) => b.textContent)
    expect(top).toEqual(['iteam iiiOwner', 'rregistry', 'production'])
    expect(place()).toBeTruthy()
    expect(current()).toContain('production')
    expect(envItem('production')?.querySelector('[aria-label=Production]')).toBeNull()
    expect(envItem('dev')?.querySelector('[aria-label=Production]')).toBeNull()
    // The state line of each environment, from iii cloud's deployments (nothing is deployed to dev).
    expect(envItem('dev')?.textContent).toContain('Not deployed yet')
    // An Owner's New environment opens the dialog; the console stays one link away inside it.
    await click(btn('New environment'))
    const link = el.querySelector('[role=dialog] a')
    expect(link?.textContent).toBe("Set it up in iii cloud's website instead (opens in a new tab)")
    expect(link?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry/production/new-environment')
  })

  it('an environment page: the path names it, no tabs, Refresh reads the status again, Secrets & variables is a page', async () => {
    const live40 = cloudDeploy(40, earlierReady.commit.sha, '', 'ready', 60, null, { current: true })
    const h = await mount(
      live,
      ctx({ at: 'home' }),
      cloudAnswers({ [apiPath('/deployments')]: { deployments: [live40] } }),
    )
    expect(current()).toContain('production')
    expect(path()).toBe('Home / registry · production')
    expect(el.querySelector('.cl-pagehead-title .cl-pill')?.textContent).toBe('Live')
    expect(el.querySelector('.cl-tabs')?.textContent).toMatch(/as of \d{1,2}:\d{2}/)
    // The scope tabs are the project's places; an environment is not one (the header's switcher is).
    expect(tabs()).not.toContain('production')
    expect(tabs()).toContain('Overview')
    expect(el.querySelector('section[aria-label="production deployment"]')).not.toBeNull()
    await click(btn('Refresh'))
    expect(h.calls.at(-1)).toEqual({ id: 'iii-cloud::status', payload: { refresh: true } })
    await click(tab('Secrets & variables'))
    expect(path()).toBe('Home / registry · production / Secrets & variables')
    expect(place()).toBe('Secrets & variables')
    // Overview in the tabs goes back to it, and the mark goes to Start.
    await click(tab('Overview'))
    expect(path()).toBe('Home / registry · production')
    await click(btn('Cloud'))
    expect(path()).toBe('Projects')
  })

  it('an environment that is not selected is selected first, once, with a skeleton until it is', async () => {
    // An environment with nothing deployed answers an empty list: only an answer says "Not deployed yet".
    const h = await mount(
      live,
      ctx({ at: 'home' }),
      cloudAnswers({ [apiPath('/deployments', 'e-dev')]: { deployments: [] } }),
    )
    await click(envItem('dev'))
    expect(uses(h).map((c) => c.payload)).toEqual([
      { path: '/home/you/workspaces/registry', environment_id: 'e-dev', mode: 'worktree' },
    ])
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    expect(el.querySelector('section[aria-label="Live now"]')).toBeNull()
    const project = { ...live.project!, environment: { ...dev, manifest: null, url: null } }
    await fire(h, { kind: 'project', id: 'p1', terminal: true, summary: '', record: project })
    expect(path()).toBe('Home / registry · dev')
    expect(el.querySelector('[aria-label="Deployment"]')?.textContent).toContain('Not deployed yet')
    expect(uses(h)).toHaveLength(1)
  })

  it('a button of another tab leads where it says, also the first one after the console loads again (D-182)', async () => {
    // What this pane keeps of the last button it followed, before the person moved on by themself.
    ui.panes['iii-cloud:context:t'] = `${performance.timeOrigin}:1`
    ui.panes['iii-cloud:route:t'] = { at: 'env', env: ENV.id }
    const pressed = async () => {
      await act(async () => root.render(null))
      await mount(base, ctx({ at: 'deploy', env: ENV.id }, 1))
    }
    await pressed()
    expect(where()).toBe('Home / registry · production')
    // The console loaded again, and an older one counts from 1 again.
    const load = vi.spyOn(performance, 'timeOrigin', 'get').mockReturnValue(performance.timeOrigin + 5000)
    await pressed()
    expect(where()).toBe('Home / registry · production / Check')
    load.mockRestore()
  })

  it('a button that mounts the pane on another environment opens that one (D-356)', async () => {
    // The pane was on production, what is read of it is there already, and "Take it to production" leads to another.
    const h = await mount(live, ctx({ at: 'env', env: ENV.id }, 1))
    ui.panes['iii-cloud:context:t'] = `${performance.timeOrigin}:1`
    ui.panes['iii-cloud:route:t'] = { at: 'env', env: ENV.id }
    await act(async () => root.render(null))
    await act(async () =>
      root.render(
        <CloudPage
          host={h.host}
          panelSide="right"
          tabId="t"
          onRequestClose={() => undefined}
          {...ctx({ at: 'env', env: 'e-dev' }, 2)}
        />,
      ),
    )
    expect(uses(h).map((c) => c.payload)).toEqual([
      { path: '/home/you/workspaces/registry', environment_id: 'e-dev', mode: 'worktree' },
    ])
    expect(text()).not.toContain('was opened in another tab')
  })

  it('a stored env route restored on mount whose env is not selected opens the selected one, with no project::use', async () => {
    ui.panes['iii-cloud:route:t'] = { at: 'env', env: 'e-dev' }
    const h = await mount(live)
    expect(current()).toContain('production')
    expect(uses(h)).toEqual([])
  })

  it('the connection drops while a dialog holds a draft: the pane stays and says so in place (N1)', async () => {
    const draft = Symbol('draft')
    ui.panes['iii-cloud:route:t'] = { at: 'env', env: ENV.id }
    const out = { ...main, connection: signedOut }
    // Without a draft the pane goes to where signing in starts.
    await mount(out)
    expect(text()).not.toContain('What you typed is still here')
    drafts.add(draft)
    try {
      await mount(out)
      expect(text()).toContain('You were signed out of iii cloud')
      expect(text()).toContain('What you typed is still here')
    } finally {
      drafts.delete(draft)
    }
  })

  it('a project event of another environment (another screen, an agent) moves nothing here (D-226)', async () => {
    const h = await mount({ ...live, agent: agent('working') }, ctx({ at: 'env', env: ENV.id }))
    const before = h.called.mock.calls.length
    const project = { ...live.project!, environment: { ...dev, manifest: null, url: null } }
    await fire(h, { kind: 'project', id: 'p1', terminal: true, summary: '', record: project })
    expect(path()).toBe('Home / registry · production')
    expect(uses(h)).toEqual([])
    // Home's list has the other one: the status is read again, for where this screen is.
    const read = h.called.mock.calls.slice(before).filter((c) => c[0] === 'iii-cloud::status')
    expect(read.map((c) => c[1])).toEqual([{ _screen: ENV.id }])
  })

  it('a pane left on an environment lands on the one another pane of this tab opened since, and says so', async () => {
    let st = live
    const h = await mount(() => st, ctx({ at: 'env', env: ENV.id }))
    st = { ...live, project: { ...live.project!, environment: { ...dev, manifest: null, url: null } } }
    await act(async () => {
      hubOf(h.host).used('e-dev')
      await hubOf(h.host).refresh(false)
    })
    expect(path()).toBe('Home / registry · dev')
    expect(el.querySelector('.iii-cloud-skeleton')).toBeNull()
    expect(uses(h)).toEqual([])
    expect(text()).toContain('dev was opened in another tab or window.')
    // Said once (board Ov18's success note): Dismiss takes it away.
    await click(btn('Dismiss'))
    expect(text()).not.toContain('was opened in another tab')
  })

  it("a narrow pane: no sidebar; the environments are in the bar's one switcher, and the mark leads to Projects", async () => {
    ui.narrow = true
    await mount(live, ctx({ at: 'env', env: ENV.id }))
    expect(el.querySelector('aside')).toBeNull()
    await click(el.querySelector('nav[aria-label=Location] button'))
    expect(envItem('production')?.getAttribute('aria-checked')).toBe('true')
    expect(envItem('dev')).not.toBeNull()
    await click(el.querySelector('.cl-mark'))
    expect(path()).toBe('Projects')
  })

  it('a narrow pane: New environment is in the environment menu, which says each state in words', async () => {
    ui.narrow = true
    await mount(
      live,
      ctx({ at: 'env', env: ENV.id }),
      cloudAnswers({
        [apiPath('/deployments')]: { deployments: [] },
        [apiPath('/deployments', 'e-dev')]: { deployments: [] },
      }),
    )
    await flush()
    await click(el.querySelector('nav[aria-label=Location] button'))
    await click(btn('New environment'))
    expect(el.querySelector('[role=dialog]')).not.toBeNull()
    for (const name of ['production', 'dev']) expect(envItem(name)?.textContent).toMatch(/Not deployed yet$/)
  })

  it('the header description is who is signed in, on Home and on setup too; a project’s places say it in the team menu', async () => {
    const places: { at: string; env?: string; adding?: boolean }[] = [
      { at: 'start' },
      { at: 'home' },
      { at: 'env', env: ENV.id },
      { at: 'deploy', env: ENV.id },
      { at: 'secrets', env: ENV.id },
      { at: 'setup' },
      { at: 'setup', adding: true },
    ]
    // A project's places say it in the top bar's team menu instead (canvas Ov1).
    for (const [i, at] of places.entries()) {
      await mount(live, ctx(at, i + 1))
      const inProject = at.at !== 'start' && at.at !== 'setup'
      expect(description()).toBe('you@example.com · team iii')
      if (inProject) expect(el.querySelector('button[aria-label^="Team:"]')?.textContent).toBe('iteam iiiOwner')
    }
  })

  it('signed out with a project in use: Start, with the way to sign in', async () => {
    const h = await mount({ ...live, connection: signedOut }, ctx({ at: 'home' }))
    expect(path()).toBe('Projects')
    expect(description()).toBe('Not signed in')
    await click(btn('Sign in with your browser'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::connect')).toEqual([
      { id: 'iii-cloud::connect', payload: { method: 'browser' } },
    ])
  })

  it('a switch the worker refuses goes back to the selected environment and says why', async () => {
    const gone = Object.assign(new Error('gone'), { code: 'ENVIRONMENT_DELETED' })
    await mount(live, ctx({ at: 'env', env: 'e-dev' }), { 'iii-cloud::project::use': gone })
    expect(text()).toContain('That environment no longer exists in iii cloud.')
    expect(current()).toContain('production')
  })

  it('an environment in no project of this machine is an empty state with the way to Projects', async () => {
    const h = await mount(live, ctx({ at: 'env', env: 'nope' }), cloudAnswers({}))
    expect(text()).toContain("iii cloud doesn't show this environment")
    expect(uses(h)).toEqual([])
    // No Home button in the sidebar: the empty state's own action goes home.
    expect(el.querySelector('aside button[aria-label="Home"]')).toBeNull()
    await click(btn('Back to Home'))
    expect(path()).toBe('Projects')
  })

  it('a new panels.open re-navigates; old contexts land on the environment, its secrets or a deployment', async () => {
    const h = fakeHost(live)
    const at = async (id: number, context: unknown) => {
      await act(async () => root.render(<CloudPage host={h.host} panelSide="left" tabId="t" {...ctx(context, id)} />))
      await flush()
    }
    await at(1, { at: 'home' })
    expect(path()).toBe('Home / registry · production')
    await at(1, { at: 'home' })
    expect(path()).toBe('Home / registry · production')
    await at(2, { tab: 'secrets' })
    expect(path()).toBe('Home / registry · production / Secrets & variables')
    expect(text()).toContain('Secrets & variables')
    await at(3, { tab: 'deploys', deployId: earlierReady.id })
    expect(path()).toBe(`Home / registry · production / Deployment #${earlierReady.number}`)
    expect(text()).toContain('Deployment #40 is live')
  })

  it('Deploy to production opens the check and deploy screen of the environment', async () => {
    // With nothing the check is holding the person for, the folder's commits are the next action.
    const h = await mount({ ...live, check: null }, ctx({ at: 'env', env: ENV.id }))
    await click(btn('Deploy to production'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::check')).toHaveLength(1)
    expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({ run: true, from_page: true })
    expect(path()).toBe('Home / registry · production / Check')
    // One screen, no step rail: the header says the next thing to do.
    expect(rail('Deploy steps')).toEqual([])
    expect(el.querySelector('.iii-cloud-cs-verdict > span')?.textContent).toBe('Check main for production')
  })

  it('Add a project opens the confirmation in add mode, at the folder; Cancel comes back to Start', async () => {
    const h = await mount(live, ctx({ at: 'start' }))
    await click(btn('Add a project'))
    expect(el.querySelector('aside[aria-label="Setup steps"]')).toBeNull()
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Add a project')
    expect(el.querySelector('.iii-cloud-add-steps')).not.toBeNull()
    expect(text()).not.toContain('Choose how to start')
    await click(btn('Back to Projects'))
    expect(path()).toBe('Projects')
    expect(uses(h)).toEqual([])
  })
})

describe('no deploy pill in the path bar (no board has one; Projects says which project needs the person)', () => {
  const pills = () => [...el.querySelectorAll('[role=toolbar] button[aria-busy]')]

  it.each([
    'manage-overview-deploying',
    'setup-check-deploying',
    'start-deploying',
    'manage-overview-moving',
  ] as const)('%s: the bar has the place and "as of", no deploy button', async (id) => {
    await board(id)
    expect(pills()).toEqual([])
    expect(el.querySelector('[role=toolbar]')?.textContent ?? '').not.toMatch(/deploying #|needs you/i)
  })

  it('the Manage sidebar: the env deploying has a live dot and "Deploying #6"', async () => {
    await board('manage-overview-deploying')
    const env = envItem('dev')
    expect(env?.textContent).toBe('devDeploying #6')
    expect(env?.querySelector('[data-dot]')?.getAttribute('data-pulse')).toBe('')
  })
})

describe('Start: the project in use with a deploy going on', () => {
  it('the row says Deploying, what runs and for how long; the row opens the environment', async () => {
    await board('start-deploying')
    expect(homeCell('registry', 'production', 'now')).toBe('#6')
    expect(homeCell('registry', 'production', 'last')).toMatch(/^starting the workers · \d+ min so far$/)
    expect(btn('Follow deploy')).toBeNull()
    await click(homeOpen('registry', 'production'))
    expect(path()).toBe('Home / registry · production')
  })
})

describe("every project's deploys going on (running_deploys)", () => {
  const uses = (h: ReturnType<typeof fakeHost>) =>
    h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)
  const confirmLeave = async () => {
    const ok = [...el.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent?.startsWith('Open '))
    if (ok) await click(ok)
  }

  it("another project's held deployment: its row says Needs you and names the deployment", async () => {
    const b = boards['start-moving']
    const [, billing] = b.status.running_deploys ?? []
    const held = { ...billing, deploy: { ...billing.deploy, status: 'needs_action' as const } }
    await mount({ ...b.status, running_deploys: [held] }, b.context ? ctx(b.context) : {}, cloudAnswers(b.cloud ?? {}))
    expect(homeCell('billing', 'dev', 'now')).toBe('#8')
    expect(homeCell('billing', 'dev', 'last')).toMatch(/^iii cloud holds #8 until you approve it\. · since /)
  })

  it('the project in use: a held deployment of another environment says Needs you on its row, naming both', async () => {
    const b = boards['start-moving']
    const other = { id: 'e-staging', name: 'staging', production: false, branch: 'staging' }
    const withOther = {
      ...b.status,
      project: { ...b.status.project!, environments: [...b.status.project!.environments, other] },
    }
    const [here, billing] = b.status.running_deploys ?? []
    const held = {
      ...here,
      environment_name: other.name,
      deploy: { ...here.deploy, environment_id: other.id, status: 'needs_action' as const },
    }
    await mount({ ...withOther, running_deploys: [held, billing] }, ctx({ at: 'start' }), cloudAnswers(b.cloud ?? {}))
    expect(homeCell('registry', other.name, 'now')).toBe(`#${here.deploy.number}`)
    expect(homeCell('registry', other.name, 'last')).toContain(
      `iii cloud holds #${here.deploy.number} until you approve it.`,
    )
  })

  it('All projects carries a warn dot while a held deployment is not on the screen, and not for a running one', async () => {
    const b = boards['start-moving']
    const [here, billing] = b.status.running_deploys ?? []
    const held = { ...billing, deploy: { ...billing.deploy, status: 'needs_action' as const } }
    const crumb = () => el.querySelector('button.cl-mark')
    await mount(
      { ...b.status, running_deploys: [here, held] },
      ctx({ at: 'env', env: '' }),
      cloudAnswers(b.cloud ?? {}),
    )
    expect(crumb()?.getAttribute('aria-label')).toBe('Cloud, all projects. A deployment needs you')
    expect(crumb()?.querySelector('[data-tone=warn]')).not.toBeNull()
    await mount(
      { ...b.status, running_deploys: [here, billing] },
      ctx({ at: 'env', env: '' }),
      cloudAnswers(b.cloud ?? {}),
    )
    expect(crumb()?.getAttribute('aria-label')).toBe('Cloud, all projects')
    expect(crumb()?.querySelector('.cl-dot')).toBeNull()
  })

  it('a deployment held here: the crumb dot shows on every screen but its own deploy follow and its environment home', async () => {
    const b = boards['manage-overview-deploying']
    const held = { ...b.status.deploys[0], status: 'needs_action' as const }
    const other = { ...(b.status.deploys[1] ?? held), id: 'd-other', number: 3, status: 'ready' as const }
    const status = { ...b.status, deploys: [held, ...(b.status.deploys[1] ? b.status.deploys.slice(1) : [other])] }
    const dot = () => el.querySelector('button.cl-mark [data-tone=warn]')
    let n = 10
    const at = async (route: unknown) => {
      await mount(status, ctx(route, n++), cloudAnswers(b.cloud ?? {}))
      await flush()
    }
    await at({ at: 'deploy', env: held.environment_id })
    expect(dot()).not.toBeNull()
    await at({ at: 'secrets', env: held.environment_id })
    expect(dot()).not.toBeNull()
    await at({ at: 'env', env: held.environment_id, deploy: other.id })
    expect(dot()).not.toBeNull()
    await at({ at: 'env', env: held.environment_id })
    expect(dot()).toBeNull()
    await at({ at: 'deploy', env: held.environment_id, deploy: held.id })
    expect(dot()).toBeNull()
    // Its own record says it already.
    await at({ at: 'env', env: held.environment_id, deploy: held.id })
    expect(dot()).toBeNull()
  })

  it('a phone: screens whose back goes to the environment get their own control to Projects while something waits', async () => {
    const b = boards['manage-overview-deploying']
    const held = { ...b.status.deploys[0], status: 'needs_action' as const }
    ui.narrow = true
    await mount(
      { ...b.status, deploys: [held] },
      ctx({ at: 'secrets', env: held.environment_id }),
      cloudAnswers(b.cloud ?? {}),
    )
    // The mark carries the dot, and its way to Projects says why (canvas b10).
    expect(el.querySelector('button.cl-mark [data-tone=warn]')).not.toBeNull()
    await click(el.querySelector('button[aria-label="Cloud, all projects. A deployment needs you"]'))
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe('Projects')
  })

  it("Home: a running deployment and a held one on the same project: each environment's row says its own, Needs you first", async () => {
    const b = boards['start-moving']
    const other = { id: 'e-staging', name: 'staging', production: false, branch: 'staging' }
    const withOther = {
      ...b.status,
      project: { ...b.status.project!, environments: [...b.status.project!.environments, other] },
    }
    const [here] = b.status.running_deploys ?? []
    const held = {
      ...here,
      environment_name: other.name,
      deploy: { ...here.deploy, id: 'd-h', number: 5, environment_id: other.id, status: 'needs_action' as const },
    }
    await mount({ ...withOther, running_deploys: [here, held] }, ctx({ at: 'start' }), cloudAnswers(b.cloud ?? {}))
    expect(homeCell('registry', 'staging', 'last')).toContain('iii cloud holds #5 until you approve it.')
    expect(homeCell('registry', 'production', 'now')).toBe('#6')
    expect([...(homeGroup('registry')?.querySelectorAll('.cl-envchip-name') ?? [])].map((x) => x.textContent)).toEqual([
      'staging',
      'production',
    ])
  })

  it('Start: every row with a deploy going on says it; Open on another project takes it up first', async () => {
    const h = await board('start-moving')
    expect(homeCell('registry', 'production', 'last')).toMatch(/^starting the workers · /)
    expect(homeCell('billing', 'dev', 'last')).toMatch(/^starting the workers · /)
    await click(homeOpen('billing', 'dev'))
    await confirmLeave()
    await flush()
    expect(uses(h)).toEqual([
      {
        path: '/home/you/workspaces/billing',
        cloud_project_id: 'p-billing',
        environment_id: 'e-billing-dev',
        mode: 'checkout',
      },
    ])
  })
})

describe('the hand-over between places, end to end', () => {
  const calls = (h: ReturnType<typeof fakeHost>, ...ids: string[]) =>
    h.calls.filter((c) => ids.includes(c.id)).map((c) => c.id)
  const settle = async () => {
    for (let i = 0; i < 5; i++) await flush()
  }

  it('first time: Confirm takes the project up, checks nothing, then opens the environment', async () => {
    const b = boards['setup-existing']
    // The worker takes the project up on project::use: the status carries its environment from then on.
    let used = false
    const status = (() =>
      used
        ? {
            ...b.status,
            project: {
              ...b.status.project!,
              workspace: { mode: 'worktree' as const, path: '~/workspaces/registry-iii-cloud', branch: 'b' },
              environment: { ...DEV, manifest: FILE, url: null },
              environments: [DEV],
            },
          }
        : b.status) as unknown as Status
    const h = await mount(status, ctx(b.context), {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::project::use': () => {
        used = true
        return {}
      },
    })
    // An older pick (a refused Change picked another file) must not outlive this Confirm.
    hubOf(h.host).setPickedManifest(DEV.id, 'api/old-pick.yaml')
    await click(el.querySelector('button[data-variant=primary]'))
    await settle()
    expect(hubOf(h.host).pickedManifest(DEV.id)).not.toBe('api/old-pick.yaml')
    expect(calls(h, 'iii-cloud::project::use', 'iii-cloud::check')).toEqual(['iii-cloud::project::use'])
    expect(hubOf(h.host).pickedManifest(DEV.id)).toBe(FILE)
    expect(path()).toBe('Home / registry · dev')
  })

  it('the Deploy screen: its tab returns to the environment', async () => {
    await board('deploy-follow-live')
    await click(tab('Overview'))
    expect(path()).toBe('Home / registry · dev')
  })

  it('one count and one source label: the environment card and the Deploy screen say the same', async () => {
    const b = boards['deploy-problems']
    // The card says "N things need you"; the screen counts the same: the "You N" of its problems, and the values iii cloud
    // needs as one more thing (the title says them).
    const count = (s: string | null | undefined) => /^(\d+) (?:things?|values?) /.exec(s ?? '')?.[1]
    const onScreen = () =>
      String(
        Number(
          /You (\d+)/.exec(el.querySelector('[role=region][aria-label="Problems"]')?.textContent ?? '')?.[1] ?? 0,
        ) +
          (/values? iii cloud doesn't have yet/.test(
            el.querySelector('.iii-cloud-cs-verdict > span')?.textContent ?? '',
          )
            ? 1
            : 0),
      )
    const ws = b.status.project!.workspace!
    const status = {
      ...b.status,
      project: { ...b.status.project!, workspace: { ...ws, source: 'iii-cloud/ready-dev' } },
    }
    // A first deploy: both read the same values (nothing a file can fill here), so the counts are the same list.
    const answers = {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::values': {
        environment_id: status.project?.environment?.id,
        environment: 'dev',
        manifest: 'api/worker-compose-prod.yaml',
        read_from: 'workspace',
        cloud: 'read',
        save: 'ok',
        items: [],
      },
    }
    await mount(status, ctx({ at: 'deploy', env: '' }), answers)
    const onDeploy = onScreen()
    expect(Number(onDeploy)).toBeGreaterThan(0)
    expect(text()).not.toContain('iii-cloud/ready-')
    await mount(status, ctx({ at: 'env', env: '' }, 2), answers)
    await settle()
    expect(
      count(
        text()
          .replace(/as of \d+:\d\d/g, ' ')
          .match(/\d+ things? needs? you/)?.[0],
      ),
    ).toBe(onDeploy)
    expect(text()).not.toContain('iii-cloud/ready-')
  })

  it("the Deploy screen's values card: All names opens the secrets page", async () => {
    const b = boards['deploy-problems']
    const values = {
      environment_id: b.status.project?.environment?.id,
      environment: 'dev',
      manifest: 'api/worker-compose-prod.yaml',
      read_from: 'workspace',
      cloud: 'read',
      save: 'ok',
      items: [{ name: 'FILLED', need: 'required', in_cloud: 'set', suggestions: [] }],
    }
    await mount(b.status, b.context ? ctx(b.context) : {}, { 'iii-cloud::values': values })
    await click(btn('All names'))
    expect(path()).toBe('Home / registry · dev / Secrets & variables')
  })

  it("a failed deployment's record: Fix with your agent hands off, and the record stays", async () => {
    const h = await board('manage-deploys-failed')
    await settle()
    expect(el.querySelector('.iii-cloud-failure .cl-pagehead')).not.toBeNull()
    await click(btn('Fix with your agent'))
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-2',
    })
    expect(path()).toBe('Home / registry · dev / #2')
  })

  it("a failed deployment's record: the Deployments tab (selected there) and the way back both go to the list", async () => {
    await board('manage-deploys-failed')
    await settle()
    expect(tab('Deployments')?.getAttribute('aria-selected')).toBe('true')
    await click(tab('Deployments'))
    await settle()
    expect(path()).toBe('Home / registry · dev / Deployments')
    expect(el.querySelector('.iii-cloud-failure')).toBeNull()
  })

  it("a failed deployment's record has a visible way back to the list", async () => {
    await board('manage-deploys-failed')
    await settle()
    await click(btn('Deployments'))
    await settle()
    expect(path()).toBe('Home / registry · dev / Deployments')
  })

  it('chat cards open routes that exist: the check, the secrets page, a deployment followed, a deployment recorded', async () => {
    const env = ENV.id
    const routes: [unknown, RegExp][] = [
      [{ at: 'deploy', env }, /production \/ Check$/],
      [{ at: 'secrets', env }, /production \/ Secrets & variables$/],
      [{ at: 'deploy', env, deploy: earlierReady.id }, /production \/ Check$/],
      [{ at: 'env', env, deploy: earlierReady.id }, /production \/ Deployment #40$/],
    ]
    for (const [i, [route, shown]] of routes.entries()) {
      await mount(live, ctx(route, i + 1), cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }))
      await settle()
      expect(path()).toMatch(shown)
      expect(text()).not.toContain("iii cloud doesn't show this environment")
    }
  })
})

describe('the sidebar line, boards Next2 and Next4', () => {
  it('says a push deploys, and names the workers that keep restarting in the first 10 minutes', async () => {
    const { setRestarting } = await import('../watched')
    const b = boards['next-elsewhere']
    await mount(b.status, b.context ? ctx(b.context) : {}, cloudAnswers(b.cloud ?? {}))
    await flush()
    expect(text()).toContain('Deploying #8, a push')
    const w = boards['next-watching']
    await mount(w.status, w.context ? ctx(w.context) : {}, cloudAnswers(w.cloud ?? {}))
    await flush()
    act(() => setRestarting(w.status.project?.environment?.id ?? '', ['search']))
    await flush()
    expect(text()).toContain('Live, search restarting')
  })
})
