// Home, round H2: rows, read failures, the opening line, recent deployments, the account, accessibility, the phone.
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { signedOut, TEAM } from '../fixtures/base'
import { agentRun, home, quiet } from '../fixtures/home-h2'
import { ACME } from '../fixtures/start'
import { LOCKED_WHY } from '../hub'
import type { Status } from '../types'
import {
  btn,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  homeCell,
  homeGroup,
  homeNames,
  mount,
  text,
  ui,
  usePage,
  where,
} from './util'

usePage()
afterEach(() => vi.useRealTimers())
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const show = async (s: Status, cloud: Record<string, unknown> = home.cloud, extra = {}) => {
  const h = await mount(s, ctx({ at: 'start' }), { ...cloudAnswers(cloud), ...extra })
  await settle()
  return h
}
/**
 * A status read that moves on every call, as a live worker's does when iii cloud answers (the page reads again when it
 * changes). While `refresh_error` is set the worker holds the time it last answered.
 */
const moving = (s: Status) => {
  let n = 0
  return () =>
    s.refresh_error ? s : ({ ...s, refreshed_at: new Date(Date.now() + ++n * 1000).toISOString() } as Status)
}
const needs = () => el.querySelector('[role=region][aria-label="Needs you"]')
const rowButton = (name: string, env: string) =>
  el.querySelector<HTMLButtonElement>(`button[aria-label^="Open ${name} · ${env}"]`)
const devBilling = `/teams/${ACME.id}/environments/e-billing-dev/deployments`
const prodBilling = `/teams/${ACME.id}/environments/e-billing-prod/deployments`

describe('Rows', () => {
  it('the state first, the need after; no clamp, and the sentence, the name and the button carry a title', async () => {
    await show(home.status)
    expect(homeCell('release-control', 'test', 'now')).toBe('Not deployed yet')
    expect(el.querySelector('.iii-cloud-clamp2')).toBeNull()
    const row = homeGroup('release-control')?.querySelector('.iii-cloud-home-row')
    expect(row?.querySelector('.iii-cloud-home-last')?.getAttribute('title')).toContain(
      'Your agent is fixing 4 problems',
    )
    expect(row?.querySelector('.iii-cloud-home-open')?.getAttribute('title')).toBe('test')
    expect(homeGroup('release-control')?.querySelector('.iii-cloud-home-name')?.getAttribute('title')).toBe(
      'release-control',
    )
  })

  it('a folder that is gone is said, kept in the list with Remove, with no way to open it', async () => {
    const recent = home.status.recent_projects!.map((r) =>
      r.cloud_project_id === 'p-billing' ? { ...r, missing: true } : r,
    )
    const h = await show(quiet({ recent_projects: recent }))
    const card = homeGroup('billing')
    expect(card?.textContent).toContain('Folder not found at ~/workspaces/billing: moved or deleted')
    expect(card?.querySelector('.iii-cloud-home-open')).toBeNull()
    expect(card?.querySelector('button[aria-label^="Remove billing"]')).toBeTruthy()
    // Its project is still read in iii cloud (what it holds or failed there is said); the folder is never touched.
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(false)
  })

  it("one environment that can't be read says so, and the count of environments is left out", async () => {
    const { [prodBilling]: _gone, ...cloud } = home.cloud
    await show(quiet(), cloud)
    expect(homeCell('billing', 'production', 'now')).toBe("Couldn't be read")
    expect(el.querySelector('[role=toolbar]')?.textContent).not.toContain('environments on this machine')
    expect(text()).toContain("Couldn't read billing from iii cloud")
  })

  it('a project in a team this account is not in: its own sentence, with the other way out, not a failed read', async () => {
    const left = quiet().recent_projects!.map((r) =>
      r.cloud_project_id === 'p-docs' ? { ...r, team_id: 't-left', team_name: 'partner-co' } : r,
    )
    const cloud = { ...home.cloud }
    const answers = cloudAnswers(cloud)
    await show(quiet({ recent_projects: left }), cloud, {
      'iii-cloud::api': (q: Record<string, unknown>) =>
        String(q.path).includes('t-left')
          ? { status: 404, body: { code: 'NOT_FOUND', message: '' } }
          : answers['iii-cloud::api'](q),
    })
    expect(homeGroup('docs-site')?.textContent).toContain(
      'Not in team partner-co with this account. Ask an Owner of partner-co to add you, or switch account.',
    )
    expect(text()).not.toContain("Couldn't read")
  })

  it('a deploying row reads its deployments again every 20 s, and nothing else is read again', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    const h = await show(quiet())
    const reads = (path: string) => h.calls.filter((c) => c.payload?.path === path).length
    const before = {
      dev: reads(devBilling),
      prod: reads(prodBilling),
      other: reads(`/teams/${TEAM.id}/environments/e-docs-prod/deployments`),
      envs: reads(`/teams/${ACME.id}/projects/p-billing/environments`),
    }
    await act(async () => vi.advanceTimersByTime(20_000))
    await act(async () => void (await Promise.resolve()))
    expect(reads(devBilling)).toBeGreaterThan(before.dev)
    // billing's other environment is read with it; the rows that don't deploy, and the lists of environments, are not.
    expect(reads(prodBilling)).toBeGreaterThan(before.prod)
    expect(reads(`/teams/${TEAM.id}/environments/e-docs-prod/deployments`)).toBe(before.other)
    expect(reads(`/teams/${ACME.id}/projects/p-billing/environments`)).toBe(before.envs)
  })

  it('a hidden page does not read on the tick', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    const h = await show(quiet())
    const reads = () => h.calls.filter((c) => c.payload?.path === devBilling).length
    const before = reads()
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
    await act(async () => vi.advanceTimersByTime(60_000))
    await act(async () => void (await Promise.resolve()))
    expect(reads()).toBe(before)
    hidden.mockRestore()
  })

  it('"Nothing needs you" is not said while a row\'s own deployments are still being read', async () => {
    let answer: (v: unknown) => void = () => undefined
    const slow = new Promise((r) => {
      answer = r
    })
    const cloud = cloudAnswers(home.cloud)
    // Every deployments read of billing's dev is out: its row is not known to be calm.
    await mount(quiet(), ctx({ at: 'start' }), {
      ...cloud,
      'iii-cloud::api': (p: Record<string, unknown>) =>
        String(p.path) === devBilling ? slow : (cloud['iii-cloud::api'] as (p: unknown) => unknown)(p),
    })
    await settle()
    expect(text()).not.toContain('Nothing needs you')
    expect(text()).toContain('Reading 1 more project…')
    answer({ status: 200, body: home.cloud[devBilling] })
    await settle()
    expect(text()).not.toContain('Reading')
  })
})

describe('Read failures', () => {
  it('a failure over rows that hold an earlier answer is still said, with when it was read, and no "still works"', async () => {
    let broken = false
    const answers = cloudAnswers(home.cloud)
    await show(moving(quiet()) as unknown as Status, home.cloud, {
      'iii-cloud::api': (q: Record<string, unknown>) =>
        broken && String(q.path) === devBilling
          ? { status: 500, body: { code: 'CLOUD_ERROR', message: '' } }
          : answers['iii-cloud::api'](q),
    })
    expect(text()).not.toContain("Couldn't read")
    broken = true
    await click(btn('Refresh'))
    await settle()
    expect(homeCell('billing', 'dev', 'now')).toBe('Deploying #13')
    expect(text()).toContain("Couldn't read billing from iii cloud")
    // The rows hold the earlier answer and the notice says which one failed; "what was read at" is for a worker that
    // could not reach iii cloud at all, and a time that is not that answer's would be wrong here.
    expect(text()).not.toContain('Showing what was read at')
    expect(text()).not.toContain('Opening a project still works')
  })

  it('`refresh_error`: iii cloud could not be reached, and the rows are what was read at `refreshed_at`', async () => {
    await show(quiet({ refresh_error: { code: 'CLOUD_UNREACHABLE', message: 'iii cloud did not answer' } }))
    expect(text()).toContain("iii cloud couldn't be reached")
    expect(text()).toContain('Showing what was read at 14:40.')
    expect(text()).not.toContain('Nothing needs you')
  })

  it('signed out, a held `refresh_error` is not drawn: the account notice says what is wrong', async () => {
    await show(
      quiet({
        connection: signedOut,
        refresh_error: { code: 'CLOUD_UNREACHABLE', message: 'iii cloud did not answer' },
      }),
    )
    expect(text()).toContain('Not signed in to iii cloud')
    expect(text()).not.toContain("iii cloud couldn't be reached")
    expect(text()).not.toContain('Showing what was read at')
  })

  it("an environment's error over rows it still holds is reported too, as held", async () => {
    let broken = false
    const answers = cloudAnswers(home.cloud)
    await show(moving(quiet()) as unknown as Status, home.cloud, {
      'iii-cloud::api': (q: Record<string, unknown>) =>
        broken && String(q.path) === prodBilling
          ? { status: 500, body: { code: 'CLOUD_ERROR', message: '' } }
          : answers['iii-cloud::api'](q),
    })
    expect(text()).not.toContain("Couldn't read")
    broken = true
    await click(btn('Refresh'))
    await settle()
    // billing's production is read by its row's second reader: the error is said, and its row keeps Live #12.
    expect(text()).toContain("Couldn't read billing from iii cloud")
    expect(homeCell('billing', 'production', 'now')).toBe('Live #12')
  })

  it('"Couldn\'t open" has Dismiss and goes when the status is read again', async () => {
    const gone = Object.assign(new Error('billing no longer exists in iii cloud.'), { code: 'PROJECT_DELETED' })
    await show(moving(quiet()) as unknown as Status, home.cloud, { 'iii-cloud::project::use': gone })
    await click(rowButton('billing', 'dev'))
    expect(text()).toContain("Couldn't open billing")
    await click(btn('Dismiss'))
    expect(text()).not.toContain("Couldn't open billing")
    await click(rowButton('billing', 'dev'))
    expect(text()).toContain("Couldn't open billing")
    await click(btn('Refresh'))
    await settle()
    expect(text()).not.toContain("Couldn't open billing")
  })

  it('while a project opens every row is greyed out; after 20 s the line says it can take a minute, with Stop waiting', async () => {
    await show(quiet(), home.cloud, { 'iii-cloud::project::use': () => new Promise(() => undefined) })
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await click(rowButton('billing', 'dev'))
    expect(el.querySelector('.iii-cloud-home-cards')?.hasAttribute('data-opening')).toBe(true)
    // While a call runs a row says so with aria-disabled (it keeps focus), not disabled.
    expect(rowButton('registry-2', 'dev')?.getAttribute('aria-disabled')).toBe('true')
    expect(el.querySelector('.iii-cloud-switching')?.textContent).toBe('Opening billing…')
    await act(async () => void (await vi.advanceTimersByTimeAsync(20_000)))
    expect(el.querySelector('.iii-cloud-switching')?.textContent).toContain('Opening billing… this can take a minute')
    await click(btn('Stop waiting'))
    expect(el.querySelector('.iii-cloud-switching')).toBeNull()
    expect(rowButton('registry-2', 'dev')?.getAttribute('aria-disabled')).toBeNull()
  })

  it('a locked row says why: LOCKED_WHY as its title and as its description', async () => {
    let down = false
    const s = quiet()
    await show((() => {
      if (down) throw new Error('worker gone')
      return s
    }) as unknown as Status)
    down = true
    await click(btn('Refresh'))
    await settle()
    const b = rowButton('registry-2', 'dev')
    expect(b?.disabled).toBe(true)
    expect(b?.getAttribute('title')).toBe(LOCKED_WHY)
    const why = (b?.getAttribute('aria-describedby') ?? '')
      .split(' ')
      .map((id) => document.getElementById(id)?.textContent)
    expect(why).toContain(LOCKED_WHY)
  })
})

describe('Recent deployments', () => {
  it('one row per environment, its newest, with a time on other days; each row opens its deployment', async () => {
    const old = (home.cloud[prodBilling] as { deployments: { created_at: string }[] }).deployments
    const cloud = {
      ...home.cloud,
      [prodBilling]: {
        deployments: [{ ...old[0], created_at: new Date(Date.now() - 3 * 86_400_000).toISOString() }],
      },
    }
    const h = await show(quiet(), cloud)
    const region = el.querySelector('[role=region][aria-label="Recent deployments"]')
    expect(region?.querySelector('ul')).toBeTruthy()
    const rows = [...(region?.querySelectorAll('li') ?? [])].map((x) => x.textContent ?? '')
    // dev of billing, dev of registry-2, production of release-control, production of billing: one each.
    expect(rows).toHaveLength(4)
    expect(rows.find((r) => r.includes('billing · production'))).toMatch(/Live · \d+ \w+ \d\d:\d\d/)
    await click(region?.querySelectorAll('li button')[0] as HTMLElement)
    expect(h.calls.find((c) => c.id === 'iii-cloud::project::use')?.payload).toMatchObject({
      cloud_project_id: 'p-billing',
      environment_id: 'e-billing-dev',
    })
  })
})

describe('The account', () => {
  it('roles beside the teams; the team only with more than one, the role in the card foot', async () => {
    await show(quiet())
    expect(text()).toContain('Signed in as ana@example.com · teams iii · Member, acme · Member')
    const foot = homeGroup('billing')?.querySelector('.iii-cloud-home-foot')?.textContent
    expect(foot).toContain('team acme · Member')
    // One team: no team on the card, the role stays.
    const one = { ...quiet(), connection: { ...home.status.connection, teams: [{ ...TEAM, role: 'owner' }] } }
    await show(one)
    expect(homeGroup('release-control')?.querySelector('.iii-cloud-home-foot')?.textContent).toMatch(/^Owner/)
    expect(homeGroup('release-control')?.querySelector('.iii-cloud-home-foot')?.textContent).not.toContain('team ')
  })

  it("the repository is shown only when it isn't the name", async () => {
    await show(quiet())
    expect(homeGroup('billing')?.querySelector('.iii-cloud-home-repo')).toBeNull()
    expect(homeGroup('registry-2')?.querySelector('.iii-cloud-home-repo')?.textContent).toBe('iii-hq/registry')
  })

  it('Sign out and Switch account always ask, even when nothing is going on; the browser sign-in too', async () => {
    const h = await show(quiet())
    await click(btn('Sign out'))
    expect(el.ownerDocument.querySelector('[role=alertdialog]')).not.toBeNull()
    expect(h.calls.some((c) => c.id === 'iii-cloud::disconnect')).toBe(false)
    await click(btn('Stay'))
    await click(btn('Switch account'))
    expect(el.ownerDocument.querySelector('[role=alertdialog]')?.textContent).toContain('Switch account')
    expect(h.calls.some((c) => c.id === 'iii-cloud::disconnect')).toBe(false)
  })

  it('an API key: what it reaches, why Add is missing, the projects it cannot show, and a guarded browser sign-in', async () => {
    const key = { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: 'e-rc-test' }
    const s = quiet({ connection: { ...home.status.connection, method: 'api_key', api_key: key } })
    const h = await show(s)
    expect(text()).toContain('reaches release-control · test')
    expect(text()).toContain('Adding a project needs a browser sign-in.')
    expect(text()).toContain('3 more projects on this machine need a browser sign-in.')
    expect(btn('Add a project')).toBeNull()
    await click(btn('Sign in with your browser'))
    expect(el.ownerDocument.querySelector('[role=alertdialog]')).not.toBeNull()
    expect(h.calls.some((c) => c.id === 'iii-cloud::connect')).toBe(false)
  })

  it('signed out: the reason the sign-in failed is the notice\'s detail; with no project, "add your first project"', async () => {
    const error = { code: 'SIGN_IN_EXPIRED', message: 'The code expired before you approved it.' }
    await show(quiet({ connection: { ...signedOut, error }, recent_projects: [], project: null }))
    expect(text()).toContain('Not signed in to iii cloud')
    expect(text()).toContain('The code expired before you approved it.')
    expect(text()).toContain('Sign in to add your first project.')
  })
})

describe('Accessibility and the phone', () => {
  it('Needs you comes before the cards; titles are headings; the heading takes focus; no "5 5 projects"', async () => {
    await show(home.status)
    const cards = el.querySelector('[role=table][aria-label="Projects on this machine"]')!
    expect(needs()!.compareDocumentPosition(cards) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(needs()?.querySelector('h3')?.textContent).toBe('Needs you')
    expect(el.querySelector('[aria-label="Recent deployments"] h3')?.textContent).toBe('Recent deployments')
    expect(el.querySelector('h2[tabindex="-1"]')?.textContent).toBe('Projects')
    expect(el.querySelector('[role=toolbar]')?.textContent).not.toMatch(/4 projects/)
  })

  it("the row's button says where it goes and is described by the state and the sentence", async () => {
    await show(home.status)
    const b = rowButton('release-control', 'test')!
    expect(b.getAttribute('aria-label')).toBe('Open release-control · test (the check)')
    const said = (b.getAttribute('aria-describedby') ?? '')
      .split(' ')
      .map((id) => document.getElementById(id)?.textContent)
    expect(said[0]).toBe('Not deployed yet')
    expect(said[1]).toContain('values iii cloud')
  })

  it('on a phone: Add a project is secondary, under the cards; the team is in the card head', async () => {
    ui.narrow = true
    await show(quiet())
    const cards = el.querySelector('[role=table][aria-label="Projects on this machine"]')!
    const add = [...el.querySelectorAll('button')].find(
      (x) => x.textContent === 'Add a project' && !x.closest('[role=table]'),
    )!
    expect(cards.compareDocumentPosition(add) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(add.getAttribute('data-variant') ?? add.className).not.toMatch(/primary/)
    expect(homeGroup('billing')?.querySelector('.iii-cloud-home-team')?.textContent).toBe('team acme · Member')
    expect(where()).toBe('Projects')
    expect(homeNames()).toContain('billing')
  })
})

describe('Round H2 page fixes', () => {
  const noEnvs = { ...home.cloud, [`/teams/${ACME.id}/projects/p-billing/environments`]: { environments: [] } }
  const forgotten = { unsaved: [], agent_working: false }
  const confirmed = () => document.querySelector('[role=alertdialog]')?.textContent ?? ''

  it('a Member is told why "No environment yet" has no Add; an Owner has the button', async () => {
    await show(quiet(), noEnvs)
    expect(homeGroup('billing')?.textContent).toContain(
      'Adding one takes an Owner or Admin of the team; you are Member.',
    )
    expect(btn('Add an environment to billing')).toBeNull()
    const owner = {
      ...quiet(),
      connection: {
        ...home.status.connection,
        teams: home.status.connection.teams.map((t) => ({ ...t, role: 'owner' })),
      },
    }
    await show(owner, noEnvs)
    expect(btn('Add an environment to billing')).not.toBeNull()
  })

  it('a folder that is gone has Remove in its own row on a phone, and the text does not say the folder stays', async () => {
    ui.narrow = true
    const recent = home.status.recent_projects!.map((r) =>
      r.cloud_project_id === 'p-billing' ? { ...r, missing: true } : r,
    )
    await show(quiet({ recent_projects: recent }), home.cloud, { 'iii-cloud::project::forget': forgotten })
    const remove = homeGroup('billing')?.querySelector('.iii-cloud-home-msg button[aria-label^="Remove billing"]')
    expect(remove).toBeTruthy()
    expect(homeGroup('billing')?.querySelectorAll('button[aria-label^="Remove billing"]')).toHaveLength(1)
    await click(remove)
    expect(confirmed()).toContain('already gone')
    expect(confirmed()).not.toContain('Your folder')
  })

  it('the foot keeps Remove on a desktop, and a folder that is there still says it stays', async () => {
    await show(quiet(), home.cloud, { 'iii-cloud::project::forget': forgotten })
    expect(
      homeGroup('billing')?.querySelector('.iii-cloud-home-foot button[aria-label^="Remove billing"]'),
    ).toBeTruthy()
    await click(homeGroup('billing')?.querySelector('button[aria-label^="Remove billing"]'))
    expect(confirmed()).toContain('stays')
  })

  it('a phone row has its detail on its own line only with a need, a note or a deployment going', async () => {
    await show(quiet({ agents: [agentRun('working', { note: 'Bumping the sdk', environment_id: 'e-billing-prod' })] }))
    const more = (n: string, e: string) =>
      [...(homeGroup(n)?.querySelectorAll('.iii-cloud-home-row') ?? [])]
        .find((r) => r.querySelector('.iii-cloud-home-open')?.textContent === e)
        ?.hasAttribute('data-more')
    expect(more('billing', 'dev')).toBe(true)
    expect(more('billing', 'production')).toBe(true)
    expect(more('registry-2', 'dev')).toBe(false)
    expect(more('docs-site', 'production')).toBe(false)
  })

  it('while a project opens, the project in use, the Needs you items and the recent ones can not be pressed', async () => {
    await show(
      quiet({ agents: [agentRun('waiting_for_you', { question: 'Q?', question_source: 'agent' })] }),
      home.cloud,
      {
        'iii-cloud::project::use': () => new Promise(() => undefined),
      },
    )
    await click(rowButton('registry-2', 'dev'))
    expect(rowButton('release-control', 'production')?.getAttribute('aria-disabled')).toBe('true')
    const side = [...el.querySelectorAll('.iii-cloud-start-cols button.iii-cloud-listrow')] as HTMLButtonElement[]
    expect(side.length).toBeGreaterThan(2)
    // Focusable and `aria-disabled`, as the rows' Open: a press does nothing.
    expect(side.every((b) => b.getAttribute('aria-disabled') === 'true')).toBe(true)
  })

  it('an open that was given up on does not report a refusal later', async () => {
    let refuse: (e: Error) => void = () => undefined
    const late = new Promise((_, no) => {
      refuse = no
    })
    await show(quiet(), home.cloud, { 'iii-cloud::project::use': () => late })
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await click(rowButton('billing', 'dev'))
    await act(async () => void (await vi.advanceTimersByTimeAsync(20_000)))
    await click(btn('Stop waiting'))
    await act(async () =>
      refuse(Object.assign(new Error('billing no longer exists in iii cloud.'), { code: 'PROJECT_DELETED' })),
    )
    await act(async () => void (await Promise.resolve()))
    expect(text()).not.toContain("Couldn't open")
  })

  it('the account comes before the recent deployments in the column beside the cards', async () => {
    await show(quiet())
    const aside = el.querySelector('.iii-cloud-start-aside')!
    const account = aside.querySelector('[aria-label="Signed in"]')!
    const recent = aside.querySelector('[aria-label="Recent deployments"]')!
    expect(account.compareDocumentPosition(recent) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('an API key moving to a browser sign-in is asked in its own words, not "Sign out"', async () => {
    const key = { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: 'e-rc-test' }
    await show(quiet({ connection: { ...home.status.connection, method: 'api_key', api_key: key } }))
    await click(btn('Sign in with your browser'))
    expect(confirmed()).toContain('Sign in with your browser?')
    expect(confirmed()).not.toContain('Sign out of iii cloud?')
  })

  it('a cloud with no browser sign-in shows the sign-in screen, whose way is the key, not "below"', async () => {
    const error = { code: 'BROWSER_SIGN_IN_UNAVAILABLE', message: 'no' }
    await show(quiet({ connection: { ...signedOut, error } }))
    // The sign-in screen with its key form, not the notice with a button that would fail again.
    expect(text()).toContain('Sign in to iii cloud')
    expect(text()).toContain('Use an API key')
    expect(text()).not.toContain('Sign in with your browser')
    expect(btn('Sign in again')).toBeNull()
  })

  it('roles are shown capitalised, as iii cloud sends them in lowercase', async () => {
    await show(quiet())
    expect(text()).toContain('teams iii · Member, acme · Member')
    expect(text()).not.toMatch(/· member/)
  })
})
