// Home: the account, the projects on this machine as one table (a row per environment), opening one and its guard.
import { describe, expect, it } from 'vitest'
import { base, ENV, request, signedOut, TEAM } from '../fixtures/base'
import { running6 } from '../fixtures/deploy'
import { ACME, billing, startCloud, startStatus } from '../fixtures/start'
import { drafts } from '../model'
import type { RecentProject, Status } from '../types'
import type { Call } from './host'
import {
  board,
  btn,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  homeCell,
  homeGroup,
  homeNames,
  homeOpen,
  mount,
  text,
  ui,
  usePage,
  where,
} from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
/** A project with no rows to show: its one line, and its Open. */
const message = (name: string) => homeGroup(name)?.querySelector('.iii-cloud-prow-msg')?.textContent
const openOf = (name: string) =>
  homeGroup(name)?.querySelector('button[aria-label^="Open "][aria-label*=" in "]') as HTMLButtonElement | null
const uses = (h: { calls: Call[] }) => h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)
const reads = (h: { calls: Call[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => String(c.payload?.path))
const path = where
/** An item of a project's ⋮ menu, by its words. */
const menuItem = (group: Element | null | undefined, label: string) =>
  [...(group?.querySelectorAll('[role=menuitem]') ?? [])].find((b) => b.textContent === label) ?? null
const showStart = async (status: Status = startStatus, answers = {}) => {
  const h = await mount(status, ctx({ at: 'start' }), { ...cloudAnswers(startCloud), ...answers })
  await settle()
  return h
}

describe('Home: records set aside (DJ-01)', () => {
  it('says where the unreadable records went, and Dismiss tells the worker', async () => {
    const reset = { at: '2026-12-08T10:00:00Z', sections: ['checks'], file: '/data/state.json.bad-20261208T100000Z' }
    const h = await showStart({ ...startStatus, reset })
    expect(text()).toContain('set aside in /data/state.json.bad-20261208T100000Z. Nothing changed in iii cloud.')
    await click(btn('Dismiss'))
    expect(h.calls.map((c) => c.id)).toContain('iii-cloud::state::reset::dismiss')
  })
  it('shows nothing when no records were set aside', async () => {
    await showStart()
    expect(text()).not.toContain('set aside')
  })
})

describe('Home (desktop)', () => {
  it('the bar counts and adds; the projects in order (needs you, deploying, the rest), a row per environment', async () => {
    const h = await board('start')
    await settle()
    expect(path()).toBe('Projects')
    const head = el.querySelector('.cl-pagehead')?.textContent
    // The projects and environments are counted once every read answered; what needs the person is in amber.
    expect(head).toContain('5 projects on this machine · 5 environments')
    expect(el.querySelector('.cl-kpis')?.textContent).toContain('of 5 live')
    // Who is signed in is the header's, not the page's.
    expect(head).not.toContain('ana@example.com')
    expect([...el.querySelectorAll('.cl-pagehead button')].map((b) => b.textContent)).toContain('Add a project')
    expect(el.querySelector('[aria-label=Account]')).toBeNull()
    // registry-eu failed (it needs the person), billing deploys, then the order of the machine's projects.
    expect(homeNames()).toEqual(['registry-eu', 'billing', 'registry', 'registry-3', 'old'])
    // A project's row (iii cloud's table): its mark, its name over the folder (mono); the peek says the team and
    // role (the repository only when it isn't the name), and one used before has Remove in its menu.
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-id')?.textContent).toBe('billing~/workspaces/billing')
    await click(homeGroup('billing')?.querySelector('button[aria-label^="Show billing"]') ?? null)
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-peek')?.textContent).toContain('team acme · Owner')
    await click(homeGroup('billing')?.querySelector('button[aria-label="More for billing"]') ?? null)
    expect(homeGroup('billing')?.textContent).toContain('Remove from this machine')
    expect(homeGroup('registry')?.querySelector('.iii-cloud-prow-id .iii-cloud-mono')?.textContent).toBe(
      '~/workspaces/registry',
    )
    // No footnote, no separate list of deploys, no Open per project: a row opens its environment.
    expect(text()).not.toContain("Opening a project doesn't stop the others.")
    expect(el.querySelector('[aria-label="Latest deploys"]')).toBeNull()
    expect(text()).not.toMatch(/Switch(?! account)|In use|this worker|the worker/)
    // Deleted in iii cloud: until when it can be restored, the way to iii cloud, and nothing to open.
    expect(message('old')).toContain('Deletedrestorable until 3 Dec')
    expect(homeGroup('old')?.querySelector('a')?.textContent).toContain('Open in iii cloud')
    expect(homeGroup('old')?.querySelector('a')?.getAttribute('href')).toMatch(
      /^https:\/\/cloud\.iii\.dev\/iii\/deletions$/,
    )
    expect(openOf('old')).toBeNull()
    // A row takes another project up with project::use, on that environment, then lands on it.
    await click(homeOpen('billing', 'dev'))
    expect(uses(h)).toEqual([
      {
        path: '/home/you/workspaces/billing',
        cloud_project_id: 'p-billing',
        environment_id: 'e-billing-dev',
        mode: 'checkout',
      },
    ])
    expect(path()).toBe('Home / registry · production')
  })

  it('what each environment serves, runs and failed, from iii cloud; nothing invented', async () => {
    const h = await board('start')
    await settle()
    // What serves it, and when: the clock or the date, as on the environment's page; never "2h ago".
    expect(homeCell('registry', 'production', 'now')).toBe('#40')
    expect(homeCell('registry', 'production', 'line')).toMatch(/^ready · (\d\d:\d\d|\d+ \w{3})$/)
    expect(homeCell('registry', 'production', 'last')).toMatch(/^1a2b3c4 · (\d\d:\d\d|\d+ \w{3})$/)
    expect(homeCell('billing', 'dev', 'now')).toBe('#8')
    expect(homeCell('billing', 'dev', 'line')).toBe('deploying')
    expect(homeCell('billing', 'dev', 'last')).toMatch(/^\d+ min so far$/)
    expect(homeCell('registry-eu', 'eu', 'now')).toBe('#3')
    expect(homeCell('registry-eu', 'eu', 'line')).toBe('#3 failed')
    expect(homeCell('registry-eu', 'eu', 'last')).toMatch(/^Nothing serves it yet\. · since /)
    // The last deploy says what the newest one did.
    expect(homeGroup('registry-eu')?.querySelector('.iii-cloud-prow-last')?.textContent).toMatch(/^#3 failed · /)
    // registry-3's environment is gone: its project shows what iii cloud lists now, production, and the row opens it.
    expect(homeCell('registry-3', 'production', 'line')).toBe('not deployed yet')
    expect(homeOpen('registry-3', 'production')?.disabled).toBe(false)
    expect(reads(h)).toContain(`/teams/${ACME.id}/projects/p-billing/environments`)
    expect(reads(h)).toContain(`/teams/${ACME.id}/environments/e-billing-dev/deployments`)
    // The project in use reads only its environments' deployments: its environments are in the status.
    expect(reads(h)).not.toContain(`/teams/${TEAM.id}/projects/p1/environments`)
  })

  it('something waits on the person in the project in use: its row says Needs you, what waits, and the action', async () => {
    await showStart({ ...startStatus, secrets: [request('SESSION_SECRET', 'ask', 'waiting', '')] })
    // The chip wears what waits (amber, the check needs you); the Needs-you panel has the sentence and its age.
    expect(homeCell('registry', 'production', 'line')).toBe('The check needs you')
    expect(homeCell('registry', 'production', 'last')).toMatch(/^1 value iii cloud doesn't have yet\. · since /)
    // registry-eu failed (red) and comes first, then the amber one.
    expect(homeNames().slice(0, 2)).toEqual(['registry-eu', 'registry'])
    await click(homeOpen('registry', 'production'))
    expect(path()).toBe('Home / registry · production / Check')
  })

  it('a deploy going and something waiting: the row says it deploys, and what waits after it', async () => {
    const env = startStatus.project!.environment!
    const going = { ...running6, environment_id: env.id, from_console: false }
    await showStart({
      ...startStatus,
      secrets: [request('SESSION_SECRET', 'ask', 'waiting', '')],
      deploys: [going, ...startStatus.deploys],
    })
    expect(homeCell('registry', 'production', 'now')).toBe('#6')
    expect(homeCell('registry', 'production', 'line')).toBe('The check needs you')
    expect(homeCell('registry', 'production', 'last')).toMatch(/^1 value iii cloud doesn't have yet\. · since /)
  })

  it('a project used before is removed from this machine after the person sees what goes; the one in use can be too', async () => {
    const wt = `${billing.path}-iii-cloud`
    const h = await showStart(startStatus, {
      'iii-cloud::project::forget': {
        removed: false,
        worktrees: [wt],
        branches: ['iii-cloud/ready-production'],
        unsaved: [{ place: wt, files: 2, commits: 1 }],
        agent_working: true,
      },
    })
    await click(homeGroup('billing')?.querySelector('button[aria-label="More for billing"]') ?? null)
    const remove = menuItem(homeGroup('billing'), 'Remove from this machine') as HTMLButtonElement | null
    expect(remove?.textContent).toBe('Remove from this machine')
    await click(remove)
    await settle()
    const forgets = () => h.calls.filter((c) => c.id === 'iii-cloud::project::forget').map((c) => c.payload)
    // Asked first: nothing is deleted until the person confirms, and the dialog names what is lost.
    expect(forgets()).toEqual([{ path: billing.path, cloud_project_id: billing.cloud_project_id }])
    const dialog = () => el.querySelector('[role=alertdialog]')
    expect(dialog()?.textContent).toContain('Remove billing from this machine?')
    expect(dialog()?.textContent).toContain('Your agent working on it stops.')
    expect(dialog()?.textContent).toMatch(/-iii-cloud has 2 changed files and 1 commit not on GitHub\./)
    await click([...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Remove') ?? null)
    await settle()
    expect(forgets()).toEqual([
      { path: billing.path, cloud_project_id: billing.cloud_project_id },
      { path: billing.path, cloud_project_id: billing.cloud_project_id, confirm: true },
    ])
    expect(dialog()).toBeNull()
    const inUse = startStatus.project?.cloud_project?.name as string
    expect(homeGroup(inUse)).toBeTruthy()
    // The project in use has Remove too: it may be the only one on this machine.
    await click(homeGroup(inUse)?.querySelector(`button[aria-label="More for ${inUse}"]`) ?? null)
    expect(menuItem(homeGroup(inUse), 'Remove from this machine')).toBeTruthy()
  })

  it('no cap: every project is a card', async () => {
    const many: RecentProject[] = Array.from({ length: 12 }, (_, i) => ({ ...billing, path: `/home/you/w/p${i}` }))
    await showStart({ ...startStatus, recent_projects: many })
    expect(homeNames()).toHaveLength(14)
  })

  it('only the folder and names are known: the project says what exists and how to see the rest', async () => {
    const lone: RecentProject = { ...billing, team_id: undefined, team_name: undefined }
    await showStart({ ...startStatus, recent_projects: [lone] })
    expect(message('billing')).toBe("Open it to see what's liveOpen")
  })

  it('until iii cloud lists the environments, the project has one Open, off and busy', async () => {
    const answers = cloudAnswers(startCloud)
    const api = (q: Record<string, unknown>) =>
      String(q.path).includes('p-billing') ? new Promise(() => undefined) : answers['iii-cloud::api'](q)
    const h = await showStart(startStatus, { 'iii-cloud::api': api })
    expect(openOf('billing')?.disabled).toBe(true)
    expect(openOf('billing')?.getAttribute('aria-busy')).toBe('true')
    expect(homeOpen('registry-3', 'production')?.disabled).toBe(false)
    await click(openOf('billing'))
    expect(uses(h)).toEqual([])
  })

  it('a row opens its own environment: registry-3 was on one iii cloud no longer lists, production opens production', async () => {
    const h = await board('start')
    await settle()
    await click(homeOpen('registry-3', 'production'))
    expect(uses(h)).toEqual([
      {
        path: '/home/you/workspaces/registry-3',
        cloud_project_id: 'p-r3',
        environment_id: 'e-r3-prod',
        mode: 'worktree',
      },
    ])
  })

  it('the default environment taken instead: the page says so', async () => {
    const answer = () => ({
      ...base.project,
      environment: { ...ENV, manifest: null, url: null },
      fell_back_from: 'e-billing-dev',
    })
    await showStart(startStatus, { 'iii-cloud::project::use': answer })
    await click(homeOpen('billing', 'dev'))
    expect(text()).toContain('dev no longer exists; showing production')
  })

  it('in a team this account is no longer in: not "Deleted" (iii cloud answers 404), and no link to another team’s console', async () => {
    const left = startStatus.recent_projects!.map((r) =>
      r.cloud_project_id === 'p-old' ? { ...r, team_id: 't-left' } : r,
    )
    await showStart({ ...startStatus, recent_projects: left })
    expect(message('old')).toBe(
      'Not in team iii with this account. Ask an Owner of iii to add you, or switch account.Switch account',
    )
    expect(homeGroup('old')?.textContent).toContain('Switch account')
    expect(homeGroup('old')?.querySelector('a')).toBeNull()
  })

  it('a read that fails is said once for the list, with Try again; the project waits and Open stays; the read works after', async () => {
    let broken = true
    const fail = () => ({ status: 500, body: { code: 'CLOUD_ERROR', message: '' } })
    const answers = cloudAnswers(startCloud)
    const api = (q: Record<string, unknown>) =>
      broken && String(q.path).includes('p-billing') ? fail() : answers['iii-cloud::api'](q)
    await showStart(startStatus, { 'iii-cloud::api': api })
    expect(message('billing')).toBe("What is live isn't known yetOpen")
    expect(text().match(/Couldn't read/g)).toHaveLength(1)
    expect(text()).toContain('iii cloud had a problem. Try again in a moment.')
    expect(openOf('billing')?.disabled).toBe(false)
    broken = false
    await click(btn('Try again'))
    await settle()
    expect(text()).not.toContain("Couldn't read")
    expect(homeOpen('billing', 'dev')).not.toBeNull()
  })

  it('a read that fails with raw text shows plain words, never "fatal:"', async () => {
    const answers = cloudAnswers(startCloud)
    const api = (q: Record<string, unknown>) =>
      String(q.path).includes('p-billing')
        ? { status: 500, body: { code: 'CLOUD_ERROR', message: 'fatal: unable to access the host' } }
        : answers['iii-cloud::api'](q)
    await showStart(startStatus, { 'iii-cloud::api': api })
    expect(text()).toContain('iii cloud had a problem. Try again in a moment.')
    expect(text()).not.toContain('fatal:')
  })

  it('something waits on the person: opening another project does not ask (nothing is lost)', async () => {
    const waiting = { ...startStatus, secrets: [request('SESSION_SECRET', 'ask', 'waiting', '')] }
    const h = await showStart(waiting)
    await click(homeOpen('billing', 'dev'))
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(uses(h)).toHaveLength(1)
  })

  it('something typed and not saved: leaving asks first, and Stay sends nothing', async () => {
    const typed = Symbol('draft')
    drafts.add(typed)
    const h = await showStart(startStatus)
    await click(homeOpen('billing', 'dev'))
    const dialog = el.querySelector('[role=alertdialog]')
    expect(dialog?.textContent).toContain('What you typed is not saved')
    expect(btn('Open billing')).toBeTruthy()
    await click(btn('Stay'))
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(uses(h)).toEqual([])
    await click(homeOpen('billing', 'dev'))
    await click(btn('Open billing'))
    expect(uses(h)).toHaveLength(1)
    drafts.delete(typed)
  })

  it('the guard confirmed after the page went out of date sends nothing', async () => {
    let down = false
    const typed = Symbol('draft')
    drafts.add(typed)
    const waiting = startStatus
    const status = () => {
      if (down) throw new Error('worker gone')
      return waiting
    }
    const h = await showStart(status as unknown as Status)
    await click(homeOpen('billing', 'dev'))
    expect(el.querySelector('[role=alertdialog]')).not.toBeNull()
    down = true
    await click(btn('Refresh'))
    expect(text()).toContain("The iii cloud worker on this machine isn't answering")
    await click(btn('Open billing'))
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(uses(h)).toEqual([])
    drafts.delete(typed)
  })

  it('an open that fails: "Couldn\'t open billing" with the reason, the page stays on Home', async () => {
    const gone = Object.assign(new Error('billing no longer exists in iii cloud.'), { code: 'PROJECT_DELETED' })
    await showStart(startStatus, { 'iii-cloud::project::use': gone })
    await click(homeOpen('billing', 'dev'))
    expect(path()).toBe('Projects')
    const alert = el.querySelector('[data-variant=alert]')?.textContent
    expect(alert).toContain("Couldn't open billing")
    expect(alert).toContain('billing no longer exists in iii cloud.')
    expect(alert).not.toMatch(/switch/i)
    expect(homeOpen('billing', 'dev')?.disabled).toBe(false)
  })

  it('signed out: no reads, the way to sign in, no live state, Open off except for the project in use', async () => {
    const h = await showStart({ ...startStatus, connection: signedOut })
    expect(reads(h)).toEqual([])
    expect(text()).toContain('Not signed in to iii cloud')
    expect(message('billing')).toBe("Sign in to see what's liveOpen")
    expect(el.querySelector('[role=status][aria-label=Environments]')).toBeNull()
    expect(openOf('billing')?.disabled).toBe(true)
    expect(openOf('registry')?.disabled).toBe(false)
    await click(btn('Sign in with your browser'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::connect').map((c) => c.payload)).toEqual([{ method: 'browser' }])
  })

  it('an API key: one project read through the key’s environment, no add button, and the browser sign-in offered', async () => {
    const key = { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: ENV.id }
    const status = {
      ...startStatus,
      connection: { ...startStatus.connection, method: 'api_key' as const, api_key: key },
      project: { ...startStatus.project!, team: null, cloud_project: null },
    }
    const h = await showStart(status)
    expect(homeNames()).toEqual(['iii-hq/registry'])
    expect(homeCell('iii-hq/registry', 'production', 'now')).toBe('#40')
    expect(reads(h)).toEqual([`/teams/${TEAM.id}/environments/${ENV.id}/deployments`])
    expect(btn('Add a project')).toBeNull()
  })

  it('Add a project opens the confirmation in add mode, with nothing selected; a row of the one in use opens it with no call', async () => {
    const h = await board('start')
    await settle()
    await click(btn('Add a project'))
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Add a project')
    expect(uses(h)).toEqual([])
    await click(btn('Back to Projects'))
    await click(homeOpen('registry', 'production'))
    expect(path()).toBe('Home / registry · production')
    expect(uses(h)).toEqual([])
  })

  it('empty: says what this is and how to add a project; the first one opens the same folder screen', async () => {
    await board('start-empty')
    expect(text()).toContain('No projects on this machine yet')
    expect(text()).toContain('Add the folder of a project.')
    await click(btn('Add a project'))
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Add a project')
    expect(el.querySelector('.iii-cloud-add-steps')).not.toBeNull()
    expect(text()).not.toContain('Choose how to start')
  })

  it('an API key: its Account tab says what it reaches', async () => {
    const key = { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: ENV.id }
    const status = {
      ...startStatus,
      connection: { ...startStatus.connection, method: 'api_key' as const, api_key: key },
      project: { ...startStatus.project!, team: null, cloud_project: null },
    }
    await mount(status, ctx({ at: 'start', tab: 'account' }), cloudAnswers(startCloud))
    await settle()
    expect(text()).toContain('IIICLOUD_API_KEY · reaches iii-hq/registry · production')
    expect(btn('Sign in with your browser')).toBeTruthy()
  })

  it('signed out: no Add a project, the sign-in instead', async () => {
    await showStart({ ...startStatus, connection: signedOut })
    expect(btn('Add a project')).toBeNull()
    expect(btn('Sign in with your browser')).toBeTruthy()
  })
})

describe('Home (phone)', () => {
  it('the same rows, stacked: no column heads, a row opens whole, one secondary add button under the table', async () => {
    ui.narrow = true
    const h = await board('start')
    await settle()
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe('Projects')
    // A phone keeps Refresh alone: the "as of" would take the tab strip's room.
    expect(el.querySelector('.cl-tabs')?.textContent).not.toMatch(/as of/)
    expect(homeCell('registry', 'production', 'now')).toBe('#40')
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-id .iii-cloud-mono')?.textContent).toBe(
      '~/workspaces/billing',
    )
    // The one add button is under the title (the page head's actions), as the phone board has it.
    expect([...el.querySelectorAll('.cl-pagehead-actions button')].map((b) => b.textContent)).toEqual(['Add a project'])
    await click(homeOpen('billing', 'dev'))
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

describe('Home: the account and a project without an environment', () => {
  const callsOf = (h: { calls: Call[] }, id: string) => h.calls.filter((c) => c.id === id).map((c) => c.payload)

  it('a browser session can sign out, or switch account (sign out, then the browser sign-in)', async () => {
    const h = await mount(startStatus, ctx({ at: 'start', tab: 'account' }), cloudAnswers(startCloud))
    await settle()
    expect(text()).toMatch(/Signed in as \S+@\S+/)
    expect(text()).not.toContain('ana@example.com')
    // Both always ask, with nothing going on.
    const confirm = (label: string) =>
      click([...document.querySelectorAll('[role=alertdialog] button')].find((b) => b.textContent === label))
    await click(btn('Sign out'))
    expect(callsOf(h, 'iii-cloud::disconnect')).toEqual([])
    await confirm('Sign out')
    expect(callsOf(h, 'iii-cloud::disconnect')).toEqual([{}])
    expect(callsOf(h, 'iii-cloud::connect')).toEqual([])
    await click(btn('Switch account'))
    expect(callsOf(h, 'iii-cloud::disconnect')).toHaveLength(1)
    await confirm('Switch account')
    expect(callsOf(h, 'iii-cloud::disconnect')).toHaveLength(2)
    expect(callsOf(h, 'iii-cloud::connect')).toEqual([{ method: 'browser' }])
  })

  it('a project with no environment opens the setup on its environment row, never project::use', async () => {
    const cloud = { ...startCloud, [`/teams/${ACME.id}/projects/p-billing/environments`]: { environments: [] } }
    const h = await mount(startStatus, ctx({ at: 'start' }), cloudAnswers(cloud))
    await settle()
    expect(message('billing')).toBe('No environment yetAdd one')
    await click(btn('Add an environment to billing'))
    expect(uses(h)).toEqual([])
    expect(callsOf(h, 'iii-cloud::project::resolve')).toEqual([
      { path: '/home/you/workspaces/billing', cloud_project_id: 'p-billing' },
    ])
    expect(el.querySelector('.iii-cloud-add')).not.toBeNull()
  })
})
