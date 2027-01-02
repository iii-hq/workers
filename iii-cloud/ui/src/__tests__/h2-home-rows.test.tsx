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
  homeOpen,
  menuItem,
  mount,
  openMenu,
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
const rowButton = homeOpen
const devBilling = `/teams/${ACME.id}/environments/e-billing-dev/deployments`
const prodBilling = `/teams/${ACME.id}/environments/e-billing-prod/deployments`

describe('Rows', () => {
  it('the state first, the need after; no clamp, and the sentence, the name and the button carry a title', async () => {
    await show(home.status)
    expect(homeCell('release-control', 'test', 'line')).toBe('The check needs you')
    expect(el.querySelector('.iii-cloud-clamp2')).toBeNull()
    // The chip's tooltip has the whole sentence; the name carries a title too.
    expect(homeCell('release-control', 'test', 'last')).toContain('Your agent is fixing 4 problems')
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
    expect(card?.querySelector('button.cl-envchip')).toBeNull()
    await openMenu('billing')
    expect(menuItem('billing', 'Remove from this machine')).toBeTruthy()
    // Its project is still read in iii cloud (what it holds or failed there is said); the folder is never touched.
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(false)
  })

  it("one environment that can't be read says so, and the count of environments is left out", async () => {
    const { [prodBilling]: _gone, ...cloud } = home.cloud
    await show(quiet(), cloud)
    expect(homeCell('billing', 'production', 'line')).toBe("couldn't be read")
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
    expect(homeCell('billing', 'dev', 'now')).toBe('#13')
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
    // billing's production is read by its row's second reader: the error is said, and its chip keeps #12.
    expect(text()).toContain("Couldn't read billing from iii cloud")
    expect(homeCell('billing', 'production', 'now')).toBe('#12')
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
    expect(el.querySelector('.iii-cloud-ptable')?.hasAttribute('data-opening')).toBe(true)
    // While a call runs a chip says so with aria-disabled (it keeps focus), not disabled.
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
    // Not pressable while the worker is gone: the chip says why, as its title, and the page has the sentence once.
    expect(rowButton('registry-2', 'dev')?.getAttribute('aria-disabled')).toBe('true')
    expect(homeCell('registry-2', 'dev', 'last')).toBe(LOCKED_WHY)
    expect(el.querySelector('[hidden]')?.textContent ?? el.textContent).toContain(LOCKED_WHY)
  })
})

describe('Deployments tab', () => {
  it('one row per environment, its newest, with a time on other days; each row opens its deployment', async () => {
    const old = (home.cloud[prodBilling] as { deployments: { created_at: string }[] }).deployments
    const cloud = {
      ...home.cloud,
      [prodBilling]: {
        deployments: [{ ...old[0], created_at: new Date(Date.now() - 3 * 86_400_000).toISOString() }],
      },
    }
    const h = await mount(quiet(), ctx({ at: 'start', tab: 'deployments' }), cloudAnswers(cloud))
    await settle()
    const table = el.querySelector('[role=table][aria-label="Deployments"]')
    const rows = [...(table?.querySelectorAll('button[role=row]') ?? [])]
    // dev of billing, dev of registry-2, production of release-control, production of billing: one each.
    expect(rows).toHaveLength(4)
    expect(rows.find((r) => r.textContent?.includes('billing · production'))?.textContent).toMatch(
      /Live.*\d+ \w+ \d\d:\d\d/,
    )
    await click(rows[0] as HTMLElement)
    expect(h.calls.find((c) => c.id === 'iii-cloud::project::use')?.payload).toMatchObject({
      cloud_project_id: 'p-billing',
      environment_id: 'e-billing-dev',
    })
  })
})

describe('The account', () => {
  it('roles beside the teams (the Account tab); the team only with more than one, the role in the peek', async () => {
    await mount(quiet(), ctx({ at: 'start', tab: 'account' }), cloudAnswers(home.cloud))
    await settle()
    expect(text()).toMatch(/Signed in as \S+@\S+ · teams iii · Member, acme · Member/)
    expect(text()).not.toContain('ana@example.com')
  })

  it('the peek has the team only with more than one, and the role always', async () => {
    await show(quiet())
    await click(homeGroup('billing')?.querySelector('button[aria-label^="Show billing"]') ?? null)
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-peek')?.textContent).toContain('team acme · Member')
    await click(homeGroup('release-control')?.querySelector('button[aria-label^="Show release-control"]') ?? null)
    expect(homeGroup('release-control')?.querySelector('.iii-cloud-prow-peek')?.textContent).toMatch(/Member/)
  })

  it("the repository is shown only when it isn't the name", async () => {
    await show(quiet())
    await click(homeGroup('billing')?.querySelector('button[aria-label^="Show billing"]') ?? null)
    await click(homeGroup('registry-2')?.querySelector('button[aria-label^="Show registry-2"]') ?? null)
    expect(homeGroup('billing')?.querySelector('.iii-cloud-prow-peek')?.textContent).not.toContain('iii-hq/billing')
    expect(homeGroup('registry-2')?.querySelector('.iii-cloud-prow-peek')?.textContent).toContain('iii-hq/registry')
  })

  it('Sign out and Switch account always ask, even when nothing is going on; the browser sign-in too', async () => {
    const h = await mount(quiet(), ctx({ at: 'start', tab: 'account' }), cloudAnswers(home.cloud))
    await settle()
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
    const h = await mount(s, ctx({ at: 'start', tab: 'account' }), cloudAnswers(home.cloud))
    await settle()
    expect(text()).toContain('reaches release-control · test')
    expect(text()).toContain('Adding a project needs a browser sign-in.')
    expect(text()).toContain('3 more projects on this machine need a browser sign-in.')
    expect(btn('Add a project')).toBeNull()
    expect(text()).not.toContain('Recent deployments')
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
    expect(needs()?.textContent).toContain('Needs you')
    expect(el.querySelector('h2[tabindex="-1"]')?.textContent).toBe('Projects')
    expect(el.querySelector('.cl-pagehead')?.textContent).not.toMatch(/4 4 projects/)
  })

  it('the chip is a button of its own: its name says the environment, its tooltip the sentence', async () => {
    await show(home.status)
    const b = rowButton('release-control', 'test')!
    expect(b.textContent).toContain('test')
    expect(homeCell('release-control', 'test', 'last')).toContain('values iii cloud')
  })

  it('on a phone: Add a project is under the title; the team is with the project', async () => {
    ui.narrow = true
    await show(quiet())
    expect([...el.querySelectorAll('.cl-pagehead-actions button')].map((x) => x.textContent)).toEqual(['Add a project'])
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
    await openMenu('billing')
    const remove = menuItem('billing', 'Remove from this machine')
    expect(remove).toBeTruthy()
    expect(homeGroup('billing')?.querySelectorAll('[role=menuitem]')).toHaveLength(1)
    await click(remove ?? null)
    expect(confirmed()).toContain('already gone')
    expect(confirmed()).not.toContain('Your folder')
  })

  it('the menu keeps Remove on a desktop, and a folder that is there still says it stays', async () => {
    await show(quiet(), home.cloud, { 'iii-cloud::project::forget': forgotten })
    await openMenu('billing')
    expect(menuItem('billing', 'Remove from this machine')).toBeTruthy()
    await click(menuItem('billing', 'Remove from this machine') ?? null)
    expect(confirmed()).toContain('stays')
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
    const side = [...(needs()?.querySelectorAll('button.cl-row') ?? [])]
    expect(side.length).toBeGreaterThan(0)
    // Focusable and `aria-disabled`, as the chips: a press does nothing.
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

  it('an API key moving to a browser sign-in is asked in its own words, not "Sign out"', async () => {
    const key = { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: 'e-rc-test' }
    const s = quiet({ connection: { ...home.status.connection, method: 'api_key', api_key: key } })
    await mount(s, ctx({ at: 'start', tab: 'account' }), cloudAnswers(home.cloud))
    await settle()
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
    await mount(quiet(), ctx({ at: 'start', tab: 'account' }), cloudAnswers(home.cloud))
    await settle()
    expect(text()).toContain('teams iii · Member, acme · Member')
    expect(text()).not.toMatch(/· member/)
  })
})
