// Home, the project selector and the New environment dialog: the three Home boards of the canvas ("Next").
import { describe, expect, it, vi } from 'vitest'
import { TEAM } from '../fixtures/base'
import { boards } from '../fixtures/start'
import type { Status } from '../types'
import { board, btn, click, cloudAnswers, ctx, el, flush, mount, text, type, usePage } from './util'

vi.mock('@iii-dev/console-ui', async () => await import('./console-ui-mock'))
vi.mock('@iii-dev/console-ui/hooks', async () => await import('./hooks-mock'))

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const path = () => el.querySelector('[role=toolbar] nav')?.textContent
const names = () =>
  [...el.querySelectorAll('[aria-label="Projects on this machine"] [role=row] .iii-cloud-start-name')].map(
    (n) => n.firstChild?.textContent,
  )
const rowOf = (name: string) =>
  [...el.querySelectorAll('[aria-label="Projects on this machine"] [role=row]')].find(
    (r) => r.querySelector('.iii-cloud-start-name')?.firstChild?.textContent === name,
  )
const chips = (name: string) =>
  [...(rowOf(name)?.querySelectorAll('.iii-cloud-start-chip') ?? [])].map((c) => c.textContent)
const latest = () => [...el.querySelectorAll('.iii-cloud-start-late')]
const newEnvRow = () =>
  [...el.querySelectorAll('aside [role=row]')].find((x) => x.textContent?.startsWith('New environment')) as HTMLElement
const trigger = () => el.querySelector('button.iii-cloud-sel') as HTMLButtonElement
const items = () => [...el.querySelectorAll('[role=menuitemradio]')]
const uses = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::project::use').map((c) => c.payload)

describe('Home (board Home1)', () => {
  it('the path and bar, Needs you with the check of the project in use, the projects with a chip per environment', async () => {
    await board('home')
    await settle()
    expect(path()).toBe('Home')
    const bar = el.querySelector('[role=toolbar]')?.textContent
    expect(bar).toContain('your projects on this machine')
    expect(bar).toContain('ana@iii.dev · teams iii, acme')
    expect(bar).toContain('as of 14:40')
    // Needs you: one thing, in release-control.
    const needs = el.querySelector('section[aria-labelledby=iii-cloud-home-needs]')
    expect(needs?.querySelector('h2')?.textContent).toBe('Needs you')
    expect(needs?.textContent).toContain('1 thing, in release-control')
    expect(needs?.textContent).toContain('The check on release-control · test needs 3 values only you have')
    expect(needs?.textContent).toContain(
      'Your agent is fixing 4 problems meanwhile. Nothing deploys until you give them.',
    )
    expect(needs?.querySelector('button')?.textContent).toBe('Open the check')
    // The list: today's rows, and under each project a chip per environment.
    expect(el.querySelector('[role=region][aria-label="4 projects"]')).not.toBeNull()
    expect(names()).toEqual(['release-control', 'registry-2', 'billing', 'docs-site'])
    expect(chips('registry-2')).toEqual(['productionnot deployed', 'devlive'])
    expect(chips('billing')).toEqual(['productionlive', 'devdeploying'])
    expect(chips('release-control')).toEqual(['productionlive', 'testneeds you'])
    expect(chips('docs-site')).toEqual(['productionnot deployed'])
    expect(rowOf('billing')?.querySelector('.iii-cloud-start-state')?.textContent).toBe(
      'dev · deployment #13 is starting the workers · 3 min so far',
    )
    expect(rowOf('release-control')?.querySelector('.iii-cloud-start-state')?.textContent).toBe(
      'test · not deployed yet · the check needs 3 values from you, and your agent is fixing 4 problems',
    )
    expect(text()).toContain("Opening a project doesn't stop the others.")
  })

  it('Latest deploys: the newest across the projects, each bar to one scale, and the way to iii cloud', async () => {
    await board('home')
    await settle()
    const panel = el.querySelector('[role=region][aria-label="Latest deploys"]')
    expect(panel?.querySelector('.iii-cloud-panel-end')?.textContent).toBe('stages to scale, full bar 3 min 40 s')
    expect(latest().map((r) => r.querySelector('.iii-cloud-start-late-head')?.textContent)).toEqual([
      'billing · dev#1314:37',
      'registry-2 · dev#614:34',
      'release-control · production#2111:48',
      'billing · production#1211:02',
      'registry-2 · dev#502:18',
    ])
    const lines = latest().map((r) => r.lastElementChild?.textContent)
    expect(lines[0]).toBe('deploying · starting the workers, 3 min so far')
    // registry-2 is not the selected project: where its deploys started is unknown, so only who started them.
    expect(lines[1]).toBe('live · you · 3 min 14 s')
    expect(lines[4]).toMatch(/^replaced · .* · 3 min 12 s$/)
    // Five parts a bar; the running one is filled, the replaced one is the lighter bar.
    const bars = [...el.querySelectorAll('.iii-cloud-start-late .iii-cloud-sbar')]
    expect(bars.map((b) => b.getAttribute('data-size'))).toEqual(['row', 'row', 'row', 'row', 'row'])
    expect(bars[0].querySelectorAll('.iii-cloud-sbar-part')).toHaveLength(5)
    expect(bars[0].querySelectorAll('[data-state=run] .iii-cloud-sbar-fill')).toHaveLength(1)
    expect(bars[4].hasAttribute('data-past')).toBe(true)
    expect(bars[1].hasAttribute('data-past')).toBe(false)
    expect(btn('All deployments in iii cloud')).toBeNull()
    expect(el.querySelector('a[href="https://cloud.iii.dev"]')?.textContent).toBe('All deployments in iii cloud')
  })

  it('nothing needs the person: no Needs you', async () => {
    const b = boards.home
    const s: Status = { ...b.status, secrets: [], agent: null, running_deploys: [] }
    await mount(s, ctx({ at: 'start' }), cloudAnswers(b.cloud))
    await settle()
    expect(el.querySelector('section[aria-labelledby=iii-cloud-home-needs]')).toBeNull()
    expect(text()).not.toContain('Needs you')
  })

  it('a deployment that failed over what served is a thing that needs the person; a held one in another project too', async () => {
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
    const needs = el.querySelector('section[aria-labelledby=iii-cloud-home-needs]')
    expect(needs?.textContent).toContain('1 thing, in registry-2')
    expect(needs?.textContent).toContain('Deployment #7 of registry-2 · dev failed')
    expect(needs?.textContent).toContain('It still serves #6.')
    await click(btn('Open'))
    expect(uses(h)).toEqual([
      { path: '/home/you/workspaces/registry', cloud_project_id: 'p-reg2', environment_id: 'e-dev', mode: 'worktree' },
    ])
  })

  it('Open the check goes to the check of the project in use', async () => {
    await board('home')
    await settle()
    await click(btn('Open the check'))
    expect(path()).toBe('Home / release-control · test / Deploy')
  })
})

describe('The project selector (board Home2)', () => {
  it('the Home icon returns Home, and the breadcrumb says Home too', async () => {
    await board('home-selector')
    await settle()
    expect(path()).toBe('Home / registry-2 · dev')
    await click(btn('Home'))
    expect(path()).toBe('Home')
  })

  it('the project at the top is a button with its name and team; it opens Projects on this machine', async () => {
    await board('home-selector')
    await settle()
    expect(trigger().textContent).toBe('rregistry-2team iii')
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
    expect(path()).toBe('Home / Add a project')
  })

  it('a Developer: New environment is off, and says why', async () => {
    await board('home-selector')
    await settle()
    const row = newEnvRow()
    expect(row.getAttribute('aria-disabled')).toBe('true')
    expect(row.textContent).toContain('Only Owners and Admins of team iii add one')
    expect(el.querySelector('[role=dialog]')).toBeNull()
    expect(text()).toContain('ana@iii.dev · Developer')
  })

  it('an API key: it needs a browser sign-in', async () => {
    const b = boards['home-selector']
    const status = {
      ...b.status,
      connection: {
        ...b.status.connection,
        teams: [{ ...TEAM, role: 'Admin' }],
        method: 'api_key' as const,
        api_key: { secret: 'IIICLOUD_API_KEY', team_id: TEAM.id, environment_id: 'e-dev' },
      },
    }
    await mount(status, ctx(b.context), cloudAnswers(b.cloud))
    await settle()
    const row = newEnvRow()
    expect(row.getAttribute('aria-disabled')).toBe('true')
    expect(row.textContent).toContain('needs a browser sign-in')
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
    expect(row.getAttribute('aria-disabled')).not.toBe('true')
    await click(row)
    expect(dialog()?.querySelector('h2')?.textContent).toBe('New environment in registry-2')
    expect(dialog()?.textContent).toContain('It runs the compose file you pick, from the branch you pick.')
    // The compose file and the branch are picked here, the selected environment's file and the default branch first.
    expect(dialog()?.querySelector<HTMLSelectElement>('#iii-cloud-ne-file')?.value).toBe('worker-compose.yaml')
    expect(dialog()?.querySelector<HTMLSelectElement>('#iii-cloud-ne-branch')?.value).toBe('main')
    expect(text()).toContain('bruno@iii.dev · Admin')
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
      'Its first assisted deploy gives it its own branch, iii-cloud/staging. main is never pushed.',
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
    expect(d.querySelector('a')?.textContent).toBe("Set it up in iii cloud's console instead")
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

  it('Create makes the environment with create_environment, copying dev, and the page opens it', async () => {
    const b = boards['home-new-env']
    const NEW = { id: 'e-stg', name: 'staging', production: false, branch: 'main' }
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
      'iii-cloud::project::create_environment': () => {
        made = true
        return { project_id: 'p-reg2', environment_id: 'e-stg', cloud_projects: [] }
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
    expect(dialog()).toBeNull()
    expect(path()).toBe('Home / registry-2 · staging')
    expect(text()).toContain('staging')
  })

  it('a name iii cloud would refuse keeps Create off', async () => {
    await board('home-new-env')
    await settle()
    await type(el.querySelector('#iii-cloud-ne-name'), 'Not valid')
    expect((btn('Create Not valid') as HTMLButtonElement).disabled).toBe(true)
    expect(dialog()?.textContent).toContain('Lowercase letters, digits and hyphens, at most 30.')
  })

  it('a Developer never gets the dialog, even from a route that asks for it', async () => {
    const b = boards['home-new-env']
    await mount(boards['home-selector'].status, ctx(b.context), cloudAnswers(b.cloud!))
    await settle()
    expect(dialog()).toBeNull()
  })
})
