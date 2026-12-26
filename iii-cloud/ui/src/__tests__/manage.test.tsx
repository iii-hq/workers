// Manage (U5): the project's sidebar around an environment, an environment of another project, the page states (Mng9).
// The home, the phone home and the env cards are gone: the project opens on its environment.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { clock, shortDate } from '../asked'
import { boards } from '../fixtures'
import { agent, apiPath, base, ENV, failedDeploy, pr, problems, T, TEAM } from '../fixtures/base'
import { DEV, home, homeCloud, LIVE_SHA, NEW_SHA } from '../fixtures/manage'
import { drafts, EVENTS_FN } from '../model'
import type { Check, Deploy, Status } from '../types'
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
  tab,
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
    // The project's places are the scope tabs under the header, not a sidebar.
    expect(el.querySelector('aside')).toBeNull()
    expect([...el.querySelectorAll('.cl-tabs [role=tab]')].map((t) => t.firstChild?.textContent)).toEqual([
      'Overview',
      'Check',
      'Deployments',
      'Logs',
      'Machines',
      'Resources',
      'Secrets & variables',
      'Activity',
      'Settings',
    ])
    expect(place()).toBe('Overview')
    expect(envItem('production')?.textContent).toBe('productionNot deployed yet')
    expect(envItem('production')?.querySelector('[aria-label=Production]')).toBeNull()
    expect(envItem('dev')?.textContent).toBe(`devLive · ${LIVE_SHA.slice(0, 7)}`)
    expect(envItem('dev')?.querySelector('[data-dot=ok]')).not.toBeNull()
    expect(envItem('dev')?.querySelector('[aria-label=Production]')).toBeNull()
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    // The team, and who is signed in as what, are the top bar's (canvas Ov1).
    expect(el.querySelector('button[aria-label^="Team:"]')?.textContent).toBe('iteam iiiDeveloper')
  })

  it('the Overview holds the folder (canvas b03): the path, and the agent copy with its path; Settings does not (DJ-09)', async () => {
    await board('manage-home')
    await settle()
    const folder = panel('Folder')?.textContent ?? ''
    expect(folder).toContain('Path~/workspaces/registry')
    expect(folder).toContain('works in a copy')
    expect(folder).toContain('~/workspaces/registry-iii-cloud')
    await click(tab('Settings'))
    expect(path()).toBe('Home / registry · dev / Settings')
    expect(panel('Folder')).toBeNull()
    // Settings in iii cloud is its link (the console owns what the worker does not change).
    expect(byText('a', 'Settings in iii cloud')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/registry/dev/config',
    )
  })

  it("Activity is a place of its own, with this machine's check first", async () => {
    await board('manage-home')
    await settle()
    await click(tab('Activity'))
    expect(path()).toBe('Home / registry · dev / Activity')
    const row = el.querySelector('[aria-label=Activity] li')
    expect(row?.querySelector('.cl-ov-title')?.textContent).toBe(
      `Checked ${NEW_SHA.slice(0, 7)}: passed, ready to deploy.`,
    )
    expect(row?.querySelector('.cl-stamp')?.textContent).toBe('Check')
    expect(row?.querySelector('.cl-ov-when')?.textContent).toContain('This machine')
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
    // Something that waits is not lost by opening: only a typed value asks.
    const typed = Symbol('draft')
    drafts.add(typed)
    await click(envItem('production'))
    drafts.delete(typed)
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain(
      'Leave registry · dev with something not saved?What you typed is not saved, and is lost if you open production.',
    )
    await click(btn('Stay'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(false)
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    await click(envItem('production'))
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::project::use', payload: { environment_id: ENV.id } })
  })

  it('an agent that is observing does not wait on you: no guard', async () => {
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
    await click(btn('Cloud'))
    expect(path()).toBe('Projects')
    expect(row('registry-eu')).toBeTruthy()
  })

  it('a narrow pane: the bar has the mark, one switcher for the project and the environment, the bell and the account; the tabs scroll (canvas b11)', async () => {
    ui.narrow = true
    await board('manage-home')
    await settle()
    expect(el.querySelector('aside')).toBeNull()
    expect(
      [...el.querySelectorAll('nav[aria-label=Location] button[aria-haspopup]')].map((b) =>
        b.getAttribute('aria-label'),
      ),
    ).toEqual(['Project: registry. Environment: dev. Switch'])
    expect(el.querySelector('.cl-head button[aria-label^="Alerts"]')).not.toBeNull()
    expect(el.querySelector('.cl-head button[aria-label^="Account"]')).not.toBeNull()
    await click(el.querySelector('nav[aria-label=Location] button'))
    expect(envItem('dev')?.getAttribute('aria-checked')).toBe('true')
    expect(place()).toBe('Overview')
    await click(tab('Logs'))
    expect(path()).toBe('Home / registry · dev / Logs')
    expect(place()).toBe('Logs')
    // The mark is the way Home on a phone too.
    await click(el.querySelector('.cl-mark'))
    expect(path()).toBe('Projects')
  })
})

describe('the environment page on a phone (Phone-Env)', () => {
  it('the overview as on a wide pane, stacked (canvas Ov3): the head, Next, the deployment card, Workers, Activity', async () => {
    ui.narrow = true
    await board('manage-home')
    await settle()
    expect(el.querySelector('.cl-ov-home > .cl-pagehead h2')?.textContent).toBe('registry')
    expect(el.querySelector('.cl-pagehead-title .cl-pill')?.textContent).toBe('Live')
    expect(el.querySelector('section[aria-label="Live now"]')).toBeNull()
    // The strip of KPIs and the Next panel are the head's neighbours (the stylesheet puts Next first on a phone).
    expect(el.querySelector('.cl-ov-home > .cl-kpis')).not.toBeNull()
    expect(el.querySelector('.cl-ov-home > .cl-ov-next section[aria-label=Next]')).not.toBeNull()
    const card = el.querySelector('[aria-label="dev deployment"]')
    expect(card?.textContent).toMatch(/Deployment#\d+ · \w{7}/)
    // Workers is a table that stacks its rows on a phone (a row per group); Activity follows.
    expect(el.querySelector('[aria-label="Workers"] table[data-stack] tbody tr')).not.toBeNull()
    expect(el.querySelector('[aria-label="Activity"]')?.textContent).toContain('The newest entries')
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

  it('a kept sign-in record on a connected page does not hide Open', async () => {
    const problem = { ...problems[0], code: 'SIGN_IN_REQUIRED' }
    const status = { ...base, check: { ...base.check!, problems: [problem] }, recent_projects: [billing] }
    const h = await mount(status, ctx({ at: 'env', env: 'e-billing-dev' }))
    expect(text()).toContain('dev is in billing')
    // A kept SIGN_IN_REQUIRED on a connected page is a leftover (the worker drops it): Open stays.
    expect(btn('Open billing')).toBeTruthy()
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
    expect(el.querySelector('.cl-tabs')?.textContent).toContain(`as of ${clock(home.refreshed_at!)}`)
    expect(el.querySelector('[role=toolbar]')).toBeNull()
    // The state and the address are the overview's head (canvas Ov1): the project, its repository, Visit.
    const head = el.querySelector('.cl-ov-home > .cl-pagehead')
    expect(head?.querySelector('h2')?.textContent).toBe('registry')
    expect(head?.querySelector('.cl-pill')?.textContent).toBe('Live')
    expect(byText('a', 'Visit')?.getAttribute('href')).toBe('https://registry-dev.iii.cloud')
    await click(btn('Refresh'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::status').at(-1)?.payload).toEqual({ refresh: true })
  })
})

describe('the team menu (GP-16)', () => {
  it('says one line why the other teams are not choices', async () => {
    await board('manage-home')
    await settle()
    await click(el.querySelector('button[aria-label^="Team:"]'))
    expect(text()).toContain('A project stays in its team')
  })
})

describe('the top bar and the places (canvas Ov1, Ov6, Ov7)', () => {
  it("the team menu signs out; Settings is the environment's in the console; Activity leads with this machine's check", async () => {
    const h = await board('manage-home')
    await settle()
    expect(el.querySelector('[aria-label=Activity] .cl-ov-title')?.textContent).toBe(
      `Checked ${NEW_SHA.slice(0, 7)}: passed, ready to deploy.`,
    )
    // Open in iii cloud is the header's: this environment's page in the console.
    expect(byText('a', 'Open in iii cloud')?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry/dev')
    await click(el.querySelector('button[aria-label^="Account:"]'))
    await click(byText('[role=menuitem]', 'Sign out'))
    // Sign out always asks, and says what it does.
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('Sign out of iii cloud?')
    await click(el.querySelector('[role=alertdialog] button'))
    expect(lastCall(h.calls)).toMatchObject({ id: 'iii-cloud::disconnect' })
  })

  it('Deployments is a place of its own; the one going on shows its number beside it', async () => {
    await board('manage-overview-deploying')
    await settle()
    expect(tab('Deployments')?.textContent).toBe('Deployments#6')
    await click(tab('Deployments'))
    expect(place()).toBe('Deployments')
    expect(path()).toBe('Home / registry · dev / Deployments')
    expect(el.querySelectorAll('li.iii-cloud-dep').length).toBeGreaterThan(0)
  })

  it('one going on: a strip over the deployment that serves; View deployments opens the place (canvas Ov2)', async () => {
    await board('manage-overview-deploying')
    await settle()
    const strip = el.querySelector('.cl-ov-going')?.textContent ?? ''
    expect(strip).toContain('#6 In progress')
    expect(strip).toMatch(/so far · started by you at \d{1,2}:\d{2}/)
    expect(strip).toContain('dev keeps serving #')
    await click(btn('View deployments'))
    expect(place()).toBe('Deployments')
  })

  it("a push from elsewhere draws its progress once: in the Next card, not also in the deployment card's strip", async () => {
    await board('next-elsewhere')
    await settle()
    expect(el.querySelector('section[aria-label=Next] .iii-cloud-sbar')).not.toBeNull()
    expect(el.querySelector('.cl-ov-going')).toBeNull()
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
    expect(el.querySelector('.cl-ov-shot iframe')?.getAttribute('src')).toBe(site.url)
    await mount(home, ctx({ at: 'env', env: DEV.id }, 2), preview({ framable: false, image: `${site.url}/card.png` }))
    await settle()
    expect(el.querySelector('.cl-ov-shot iframe')).toBeNull()
    expect(el.querySelector('.cl-ov-shot img')?.getAttribute('src')).toBe(`${site.url}/card.png`)
    // A sign-in page is not drawn, framable or not.
    await mount(home, ctx({ at: 'env', env: DEV.id }, 3), preview({ status: 401 }))
    await settle()
    expect(el.querySelector('.cl-ov-shot')).toBeNull()
    expect(el.querySelector('.cl-pagehead-title .cl-pill')?.textContent).toBe('Live')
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
    const note = byText(
      '[data-variant] b',
      `The iii cloud worker on this machine isn't answering · showing what it said at ${clock(T(9))}`,
    )
    expect(note?.parentElement?.textContent).toContain('Deploying and saves stay locked.')
    expect(el.querySelector('[data-stale]')).not.toBeNull()
    expect((btn('Review and deploy') as HTMLButtonElement).disabled).toBe(true)
    expect(el.querySelector('section[aria-label=Next]')?.textContent).toContain('passed the check')
    down = false
    await click(btn('Try again'))
    expect(text()).not.toContain("isn't answering")
    expect((btn('Review and deploy') as HTMLButtonElement).disabled).toBe(false)
  })

  describe('it follows what goes live with the page open (D-167)', () => {
    const b = boards['manage-stale']
    const check = b.status.check as Check
    const next = () => el.querySelector('section[aria-label=Next]')?.textContent ?? ''
    const one = (number: number, over: Partial<Deploy>): Deploy => ({
      ...failedDeploy,
      id: `dep-${number}`,
      number,
      environment_id: DEV.id,
      check_id: null,
      created_at: new Date().toISOString(),
      finished_at: new Date().toISOString(),
      ...over,
    })
    /** The Overview, which offers the check, and a way for the worker to say that something changed. */
    const open = async (now: () => Status) => {
      const h = await mount(now as unknown as Status, ctx({ at: 'env', env: DEV.id }), cloudAnswers(b.cloud ?? {}))
      await settle()
      expect(next()).toContain('passed the check')
      const reads = () => h.calls.filter((c) => c.id === 'iii-cloud::status')
      const says = async (kind: 'deploy' | 'check', record: Deploy | Check) => {
        await act(async () => void h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind, id: record.id, record }))
        await settle()
      }
      return { reads, says }
    }
    const live = one(20, { outcome: 'ready', status: 'ready', error: null, check_id: check.id })
    const up = { ...check, went_up: true }

    it('put live from iii cloud, it is offered no more, and what fails after it is what comes next', async () => {
      let status = b.status
      const { says } = await open(() => status)
      status = { ...status, deploys: [live, ...status.deploys], check: up }
      await says('deploy', live)
      await says('check', up)
      expect(next()).not.toContain('passed the check')
      const failed = one(21, {})
      status = { ...status, deploys: [failed, ...status.deploys] }
      await says('deploy', failed)
      expect(next()).toContain('#21 failed')
    })

    it('merged on GitHub, no event says so of the check: a new deployment has the page read it', async () => {
      let status = b.status
      const { reads, says } = await open(() => status)
      const merged = { ...pr, state: 'MERGED' as const, head_sha: check.commit }
      const running = one(20, { outcome: 'running', status: 'in_progress', error: null, finished_at: null })
      status = { ...status, deploys: [running, ...status.deploys], pr: merged }
      const before = reads().length
      await says('deploy', running)
      expect(
        reads()
          .slice(before)
          .map((c) => c.payload),
      ).toEqual([{ refresh: true }])
      expect(next()).not.toContain('passed the check')
      // Each stage of a deployment is no news of the rest.
      await says('deploy', { ...running, status_detail: 'Building web' })
      expect(reads()).toHaveLength(before + 1)
    })

    it('a worker that started again has read nothing yet: the page asks for it as it opens (D-174)', async () => {
      const { reads } = await open(() => ({ ...b.status, refreshed_at: null }))
      expect(reads().at(-1)?.payload).toEqual({ refresh: true })
    })

    it('behind another tab nothing is heard: coming back reads it', async () => {
      let status = b.status
      const { reads } = await open(() => status)
      const seen = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
      const before = reads().length
      status = { ...status, deploys: [live, ...status.deploys], check: up }
      await act(async () => void document.dispatchEvent(new Event('visibilitychange')))
      expect(reads()).toHaveLength(before)
      expect(next()).toContain('passed the check')
      seen.mockRestore()
      await act(async () => void document.dispatchEvent(new Event('visibilitychange')))
      await settle()
      expect(next()).not.toContain('passed the check')
    })
  })

  it('deleted: the project is gone in iii cloud, with the restore date and the way to the console', async () => {
    const h = await board('manage-deleted')
    await settle()
    const note = byText('[data-variant] b', 'registry was deleted in iii cloud')?.parentElement
    expect(note?.getAttribute('data-variant')).toBe('alert')
    const until = shortDate(new Date(Date.UTC(2026, 11, 3, 12)).toISOString())
    expect(note?.textContent).toContain(
      `It can be restored until ${until} in iii cloud's website. Nothing can deploy to it.`,
    )
    expect(byText('[data-variant] a', 'Open in iii cloud')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/deletions',
    )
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
    const note = byText('[data-variant] b', 'dev was deleted in iii cloud')?.parentElement
    expect(note?.textContent).toContain('Nothing can deploy to it.')
    expect(note?.textContent).not.toContain('restored')
    expect(panel('Live now')).toBeNull()
    expect(envItem('production')).toBeTruthy()
  })

  it('signed out: iii cloud wants a fresh sign-in; Sign in again starts the browser sign-in', async () => {
    const problem = { ...problems[0], code: 'SIGN_IN_REQUIRED' }
    const status = { ...home, check: { ...home.check!, problems: [problem] } }
    const h = await showHome(status)
    const note = byText('[data-variant] b', 'Sign in to iii cloud again')?.parentElement
    expect(note?.getAttribute('data-variant')).toBe('alert')
    // The page no longer locks on a kept SIGN_IN_REQUIRED while connected (the worker drops it on sign-in).
    await click(btn('Sign in again'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::connect')).toEqual([
      { id: 'iii-cloud::connect', payload: { method: 'browser' } },
    ])
  })
})
