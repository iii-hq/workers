// Home, the project selector and the New environment dialog: the three Home boards of the canvas ("Next").
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { blockingCount } from '../findings'
import { agent, TEAM } from '../fixtures/base'
import { AS_OF, boards } from '../fixtures/start'
import type { Status } from '../types'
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
  homeTone,
  mount,
  text,
  type,
  usePage,
  where,
} from './util'

usePage()
// The boards read as of 14:40 today: a deployment started at 14:37 has been going 3 minutes at that time, not at the clock's.
afterEach(() => vi.useRealTimers())

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const path = where
/** New environment, in the sidebar's environment menu; the reason it is off is the menu's line under it. */
const envMenu = () => el.querySelector('[role=menu][aria-label$=" environments"]')
const newEnvRow = () =>
  [...(envMenu()?.querySelectorAll('[role=menuitem]') ?? [])].find(
    (x) => x.textContent === 'New environment',
  ) as HTMLButtonElement
/** The top bar's project menu (canvas Ov1), and its team and account menu. */
const trigger = () => el.querySelector('button[aria-label^="Project:"]') as HTMLButtonElement
const teamTrigger = () => el.querySelector('button[aria-label^="Team:"]') as HTMLButtonElement
const items = () => [...el.querySelectorAll('[role=menu][aria-label="Projects on this machine"] [role=menuitemradio]')]
/** A row's button: its label names where it goes ("Open release-control · test (the check)"). */
const openRow = homeOpen
const uses = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)

describe('Home: an agent hand-off', () => {
  const ask = (question: string): Status => ({
    ...boards.home.status,
    secrets: [],
    agent: { ...agent('waiting_for_you'), question, question_source: 'agent' as const },
  })
  it("a real question is a need; a chat that didn't start is not", async () => {
    await mount(ask('Keep path:// for http?'), ctx({ at: 'start' }), cloudAnswers(boards.home.cloud))
    await settle()
    expect(text()).toContain('Keep path:// for http?')
    await mount(
      ask("The chat didn't start. Hand it off again from the page."),
      ctx({ at: 'start' }),
      cloudAnswers(boards.home.cloud),
    )
    await settle()
    // Home never creates or revives a chat. The project page owns that action.
    expect(text()).not.toContain("The chat didn't start")
    expect(btn('Hand off again')).toBeNull()
    expect(text()).not.toContain('asks you one thing')
  })

  it("an agent whose chat can't be read is said so, never shown as a question waiting now", async () => {
    const s = ask('Keep path:// for http?')
    const stale: Status = {
      ...s,
      agent: { ...s.agent!, unreachable: true, last_activity_at: '2026-12-07T14:48:00Z' },
    }
    await mount(stale, ctx({ at: 'start' }), cloudAnswers(boards.home.cloud))
    await settle()
    expect(text()).toContain("Can't reach your agent's chat · last heard")
    expect(text()).not.toContain('Keep path:// for http?')
  })
})

describe('Home (boards Ov12, Ov13)', () => {
  const needsYou = () => el.querySelector('[role=region][aria-label="Needs you"]')
  it('the bar, what needs you beside the cards, a row per environment: what needs you first, then what deploys', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(AS_OF)
    await board('home')
    await settle()
    expect(path()).toBe('Projects')
    const bar = el.querySelector('.cl-pagehead')?.textContent
    // The projects and the environments are said once, in the page head; the KPI strip has the environments' state.
    expect(bar).toContain('4 projects on this machine · 7 environments')
    expect(el.querySelector('.cl-kpis')?.textContent).toContain('of 7 live')
    expect(el.querySelector('.cl-tabs')?.textContent).toContain('as of 14:40')
    expect(bar).not.toContain('ana@example.com')
    // What needs the person, beside the cards: where, what waits, and the action.
    expect(needsYou()?.textContent).toMatch(
      /^Needs you12 values iii cloud doesn't have yet\. Your agent is fixing 4 problems\.release-control · test · since [\d:]+Open the check$/,
    )
    expect(homeNames()).toEqual(['release-control', 'billing', 'registry-2', 'docs-site'])
    // release-control's test waits on values: its row says its state first, then what waits, in one line.
    expect(homeTone('release-control', 'test')).toBe('warn')
    expect(homeCell('release-control', 'test', 'line')).toBe('The check needs you')
    // In each project, the chip that needs you or deploys comes first.
    expect(
      [...(homeGroup('release-control')?.querySelectorAll('.cl-envchip-name') ?? [])].map((x) => x.textContent),
    ).toEqual(['test', 'production'])
    expect(homeCell('billing', 'dev', 'now')).toBe('#13')
    expect(homeCell('billing', 'dev', 'line')).toBe('deploying')
    expect(homeCell('billing', 'dev', 'last')).toBe('starting the workers · 3 min so far')
    expect(homeTone('billing', 'dev')).toBe('info')
    expect(homeCell('release-control', 'production', 'now')).toBe('#21')
    expect(homeCell('registry-2', 'dev', 'now')).toBe('#6')
    expect(homeCell('registry-2', 'dev', 'line')).toBe('ready · 14:34')
    expect(homeCell('registry-2', 'dev', 'last')).toBe('9c04e7f · 14:34')
    expect(homeCell('registry-2', 'production', 'line')).toBe('not deployed yet')
    expect(homeCell('registry-2', 'production', 'last')).toBe('deploys when a pull request into main is merged')
    // The last deploy column says the newest one, with its commit.
    expect(homeGroup('registry-2')?.querySelector('.iii-cloud-prow-last')?.textContent).toContain('9c04e7f')
    // No bars and no footnote: a row says its state in words.
    expect(el.querySelector('[role=table] .iii-cloud-sbar')).toBeNull()
    expect(text()).not.toContain("Opening a project doesn't stop the others.")
  })

  it('Deployments tab: the newest of the projects here, as the cloud table; the way to iii cloud is in the page head', async () => {
    await mount(boards.home.status, ctx({ at: 'start', tab: 'deployments' }), cloudAnswers(boards.home.cloud))
    await settle()
    const recent = el.querySelector('[role=table][aria-label="Deployments"]')
    const items = [...(recent?.querySelectorAll('button[role=row]') ?? [])].map((x) => x.textContent)
    // One row per environment, its newest.
    expect(items.length).toBe(4)
    expect(items[0]).toMatch(/^#13billing · dev/)
    expect(el.querySelector('.cl-pagehead a[href="https://cloud.iii.dev"]')?.textContent).toContain('Open in iii cloud')
  })

  it('the Projects tab has no Recent deployments: each lives on its own tab', async () => {
    await board('home')
    await settle()
    expect(el.querySelector('[aria-label="Recent deployments"]')).toBeNull()
    expect(el.querySelector('[aria-label="Signed in"]')).toBeNull()
  })

  it('a check that found problems is a need: Needs you says how many lock Deploy, and the row says it too', async () => {
    const b = boards.home
    const s: Status = { ...b.status, secrets: [], agent: null, running_deploys: [] }
    await mount(s, ctx({ at: 'start' }), cloudAnswers(b.cloud))
    await settle()
    const n = blockingCount(s, s.project?.environment?.id ?? '')
    expect(n).toBeGreaterThan(0)
    const said = `The check found ${n} ${n === 1 ? 'problem' : 'problems'}.`
    expect(needsYou()?.textContent).toContain(said)
    expect(homeCell('release-control', 'test', 'line')).toBe('The check needs you')
  })

  it('a project not deployed yet has a hollow dot; a project letter is its own name, not the owner', async () => {
    await board('home')
    await settle()
    expect(el.querySelector('.iii-cloud-prow .cl-dot[data-tone=idle][data-ring]')).toBeTruthy()
    expect(homeGroup('registry-2')?.querySelector('.iii-cloud-tile')?.getAttribute('data-mark')).toBe('r')
  })

  it('nothing needs the person: no Needs you, and no row is tinted', async () => {
    const b = boards.home
    const s: Status = { ...b.status, secrets: [], agent: null, running_deploys: [], check: null }
    // release-control's test has been deployed once: nothing is its first check.
    const prod = b.cloud[`/teams/${TEAM.id}/environments/e-rc-prod/deployments`] as { deployments: object[] }
    const cloud = {
      ...b.cloud,
      [`/teams/${TEAM.id}/environments/e-rc-test/deployments`]: {
        deployments: [{ ...prod.deployments[0], id: 'dep-test-1', environment_id: 'e-rc-test' }],
      },
    }
    await mount(s, ctx({ at: 'start' }), cloudAnswers(cloud))
    await settle()
    expect(needsYou()).toBeNull()
    expect(el.querySelector('.iii-cloud-prow-main[data-tone]')).toBeNull()
    // A calm Home draws no all-good row (C8).
    expect(text()).not.toContain('Nothing needs you')
  })

  it("a deployment that failed is its row's own: Failed, what still serves, and the row takes the project up", async () => {
    const b = boards.home
    const dev = (b.cloud[`/teams/${TEAM.id}/environments/e-dev/deployments`] as { deployments: { number: number }[] })
      .deployments
    const answers = cloudAnswers({
      ...b.cloud,
      [`/teams/${TEAM.id}/environments/e-dev/deployments`]: {
        deployments: [{ ...dev[0], id: 'dep-f', number: 7, status: 'failed', current: false }, ...dev],
      },
    })
    const h = await mount({ ...b.status, secrets: [], agent: null }, ctx({ at: 'start' }), answers)
    await settle()
    expect(homeTone('registry-2', 'dev')).toBe('alert')
    expect(homeCell('registry-2', 'dev', 'now')).toBe('#7')
    expect(homeCell('registry-2', 'dev', 'line')).toBe('#7 failed')
    expect(homeCell('registry-2', 'dev', 'last')).toMatch(/^It still serves #6\. · since /)
    expect(needsYou()?.textContent).toMatch(/Failed #7\. It still serves #6\.registry-2 · dev · since [\d:]+Open/)
    await click(openRow('registry-2', 'dev'))
    expect(uses(h)).toEqual([
      { path: '/home/you/workspaces/registry', cloud_project_id: 'p-reg2', environment_id: 'e-dev', mode: 'worktree' },
    ])
  })

  it('the check that waits opens from its row and from Needs you', async () => {
    await board('home')
    await settle()
    await click(openRow('release-control', 'test'))
    expect(path()).toBe('Home / release-control · test / Check')
  })

  it('Needs you opens what waits', async () => {
    await board('home')
    await settle()
    await click(needsYou()?.querySelector('button.cl-row') ?? null)
    expect(path()).toBe('Home / release-control · test / Check')
  })
})

describe('The project selector (board Home2)', () => {
  it('All projects returns Home, and the path says Home too', async () => {
    await board('home-selector')
    await settle()
    expect(path()).toBe('Home / registry-2 · dev')
    await click(btn('Cloud'))
    expect(path()).toBe('Projects')
  })

  it('the project at the top is a button with its name, after the team; it opens Projects on this machine', async () => {
    await board('home-selector')
    await settle()
    expect(trigger().textContent).toBe('rregistry-2')
    expect(teamTrigger().textContent).toBe('iteam iiiMember')
    expect(items()).toHaveLength(0)
    await click(trigger())
    await settle()
    expect(el.querySelector('[role=menu]')?.getAttribute('aria-label')).toBe('Projects on this machine')
    expect(items().map((i) => i.textContent)).toEqual([
      'rregistry-2dev live · team iii',
      'bbillingdev deploying #13 · team acme',
      'rrelease-controltest needs you · team iii',
      'ddocs-siteproduction not deployed yet · team iii',
    ])
    expect(items()[0].getAttribute('aria-checked')).toBe('true')
    // Then a separator and Add a project; no Home item.
    const menu = el.querySelector('[role=menu]')!
    expect(menu.querySelector('hr')).not.toBeNull()
    expect([...menu.querySelectorAll('[role=menuitem]')].map((i) => i.textContent)).toEqual(['Add a project'])
    expect(menu.textContent).not.toMatch(/Home/)
  })

  it('choosing another project opens it with project::use; choosing the one in use sends nothing', async () => {
    const h = await board('home-selector')
    await settle()
    await click(trigger())
    await settle()
    await click(items()[0])
    expect(uses(h)).toEqual([])
    await click(items()[1])
    expect(uses(h)).toEqual([
      {
        path: '/home/you/workspaces/billing',
        cloud_project_id: 'p-billing',
        environment_id: 'e-billing-dev',
        mode: 'worktree',
      },
    ])
  })

  it('Add a project from the menu', async () => {
    await board('home-selector')
    await settle()
    await click(trigger())
    await click(btn('Add a project'))
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Add a project')
  })

  it('while project::use runs, the pane says which project is opening; the line goes once it answers', async () => {
    let answer: (v: unknown) => void = () => undefined
    const pending = new Promise((r) => {
      answer = r
    })
    await board('home-selector', {}, { 'iii-cloud::project::use': () => pending })
    await settle()
    expect(el.querySelector('.iii-cloud-switching')).toBeNull()
    await click(trigger())
    await click(items()[1])
    expect(el.querySelector('[role=status].iii-cloud-switching')?.textContent).toBe('Opening billing…')
    await act(async () => answer({}))
    await settle()
    expect(el.querySelector('.iii-cloud-switching')).toBeNull()
  })

  it('a Member: New environment is off, and says why', async () => {
    await board('home-selector')
    await settle()
    expect(newEnvRow().disabled).toBe(true)
    expect(envMenu()?.textContent).toContain('Only Owners and Admins of team iii add one')
    expect(el.querySelector('[role=dialog]')).toBeNull()
    // Who is signed in, and as what, is the top bar's team menu.
    expect(teamTrigger().textContent).toContain('Member')
    expect(el.querySelector('[role=menu][aria-label="Account"]')).toBeNull()
    await click(teamTrigger())
    expect(el.querySelector('[role=menu][aria-label="Account"]')?.textContent).toContain('Signed in as')
  })

  it('an API key: it needs a browser sign-in', async () => {
    const b = boards['home-selector']
    const status = {
      ...b.status,
      connection: {
        ...b.status.connection,
        teams: [{ ...TEAM, role: 'admin' }],
        method: 'api_key' as const,
        api_key: { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: 'e-dev' },
      },
    }
    await mount(status, ctx(b.context), cloudAnswers(b.cloud))
    await settle()
    expect(newEnvRow().disabled).toBe(true)
    expect(envMenu()?.textContent).toContain('needs a browser sign-in')
    // The project menu can't add one either: disabled, with the reason.
    await click(trigger())
    const add = [...el.querySelectorAll('[role=menuitem]')].find((i) => i.textContent === 'Add a project')
    expect(add?.hasAttribute('disabled')).toBe(true)
    expect(el.querySelector('[role=menu][aria-label="Projects on this machine"]')?.textContent).toContain(
      'Adding one needs a browser sign-in',
    )
  })
})

describe('New environment (board Home3)', () => {
  const dialog = () => el.querySelector('[role=dialog]')

  it('an Admin: the button opens the dialog with the form, the notice and the buttons of the board', async () => {
    const b = boards['home-selector']
    const admin = boards['home-new-env'].status
    await mount(admin, ctx(b.context), cloudAnswers(b.cloud))
    await settle()
    const row = newEnvRow()
    expect(row.disabled).toBe(false)
    await click(row)
    expect(dialog()?.querySelector('h2')?.textContent).toBe('New environment in registry-2')
    expect(dialog()?.textContent).toContain('It runs the compose file you pick, from the branch you pick.')
    // The compose file and the branch are picked here, the selected environment's file and the default branch first.
    expect(dialog()?.querySelector<HTMLSelectElement>('#iii-cloud-ne-file')?.value).toBe('worker-compose.yaml')
    expect(dialog()?.querySelector<HTMLSelectElement>('#iii-cloud-ne-branch')?.value).toBe('main')
    expect(teamTrigger().textContent).toContain('Admin')
  })

  it('the board as it is: name typed, address, branch, the three cards, the notice, the links', async () => {
    await board('home-new-env')
    await settle()
    const d = dialog()!
    expect((d.querySelector('#iii-cloud-ne-name') as HTMLInputElement).value).toBe('staging')
    expect(d.textContent).toContain(
      'Its address will be registry-2-staging.iii.cloud. Lowercase letters, digits and hyphens.',
    )
    expect((d.querySelector('#iii-cloud-ne-branch') as HTMLInputElement).value).toBe('main')
    expect(d.textContent).toContain(
      'Its first checked deploy gives it its own branch, iii-cloud/staging. main is never pushed.',
    )
    expect([...d.querySelectorAll('[role=radio]')].map((r) => r.textContent)).toEqual([
      'devrecommended for a trial',
      'productioncopies production secrets',
      'Start emptyyou set everything',
    ])
    expect(d.querySelector('[role=radio][aria-checked=true]')?.textContent).toContain('dev')
    expect(d.textContent).toContain(
      'staging shows under Environments as Not deployed yet, and the page opens it. Its first deploy goes through the check, like every deploy from this machine.',
    )
    expect(d.querySelector('a')?.textContent).toBe("Set it up in iii cloud's website instead (opens in a new tab)")
    expect(d.querySelector('a')?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry-2/dev/new-environment')
    expect(btn('Cancel')).toBeTruthy()
    expect(btn('Create staging')).toBeTruthy()
  })

  it('Cancel closes it and sends nothing', async () => {
    const h = await board('home-new-env')
    await settle()
    await click(btn('Cancel'))
    expect(dialog()).toBeNull()
    expect(h.calls.filter((c) => c.id.includes('create'))).toEqual([])
  })

  it('Create makes the environment with create_environment, copying dev, uses it, and the page opens it', async () => {
    const b = boards['home-new-env']
    const NEW = { id: 'e-stg', name: 'staging', production: false, branch: 'main' }
    // The worker selects it only on `use`, as it does: create alone leaves the selection as it was.
    let made = false
    const status = (() =>
      made
        ? {
            ...b.status,
            project: {
              ...b.status.project!,
              environment: { ...NEW, manifest: 'worker-compose.yaml', url: null },
              environments: [...b.status.project!.environments, NEW],
            },
          }
        : b.status) as unknown as Status
    const h = await mount(status, ctx(b.context), {
      ...cloudAnswers(b.cloud!),
      'iii-cloud::project::create_environment': () => ({
        project_id: 'p-reg2',
        environment_id: 'e-stg',
        cloud_projects: [],
      }),
      'iii-cloud::project::use': () => {
        made = true
        return {}
      },
    })
    await settle()
    await click(btn('Create staging'))
    await settle()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::project::create_environment').map((c) => c.payload)).toEqual([
      {
        cloud_project_id: 'p-reg2',
        name: 'staging',
        branch: 'main',
        manifest: 'worker-compose.yaml',
        copy_from: 'e-dev',
      },
    ])
    expect(h.calls.find((c) => c.id === 'iii-cloud::project::use')?.payload).toMatchObject({
      cloud_project_id: 'p-reg2',
      environment_id: 'e-stg',
    })
    expect(dialog()).toBeNull()
    expect(path()).toBe('Home / registry-2 · staging')
    expect(text()).toContain('staging')
  })

  it.each([
    ['production', true],
    ['staging', undefined],
  ])('in a project with no production, %s is made with production %s (D-346)', async (newEnv, production) => {
    const b = boards['home-new-env']
    const project = b.status.project!
    // What was tried went from a branch of its own.
    const tried = <E extends { name: string; production?: boolean }>(all: E[]) =>
      all.filter((e) => !e.production).map((e) => (e.name === 'dev' ? { ...e, branch: 'iii-cloud/dev' } : e))
    const listed = project.cloud_projects?.map((c) => ({ ...c, environments: c.environments && tried(c.environments) }))
    const status = {
      ...b.status,
      project: { ...project, environments: tried(project.environments), cloud_projects: listed },
    }
    const h = await mount(status, ctx({ ...b.context, newEnv } as never), {
      ...cloudAnswers(b.cloud!),
      'iii-cloud::project::create_environment': new Error('stop'),
    })
    await settle()
    expect(document.body.textContent?.includes('Deploys when a pull request into main is merged.')).toBe(!!production)
    // Production has the project's own address, and begins without what is only on the other branch (D-358, D-353).
    const without = "dev runs iii-cloud/dev. What is only there doesn't go to production until it is on main."
    expect(document.body.textContent?.includes(without)).toBe(!!production)
    const address = production ? 'registry-2.iii.cloud' : 'registry-2-staging.iii.cloud'
    expect(document.body.textContent).toContain(`Its address will be ${address}. Lowercase`)
    await click(btn(`Create ${newEnv}`))
    await settle()
    const made = h.calls.filter((c) => c.id === 'iii-cloud::project::create_environment').map((c) => c.payload)
    expect(made).toHaveLength(1)
    expect(made[0]).toMatchObject({ name: newEnv, copy_from: 'e-dev' })
    expect(made[0]?.production).toBe(production)
  })

  it('a name iii cloud would refuse keeps Create off, and says why; capitals and spaces are typed its way', async () => {
    await board('home-new-env')
    await settle()
    await type(el.querySelector('#iii-cloud-ne-name'), 'Not Valid')
    expect((el.querySelector('#iii-cloud-ne-name') as HTMLInputElement).value).toBe('not-valid')
    expect((btn('Create not-valid') as HTMLButtonElement).disabled).toBe(false)
    await type(el.querySelector('#iii-cloud-ne-name'), 'qa.1')
    expect((btn('Create qa.1') as HTMLButtonElement).disabled).toBe(true)
    expect(dialog()?.textContent).toContain(
      "qa.1 can't be an environment name: use lowercase letters, digits and hyphens, at most 30.",
    )
    await type(el.querySelector('#iii-cloud-ne-name'), 'dev')
    expect((btn('Create dev') as HTMLButtonElement).disabled).toBe(true)
    expect(dialog()?.textContent).toContain('The project already has an environment named dev. Pick another name.')
  })

  it('a Member never gets the dialog, even from a route that asks for it', async () => {
    const b = boards['home-new-env']
    await mount(boards['home-selector'].status, ctx(b.context), cloudAnswers(b.cloud!))
    await settle()
    expect(dialog()).toBeNull()
  })
})
