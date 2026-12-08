// Manage (U5): the project's sidebar around an environment, an environment of another project, the page states (Mng9).
// The home, the phone home and the env cards are gone: the project opens on its environment.
import { describe, expect, it } from 'vitest'
import { clock } from '../asked'
import { boards } from '../fixtures'
import { agent, apiPath, base, ENV, problems, T, TEAM } from '../fixtures/base'
import { DEV, home, homeCloud, LIVE_SHA, NEW_SHA } from '../fixtures/manage'
import { shortDate } from '../model'
import type { Status } from '../types'
import {
  board,
  btn,
  byText,
  click,
  cloudAnswers,
  ctx,
  el,
  envItem,
  flush,
  lastCall,
  mount,
  place,
  row,
  text,
  ui,
  usePage,
  where,
} from './util'

usePage()

/** Lets the cloud reads land: the status, each environment's deployments, then the page's own reads. */
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const panel = (title: string) => el.querySelector(`section[aria-label="${title}"]`)
const reads = (h: Awaited<ReturnType<typeof mount>>) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => String(c.payload?.path))
const path = where
const showHome = async (status: Status, cloud = homeCloud, answers = {}) => {
  const h = await mount(status, ctx({ at: 'home' }), { ...cloudAnswers(cloud), ...answers })
  await settle()
  return h
}

describe('the sidebar', () => {
  it('lists each environment with its state line and no mark; the selected one is the page', async () => {
    await board('manage-home')
    await settle()
    const side = el.querySelector('aside[aria-label="registry"]')
    expect(side).not.toBeNull()
    expect(envItem('production')?.textContent).toBe('productionNot deployed yet')
    expect(envItem('production')?.querySelector('[aria-label=Production]')).toBeNull()
    expect(envItem('dev')?.textContent).toBe(`devLive · ${LIVE_SHA.slice(0, 7)}`)
    expect(envItem('dev')?.querySelector('[data-dot=ok]')).not.toBeNull()
    expect(envItem('dev')?.querySelector('[aria-label=Production]')).toBeNull()
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    expect(side?.textContent).toContain('Folder~/workspaces/registry')
    // The team, and who is signed in as what, are the top bar's (canvas Ov1).
    expect(el.querySelector('button[aria-label^="Team:"]')?.textContent).toBe('iteam iiiDeveloper')
  })

  it('an environment that is not selected is selected with project::use {environment_id}', async () => {
    const h = await board('manage-home')
    await click(envItem('production'))
    expect(lastCall(h.calls)).toMatchObject({
      id: 'iii-cloud::project::use',
      payload: { environment_id: ENV.id, path: '/home/you/workspaces/registry', mode: 'worktree' },
    })
    expect(envItem('production')?.getAttribute('aria-checked')).toBe('true')
  })

  it('another environment while something waits on you: the guard asks first; Stay keeps this one', async () => {
    const waiting = { ...home, agent: { ...agent('waiting_for_you') } }
    const h = await showHome(waiting)
    await click(envItem('production'))
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain(
      'Leave registry · dev while it waits for you?Your agent has a question. It keeps waiting; open it again to answer.',
    )
    await click(btn('Stay'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(false)
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    await click(envItem('production'))
    await click(btn('Open production'))
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::project::use', payload: { environment_id: ENV.id } })
  })

  it('an agent waiting on a wake it armed does not wait on you: no guard', async () => {
    const waiting = { ...home, agent: { ...agent('waiting'), waiting_for: 'the local run to end' } }
    const h = await showHome(waiting)
    await click(envItem('production'))
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::project::use', payload: { environment_id: ENV.id } })
  })

  it('reads /deployments once per environment and refresh, never more', async () => {
    const h = await board('manage-home')
    await settle()
    const deployments = () => reads(h).filter((p) => p.endsWith('/deployments'))
    expect(deployments().sort()).toEqual([apiPath('/deployments'), apiPath('/deployments', DEV.id)].sort())
    await click(envItem('dev'))
    await settle()
    expect(deployments()).toHaveLength(2)
  })

  it('no project switcher and no add row: Projects in the path is the way to open and add', async () => {
    const cp = { id: 'p2', name: 'registry-eu', slug: 'registry-eu' }
    const status = { ...base, project: { ...base.project!, cloud_projects: [base.project!.cloud_project!, cp] } }
    await mount(status, ctx({ at: 'home' }))
    expect(el.querySelector('[aria-label^="Switch project"]')).toBeNull()
    expect(byText('[role=menuitem]', 'Add a project')).toBeUndefined()
    expect(row('Add a project')).toBeUndefined()
    expect(path()).toBe('Home / registry · production')
    await click(btn('All projects'))
    expect(path()).toBe('Projects')
    expect(row('registry-eu')).toBeTruthy()
  })

  it('a narrow pane: no sidebar; the bar has the places, the project and the environment (canvas Ov3, Ov8)', async () => {
    ui.narrow = true
    await board('manage-home')
    await settle()
    expect(el.querySelector('aside')).toBeNull()
    expect(
      [...el.querySelectorAll('nav[aria-label=Location] button[aria-haspopup]')].map((b) =>
        b.getAttribute('aria-label'),
      ),
    ).toEqual(['Places', 'Project: registry. Switch project', 'Environment: dev. Switch environment'])
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    await click(btn('Places'))
    const places = [...el.querySelectorAll('[role=menu][aria-label=Places] [role=menuitemradio]')]
    expect(places.map((i) => i.textContent?.split(/\d/)[0])).toEqual([
      'Overview',
      'Check',
      'Deployments',
      'Logs',
      'Secrets & variables',
    ])
    expect(places[0].getAttribute('aria-checked')).toBe('true')
    await click(places[3])
    expect(path()).toBe('Home / registry · dev / Logs')
    // (The mock's menu stays open after a pick.)
    await click(byText('[role=menuitem]', 'All projects'))
    expect(path()).toBe('Projects')
  })
})

describe('the environment page on a phone (Phone-Env)', () => {
  it('the overview as on a wide pane, stacked (canvas Ov3): the head, Next, the deployment card, Workers, Activity', async () => {
    ui.narrow = true
    await board('manage-home')
    await settle()
    expect(el.querySelector('.iii-cloud-ovhead h2')?.textContent).toBe('registry')
    expect(el.querySelector('section[aria-label="Live now"]')).toBeNull()
    const card = el.querySelector('[aria-label="dev deployment"]')
    expect(card?.querySelector('.iii-cloud-deptile')?.textContent).toContain('Live')
    expect(card?.textContent).toMatch(/Deployment#\d+ · \w{7}/)
    expect(el.querySelector('[aria-label="Workers"]')).not.toBeNull()
    // Activity follows (the deployments are their own place); the secrets are under it.
    expect(el.querySelector('[aria-label="Activity"] .iii-cloud-depfoot')?.textContent).toContain('Secrets & variables')
    // Workers is one row on a phone (Ov3): its groups open under it.
    expect(el.querySelector('[aria-label="Workers"] .iii-cloud-workrow-head')?.textContent).toContain('up')
    expect(el.querySelector('[aria-label="Workers"] .iii-cloud-wgroups')).toBeNull()
    // Nothing draws how the environment deploys beside Next (Ov1-Ov4).
    expect(el.querySelector('section[aria-label=Next] .iii-cloud-next-aside')).toBeNull()
  })
})

describe('an environment of another project', () => {
  const billing = {
    path: '/home/you/workspaces/billing',
    repository: 'iii-hq/billing',
    cloud_project_id: 'p-billing',
    cloud_project_name: 'billing',
    environment_id: 'e-billing-dev',
    environment_name: 'dev',
    mode: 'checkout' as const,
    used_at: T(60),
  }

  it("a card for a recent project's environment says where it is; Open billing takes it up, then its environment", async () => {
    const h = await mount({ ...base, recent_projects: [billing] }, ctx({ at: 'env', env: 'e-billing-dev' }))
    expect(text()).toContain('dev is in billing')
    expect(text()).not.toContain('Not an environment of this project')
    await click(btn('Open billing'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)).toEqual([
      {
        path: '/home/you/workspaces/billing',
        cloud_project_id: 'p-billing',
        environment_id: 'e-billing-dev',
        mode: 'checkout',
      },
    ])
    expect(envItem('production')?.getAttribute('aria-checked')).toBe('true')
  })

  it('iii cloud wants a fresh sign-in: no Open, only where the environment is', async () => {
    const problem = { ...problems[0], code: 'SIGN_IN_REQUIRED' }
    const status = { ...base, check: { ...base.check!, problems: [problem] }, recent_projects: [billing] }
    const h = await mount(status, ctx({ at: 'env', env: 'e-billing-dev' }))
    expect(text()).toContain('dev is in billing')
    expect(btn('Open billing')).toBeNull()
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(false)
  })

  it('another cloud project of this folder holds it: Open it keeps the folder', async () => {
    const eu = {
      id: 'p2',
      name: 'registry-eu',
      slug: 'registry-eu',
      environments: [{ id: 'e-eu', name: 'eu', branch: 'main' }],
    }
    const status = { ...base, project: { ...base.project!, cloud_projects: [base.project!.cloud_project!, eu] } }
    const h = await mount(status, ctx({ at: 'env', env: 'e-eu' }))
    expect(text()).toContain('eu is in registry-eu')
    await click(btn('Open registry-eu'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::project::use')?.payload).toEqual({
      path: '/home/you/workspaces/registry',
      cloud_project_id: 'p2',
      environment_id: 'e-eu',
      mode: 'worktree',
    })
  })
})

describe('the environment page', () => {
  it('a check that passed on a commit dev does not serve is the next action: Review and deploy opens the check and deploy screen', async () => {
    await board('manage-home')
    await settle()
    const card = el.querySelector('section[aria-label=Next]')
    expect(card?.textContent).toContain(`${NEW_SHA.slice(0, 7)} passed the check at ${clock(T(1))}`)
    expect(card?.hasAttribute('data-wait')).toBe(true)
    await click(btn('Review and deploy'))
    expect(path()).toBe('Home / registry · dev / Check')
  })

  it('no passed-check card when the check is not ready, or dev already serves the checked commit', async () => {
    await showHome({ ...home, check: { ...home.check!, ready: false } })
    expect(text()).not.toContain('passed the check')
    await showHome({ ...home, check: { ...home.check!, commit: LIVE_SHA } })
    expect(text()).not.toContain('passed the check')
  })

  it('the header: the state, its address, as of and Refresh', async () => {
    const h = await mount(home, ctx({ at: 'env', env: DEV.id }), cloudAnswers(homeCloud))
    await settle()
    // The top bar says where (team, project, environment) and when it was read; the overview's head is its title.
    expect(path()).toBe('Home / registry · dev')
    expect(el.querySelector('header')?.textContent).toContain(`as of ${clock(home.refreshed_at!)}`)
    expect(el.querySelector('[role=toolbar]')).toBeNull()
    // The state and the address are the overview's head (canvas Ov1): the project, its repository, Visit.
    const head = el.querySelector('.iii-cloud-ovhead')
    expect(head?.querySelector('h2')?.textContent).toBe('registry')
    expect(head?.querySelector('[data-chip]')?.textContent).toBe('Live')
    expect(byText('a', 'Visit')?.getAttribute('href')).toBe('https://registry-dev.iii.cloud')
    await click(btn('Refresh'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::status').at(-1)?.payload).toEqual({ refresh: true })
  })
})

describe('the top bar and the places (canvas Ov1, Ov6, Ov7)', () => {
  it("the team menu signs out; Settings is the environment's in the console; Activity leads with this machine's check", async () => {
    const h = await board('manage-home')
    await settle()
    expect(byText('a', 'Settings')?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry/dev/config')
    expect(el.querySelector('[aria-label=Activity] .iii-cloud-acttext')?.textContent).toBe(
      `This machine · Checked ${NEW_SHA.slice(0, 7)}: passed, ready to deploy.`,
    )
    await click(el.querySelector('button[aria-label^="Team:"]'))
    await click(byText('[role=menuitem]', 'Sign out'))
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::disconnect' })
  })

  it('Deployments is a place of its own; the one going on shows its number beside it', async () => {
    await board('manage-overview-deploying')
    await settle()
    expect(row('Deployments')?.textContent).toBe('Deployments#6')
    await click(row('Deployments'))
    expect(place()).toBe('Deployments#6')
    expect(path()).toBe('Home / registry · dev / Deployments')
    expect(el.querySelectorAll('li.iii-cloud-dep').length).toBeGreaterThan(0)
  })

  it('one going on: a strip over the deployment that serves; View deployments opens the place (canvas Ov2)', async () => {
    await board('manage-overview-deploying')
    await settle()
    const strip = el.querySelector('.iii-cloud-depgoing')?.textContent ?? ''
    expect(strip).toContain('#6 In progress')
    expect(strip).toMatch(/so far · started by you at \d{1,2}:\d{2}/)
    expect(strip).toContain('dev keeps serving #')
    await click(btn('View deployments'))
    expect(place()).toBe('Deployments#6')
  })

  it("a push from elsewhere draws its progress once: in the Next card, not also in the deployment card's strip", async () => {
    await board('next-elsewhere')
    await settle()
    expect(el.querySelector('section[aria-label=Next] .iii-cloud-sbar')).not.toBeNull()
    expect(el.querySelector('.iii-cloud-depgoing')).toBeNull()
  })
})

describe('the site under its tile', () => {
  it('framed when it answers and lets itself be, else its og:image, else nothing; read once per address', async () => {
    const site = { url: 'https://registry-dev.iii.cloud', status: 200, framable: true, title: 'Registry', image: null }
    const preview = (over: object) => ({ ...cloudAnswers(homeCloud), 'iii-cloud::site::preview': { ...site, ...over } })
    const h = await mount(home, ctx({ at: 'env', env: DEV.id }), preview({}))
    await settle()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::site::preview').map((c) => c.payload)).toEqual([
      { environment_id: DEV.id },
    ])
    expect(el.querySelector('.iii-cloud-depshot iframe')?.getAttribute('src')).toBe(site.url)
    await mount(home, ctx({ at: 'env', env: DEV.id }, 2), preview({ framable: false, image: `${site.url}/card.png` }))
    await settle()
    expect(el.querySelector('.iii-cloud-depshot iframe')).toBeNull()
    expect(el.querySelector('.iii-cloud-depshot img')?.getAttribute('src')).toBe(`${site.url}/card.png`)
    // A sign-in page is not drawn, framable or not.
    await mount(home, ctx({ at: 'env', env: DEV.id }, 3), preview({ status: 401 }))
    await settle()
    expect(el.querySelector('.iii-cloud-depshot')).toBeNull()
    expect(el.querySelector('.iii-cloud-deptile')?.textContent).toContain('Live')
  })
})

describe('page states (Mng9)', () => {
  it('out of date: the worker stops answering; the page keeps what it had, locks deploys, and tries again', async () => {
    const b = boards['manage-stale']
    let down = false
    const status = () => {
      if (down) throw new Error('worker gone')
      return b.status
    }
    // `mount` hands the status to fakeHost, which reads a function on every call.
    await mount(status as unknown as Status, ctx({ at: 'env', env: DEV.id }), cloudAnswers(b.cloud ?? {}))
    await settle()
    expect((btn('Review and deploy') as HTMLButtonElement).disabled).toBe(false)
    down = true
    await click(btn('Refresh'))
    const note = byText('[role=status] b', `iii cloud isn't answering · showing what it said at ${clock(T(9))}`)
    expect(note?.parentElement?.textContent).toContain('Deploying and saves stay locked.')
    expect(el.querySelector('[data-stale]')).not.toBeNull()
    expect((btn('Review and deploy') as HTMLButtonElement).disabled).toBe(true)
    expect(el.querySelector('section[aria-label=Next]')?.textContent).toContain('passed the check')
    down = false
    await click(btn('Try again'))
    expect(text()).not.toContain("iii cloud isn't answering")
    expect((btn('Review and deploy') as HTMLButtonElement).disabled).toBe(false)
  })

  it('deleted: the project is gone in iii cloud, with the restore date and the way to the console', async () => {
    const h = await board('manage-deleted')
    await settle()
    const note = byText('[role=status] b', 'registry was deleted in iii cloud')?.parentElement
    expect(note?.getAttribute('data-variant')).toBe('alert')
    const until = shortDate(new Date(Date.UTC(2026, 11, 3, 12)).toISOString())
    expect(note?.textContent).toContain(
      `It can be restored until ${until} in the iii cloud console. Nothing can deploy to it.`,
    )
    expect(byText('a', 'Open in iii cloud')?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/deletions')
    expect(reads(h)).toEqual([`/teams/${TEAM.id}/deletions`])
  })

  it('deleted environment: its page says so; the sidebar stays', async () => {
    const status = { ...home, problems: [{ code: 'ENVIRONMENT_DELETED', message: 'gone' }] }
    const deletions = {
      deletions: [{ kind: 'environment', environment_id: DEV.id, restorable: false, restorable_until: null }],
    }
    await mount(
      status,
      ctx({ at: 'env', env: DEV.id }),
      cloudAnswers({ ...homeCloud, [`/teams/${TEAM.id}/deletions`]: deletions }),
    )
    await settle()
    const note = byText('[role=status] b', 'dev was deleted in iii cloud')?.parentElement
    expect(note?.textContent).toContain('Nothing can deploy to it.')
    expect(note?.textContent).not.toContain('restored')
    expect(panel('Live now')).toBeNull()
    expect(envItem('production')).toBeTruthy()
  })

  it('signed out: iii cloud wants a fresh sign-in; Sign in again starts the browser sign-in', async () => {
    const problem = { ...problems[0], code: 'SIGN_IN_REQUIRED' }
    const status = { ...home, check: { ...home.check!, problems: [problem] } }
    const h = await showHome(status)
    const note = byText('[role=status] b', 'Sign in to iii cloud again')?.parentElement
    expect(note?.getAttribute('data-variant')).toBe('alert')
    expect((btn('Review and deploy') as HTMLButtonElement).disabled).toBe(true)
    await click(btn('Sign in again'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::connect')).toEqual([
      { id: 'iii-cloud::connect', payload: { method: 'browser' } },
    ])
  })
})

describe('the machines, as the person: restart a group or the engine, stop, start', () => {
  const writes = (h: Awaited<ReturnType<typeof mount>>) =>
    h.calls.filter((c) => c.id === 'iii-cloud::api::write').map((c) => [c.payload?.method, c.payload?.path])
  const confirm = () => click(el.querySelector('[role=alertdialog] button'))
  const accepted = { 'iii-cloud::api::write': () => ({ status: 202, body: {} }) }

  it("a group's Restart names every worker that restarts with it, then restarts the group", async () => {
    const h = await board('manage-home', {}, accepted)
    await settle()
    await click(btn('Restart app'))
    const dialog = el.querySelector('[role=alertdialog]')
    expect(dialog?.querySelector('b')?.textContent).toBe('Restart app on dev?')
    expect(dialog?.textContent).toMatch(/restart together and read the environment's variables and secrets again/)
    expect(writes(h)).toEqual([])
    await confirm()
    await settle()
    expect(writes(h)).toEqual([['POST', apiPath('/machines/groups/app/restart', DEV.id)]])
  })

  it('the Machines menu restarts the engine and stops the environment, each asked first', async () => {
    const h = await board('manage-home', {}, accepted)
    await settle()
    await click(btn('Machines'))
    await click(btn('Restart the engine'))
    await confirm()
    await settle()
    await click(btn('Stop dev'))
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('nothing answers until you start it again')
    await confirm()
    await settle()
    expect(writes(h)).toEqual([
      ['POST', apiPath('/machines/engine/restart', DEV.id)],
      ['POST', apiPath('/machines/stop', DEV.id)],
    ])
  })

  it('a stopped environment says so and starts again from the page', async () => {
    const stopped = { ...homeCloud, [apiPath('/health', DEV.id)]: { status: 'stopped', workers: [], events: [] } }
    const h = await mount(home, ctx({ at: 'env', env: '' }), { ...cloudAnswers(stopped), ...accepted })
    await settle()
    expect(text()).toContain('dev is stopped')
    await click(btn('Start dev'))
    await confirm()
    await settle()
    expect(writes(h)).toEqual([['POST', apiPath('/machines/start', DEV.id)]])
  })

  it("iii cloud's refusal stays in the dialog", async () => {
    const refused = {
      'iii-cloud::api::write': () => {
        throw { code: 'FORBIDDEN', message: 'Production needs an Owner or Admin.' }
      },
    }
    await board('manage-home', {}, refused)
    await settle()
    await click(btn('Restart app'))
    await confirm()
    await settle()
    expect(el.querySelector('[role=alertdialog] [role=alert]')?.textContent).toContain('Owner or Admin')
  })
})
