// Add a project (canvas Ov14 to Ov19): step 1 (a folder of this machine, a project in iii cloud), step 2 (the
// review of what goes to iii cloud, or iii cloud cannot see the repository), and what the button does.
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { cloneCommand } from '../AddFolder'
import { CloudPage } from '../CloudPage'
import { boards } from '../fixtures'
import { apiPath, base, ENV, project, TEAM } from '../fixtures/base'
import { chosen, DEV, FILE, notImported, registry } from '../fixtures/setup'
import { hubOf } from '../hub'
import { assistedHow, plainMessage } from '../model'
import type { Status } from '../types'
import { type Call, fakeHost } from './host'
import { board, btn, click, cloudAnswers, ctx, el, flush, mount, root, text, type, ui, usePage, where } from './util'

usePage()

const radios = (group: string) => [...el.querySelectorAll(`[role=radiogroup][aria-label="${group}"] [role=radio]`)]
const radio = (group: string, label: string) => radios(group).find((r) => r.textContent?.startsWith(label))
const of = (h: { calls: Call[] }, id: string) => h.calls.filter((c) => c.id === id).map((c) => c.payload)
/** The page's own calls, without the status and the reads. */
const sent = (h: { calls: Call[] }) =>
  h.calls
    .map((c) => c.id)
    .filter((id) => id !== 'iii-cloud::status' && id !== 'iii-cloud::api' && id !== 'iii-cloud::folders')
/** The review's rows: label to its value (first line), note and Change. */
const detail = (label: string) => {
  const r = [...el.querySelectorAll('.iii-cloud-detail')].find(
    (x) => x.querySelector('.iii-cloud-detail-label')?.textContent === label,
  )
  return r
    ? {
        value: r.querySelector('.iii-cloud-detail-value')?.firstChild?.textContent,
        note: r.querySelector('.iii-cloud-detail-note')?.textContent,
        change: r.querySelector('button') as HTMLButtonElement | null,
      }
    : null
}
const labels = () => [...el.querySelectorAll('.iii-cloud-detail-label')].map((l) => l.textContent)
const changeOf = (label: string) => detail(label)?.change
const opened = () => [...el.querySelectorAll('.iii-cloud-detail-open .iii-cloud-setup-label')].map((x) => x.textContent)
/** The one action of step 2, in the bar at the bottom. */
const go = () => el.querySelector('.iii-cloud-add-foot button[data-variant=primary]') as HTMLButtonElement | null
const note = () => el.querySelector('.iii-cloud-add-foottext')?.textContent
const stepOf = () => el.querySelector('.iii-cloud-add-steps')?.getAttribute('aria-label')
/** A status that takes the project up once `project::use` was called, as the worker does. */
const takesUp = (s: Status, env: { id: string; name: string; production: boolean; branch: string }) => {
  let used = false
  return {
    status: (() =>
      used
        ? {
            ...s,
            project: {
              ...s.project!,
              workspace: { mode: 'worktree' as const, path: '~/workspaces/registry-iii-cloud', branch: 'b' },
              environment: { ...env, manifest: FILE, url: null },
              environments: [env],
            },
          }
        : s) as unknown as Status,
    use: () => {
      used = true
      return {}
    },
  }
}

describe('step 2: the review of a project iii cloud does not have yet (Ov16)', () => {
  it('a team whose role cannot create says so above Create', async () => {
    const b = boards['setup-new']
    const member = {
      ...b.status,
      connection: { ...b.status.connection, teams: b.status.connection.teams.map((t) => ({ ...t, role: 'Member' })) },
    } as Status
    await mount(member, ctx(b.context), cloudAnswers(b.cloud ?? {}))
    expect(note()).toContain('takes Owner or Admin. You are Member.')
  })

  it('the rows, filled with what the page found, and the step the person is on', async () => {
    await board('setup-new')
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Put registry on iii cloud')
    expect(text()).toContain('iii cloud has no project built from iii-hq/registry yet.')
    expect(labels()).toEqual(['Folder', 'Project', 'First environment', 'Compose file', 'Your agent'])
    expect(detail('Folder')).toMatchObject({
      value: '~/workspaces/registry',
      note: 'iii-hq/registry on GitHub · you are on main · 4 uncommitted changes stay in your folder',
    })
    expect(detail('Project')).toMatchObject({
      value: 'New project · registry',
      note: 'No project in team iii is built from this repository yet. In team iii.',
    })
    expect((el.querySelector('#iii-cloud-np-env') as HTMLInputElement).value).toBe('test')
    expect(text()).toContain('Not production: after the check passes, your agent can deploy it for you.')
    expect(detail('Compose file')).toMatchObject({
      value: FILE,
      note: "The file the cloud runs · 1 of 2 on GitHub's main (api/worker-compose.yaml is the other) · Has its iii cloud settings · 9 workers",
    })
    expect(detail('Your agent')?.value).toBe('It works in a separate copy of what is committed')
    expect(detail('Your agent')?.note).toContain('the 4 uncommitted changes are not in the separate copy')
    expect(el.querySelector('.iii-cloud-add-access')?.textContent).toBe('iii cloud can see iii-hq/registry')
    // What happens next, and the bar with the one action.
    expect(text()).toContain('Create registry and its test environment')
    expect(text()).toContain('Deploy test')
    expect(note()).toBe('Creates 1 project and 1 environment in iii cloudNothing deploys yet.')
    expect(go()?.textContent).toBe('Create')
    expect(go()?.disabled).toBe(false)
  })

  it('Escape closes the sheet, as its Close button does', async () => {
    // Opened from Projects (`adding`): there is a page to go back to, so the sheet has Close.
    await board('setup-new', ctx({ at: 'setup', step: 'confirm', adding: true }))
    const sheet = () => el.querySelector('[role=dialog][aria-label="Add a project"]')
    expect(sheet()?.querySelector('button[aria-label="Close"]')).toBeTruthy()
    await act(async () => {
      sheet()?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    })
    await flush()
    expect(sheet()).toBeNull()
  })

  it('the first environment names a production one with the pull request, and a bad name waits with the rule', async () => {
    await board('setup-new')
    // The name turns Production on; turned off again, the hint says the name misleads.
    await type(el.querySelector('#iii-cloud-np-env'), 'prod')
    expect(el.querySelector('.iii-cloud-optcard:has(input:checked)')?.textContent).toContain('Production')
    expect(text()).toContain('Deploys when a pull request into main is merged.')
    expect(text()).toContain('Deploy prod')
    // Capitals and spaces are typed the way iii cloud takes them; a name that stops being production turns it off.
    await type(el.querySelector('#iii-cloud-np-env'), 'My Staging')
    expect((el.querySelector('#iii-cloud-np-env') as HTMLInputElement).value).toBe('my-staging')
    expect(el.querySelector('.iii-cloud-optcard:has(input:checked)')?.textContent).toContain('Not production')
    expect(go()?.disabled).toBe(false)
    await type(el.querySelector('#iii-cloud-np-env'), 'qa.1')
    expect(text()).toContain('Lowercase letters, digits and hyphens, at most 30.')
    expect(el.querySelector('#iii-cloud-np-env')?.getAttribute('aria-invalid')).toBe('true')
    expect(go()?.disabled).toBe(true)
    expect(note()).toContain('Name the first environment with lowercase letters, digits and hyphens')
    await type(el.querySelector('#iii-cloud-np-env'), 'staging')
    expect(go()?.disabled).toBe(false)
  })

  it('a new project iii cloud could not list the files of waits, with no fallback name, and Read again', async () => {
    await mount(
      { ...base, project: { ...notImported, importable: null }, compose_files: [], check: null },
      ctx({ at: 'setup', step: 'confirm' }),
    )
    expect(detail('Compose file')?.note).toBe('None found in this folder yet')
    expect(text()).not.toContain('worker-compose.yaml')
    expect(go()?.disabled).toBe(true)
    expect(note()).toContain("iii cloud could not read iii-hq/registry's files on GitHub yet. Press Read again.")
    expect(btn('Read again')).toBeTruthy()
    // Both links of the row sit in one wrapper that takes the grid placement (a phone stacks them, never overlaps).
    expect(btn('Read again')?.closest('.iii-cloud-add-acts')).toBeTruthy()
  })

  it("a new project's files are iii cloud's list of the default branch: the bar says to push there", async () => {
    const none = { ...notImported, importable: { ...notImported.importable!, manifests: [] } }
    await mount({ ...base, project: none, compose_files: [], check: null }, ctx({ at: 'setup', step: 'confirm' }))
    expect(detail('Compose file')?.note).toBe('None on main on GitHub yet')
    expect(note()).toContain(
      "iii cloud runs your app from a worker-compose.yaml on main, and there isn't one yet. Push one to main",
    )
    expect(btn('Read again')).toBeTruthy()
    // A default branch the folder does not know is not guessed.
    await mount(
      { ...base, project: { ...none, default_branch: null }, compose_files: [], check: null },
      ctx({ at: 'setup', step: 'confirm' }, 2),
    )
    expect(detail('Compose file')?.note).toBe("None on the repository's default branch on GitHub yet")
    expect(note()).toContain("Push one to the repository's default branch, then press Read again.")
  })

  it('no compose file before the cloud project exists: setup does not create an agent', async () => {
    const none = { ...notImported, importable: { ...notImported.importable!, manifests: [] } }
    const h = fakeHost(
      { ...base, project: none, compose_files: [], check: null },
      { 'iii-cloud::handoff': { id: 'h', marker: '[m]' } },
    )
    await act(async () =>
      root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    expect(btn('Ask your agent to write it')).toBeNull()
    expect(of(h, 'iii-cloud::handoff')).toEqual([])
    expect(h.compose).not.toHaveBeenCalled()
    // It also stays hidden when the host has no chat.
    ;(h.host as { chat?: unknown }).chat = undefined
    await act(async () =>
      root.render(
        <CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' }, 3)} />,
      ),
    )
    await flush()
    expect(btn('Ask your agent to write it')).toBeNull()
  })

  it('Read again on a project iii cloud has keeps that project: read by its id, not by a team', async () => {
    const b = boards['setup-existing']
    const s = b.status
    const p = { ...s.project!, environment: null, environments: [] }
    const h = await mount(
      {
        ...s,
        project: { ...p, cloud_projects: p.cloud_projects?.map((c) => ({ ...c, environments: [] })) },
        compose_files: [],
      },
      ctx(b.context),
      cloudAnswers(b.cloud!),
    )
    const before = of(h, 'iii-cloud::project::resolve').length
    await click(btn('Read again'))
    expect(of(h, 'iii-cloud::project::resolve').slice(before)).toEqual([
      { path: p.path, cloud_project_id: p.cloud_projects![0].id },
    ])
  })

  it('files iii cloud cannot take say why on the row, and Read again is there', async () => {
    const yml = {
      path: 'worker-compose.yml',
      choosable: false,
      suggested_environment: null,
      issue: 'NOT_WORKER_COMPOSE',
    }
    await mount(
      { ...base, project: { ...notImported, importable: null }, compose_files: [yml], check: null },
      ctx({ at: 'setup', step: 'confirm' }),
    )
    expect(detail('Compose file')?.note).toBe('worker-compose.yml: not a worker-compose*.yaml')
    expect(btn('Read again')).toBeTruthy()
    expect(go()?.disabled).toBe(true)
  })

  it('Read again reads the folder once more and keeps the review on screen', async () => {
    const h = await mount(
      { ...base, project: { ...notImported, importable: null }, compose_files: [], check: null },
      ctx({ at: 'setup', step: 'confirm' }),
    )
    const before = of(h, 'iii-cloud::project::resolve').length
    await click(btn('Read again'))
    expect(of(h, 'iii-cloud::project::resolve').slice(before)).toEqual([{ path: notImported.path, team_id: TEAM.id }])
    expect(stepOf()).toBe('Add a project, step 2 of 3')
  })

  it('the copy sentence has no second part for a clean folder, and never counts secret-like files', async () => {
    const clean = { ...notImported, checkout: { ...notImported.checkout, changed_files: [] } }
    await mount({ ...base, project: clean, check: null }, ctx({ at: 'setup', step: 'confirm' }))
    expect(detail('Your agent')?.note).toBe('Your folder stays as it is.')
    expect(detail('Folder')?.note).not.toContain('uncommitted')
    const secrets = { ...notImported, checkout: { ...notImported.checkout, changed_files: ['.env', '.env.local'] } }
    await mount({ ...base, project: secrets, check: null }, ctx({ at: 'setup', step: 'confirm' }, 2))
    expect(text()).not.toContain('uncommitted change')
    expect(text()).toContain('2 look like secrets and stay on this machine.')
  })

  it('the agent edits the folder only after it asks; then the use carries the mode', async () => {
    const h = await board('setup-existing')
    await click(btn('Edit this folder instead'))
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('Let your agent edit your own files?')
    await click(btn('Edit my own files'))
    expect(detail('Your agent')?.value).toBe('It works in your own files')
    await click(go())
    expect(of(h, 'iii-cloud::project::use')[0]).toMatchObject({ mode: 'checkout' })
  })

  it('Back and the Folder row go to step 1 and call nothing', async () => {
    const h = await board('setup-new')
    await click(btn('Back'))
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    expect(text()).toContain('Pick the folder of a project on this machine.')
    expect(sent(h)).toEqual([])
    await board('setup-new', ctx({ at: 'setup', step: 'confirm' }, 3))
  })
})

describe('step 2: a project iii cloud has (Ov16 for its project)', () => {
  it('the project of this repository, its live environment that is not production, the file; the button opens it', async () => {
    await board('setup-existing')
    expect(labels()).toEqual(['Folder', 'Project', 'Environment', 'Compose file', 'Your agent'])
    expect(detail('Project')).toMatchObject({
      value: 'registry',
      note: 'Built from this repository · 2 environments',
    })
    expect(detail('Environment')).toMatchObject({ value: 'dev', note: assistedHow() })
    expect(detail('Compose file')?.value).toBe(FILE)
    // dev is live (9c04e7f): nothing to set up or check before it, the screen opens it.
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('registry is already on iii cloud')
    expect(text()).toContain('dev is live at 9c04e7f. Open it: nothing changes in iii cloud.')
    expect(el.querySelector('.iii-cloud-add-steps')?.textContent).toContain('Open')
    expect(text()).not.toContain('The first check, here')
    expect(go()?.textContent).toBe('Open dev')
    expect(note()).toBe('Uses registry · dev in iii cloudNothing changes in iii cloud.')
    expect(text()).toContain('Nothing is created in iii cloud')
    expect(text()).toContain('What this folder links to')
  })

  it('on a phone a live environment still says nothing changes, not "Nothing deploys yet" (UX-17)', async () => {
    ui.narrow = true
    await board('setup-existing')
    expect(text()).toContain('Nothing changes in iii cloud.')
    expect(text()).not.toContain('Nothing deploys yet')
  })

  it('a project whose only environment is production, live: the review opens production (no new environment)', async () => {
    const existing = boards['setup-existing']
    const p = existing.status.project!
    const only = {
      ...existing.status,
      project: {
        ...p,
        environment: { ...ENV, manifest: FILE, url: null },
        environments: [ENV],
        cloud_projects: [{ ...registry, environments: [{ ...ENV, manifest: FILE }] }],
      },
    }
    const deployed = {
      [apiPath('/deployments', ENV.id)]: {
        deployments: [
          {
            id: 'cd-92',
            number: 92,
            status: 'ready',
            current: true,
            commit: { sha: 'a1b2c3d4e5f6' },
            triggered_by: {},
          },
        ],
      },
    }
    await mount(only, ctx(existing.context), cloudAnswers({ ...existing.cloud!, ...deployed }))
    expect(detail('Environment')?.value).toBe('production')
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('registry is already on iii cloud')
    expect(text()).toContain('production is live at a1b2c3d.')
    expect(go()?.textContent).toBe('Open production')
  })

  it('several environments, only production live: the review opens production; dev picked by hand is set up', async () => {
    const existing = boards['setup-existing']
    const ready = { id: 'cd-92', number: 92, status: 'ready', current: true, commit: { sha: 'a1b2c3d4e5f6' } }
    const answers = {
      ...existing.cloud!,
      [apiPath('/deployments', DEV.id)]: { deployments: [] },
      [apiPath('/deployments', ENV.id)]: { deployments: [{ ...ready, triggered_by: {} }] },
    }
    await mount(existing.status, ctx(existing.context), cloudAnswers(answers))
    expect(detail('Environment')?.value).toBe('production')
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('registry is already on iii cloud')
    expect(go()?.textContent).toBe('Open production')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'dev') ?? null)
    await click(btn('Done'))
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Put registry on iii cloud')
    expect(go()?.textContent).toBe('Use')
  })

  it('an environment iii cloud has that is not live yet is used, and its first check is next', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'production') ?? null)
    await click(btn('Done'))
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Put registry on iii cloud')
    expect(text()).toContain('The first check, here')
    expect(go()?.textContent).toBe('Use')
    expect(note()).toBe('Uses registry · production in iii cloudNothing deploys yet.')
  })

  it('a row opens in place, one at a time; Done closes it and nothing is called', async () => {
    const h = await board('setup-existing')
    await click(changeOf('Project') ?? null)
    expect(opened()).toEqual(['Project'])
    expect(detail('Project')).toBeNull()
    await click(changeOf('Environment') ?? null)
    expect(opened()).toEqual(['Environment'])
    expect(detail('Project')).not.toBeNull()
    expect(text()).toContain('Picking one changes nothing in iii cloud.')
    await click(btn('Done'))
    expect(opened()).toEqual([])
    expect(sent(h)).toEqual([])
  })

  it('Project: the team has one built from this repository, so only it is offered (no second one)', async () => {
    await board('setup-existing')
    await click(changeOf('Project') ?? null)
    expect(radios('Built from iii-hq/registry (this folder)').map((r) => r.textContent)).toEqual([
      'registry2 environments',
    ])
    expect(text()).toContain('already has a project built from iii-hq/registry')
    // Projects of other repositories are step 1's: pick one there and its folder.
    expect(text()).not.toContain('Other projects')
  })

  it('Environment: what iii cloud has live in each, and a new one with its name and branch', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    expect(radios('Environment').map((r) => r.textContent)).toEqual([
      'productionDeploys when a pull request into main is merged.',
      'devCheck, then deployLive · 9c04e7f',
      'New environmentYou pick a name. Its secrets and variables start as a copy, and it is deployed after a check.',
    ])
    await click(radio('Environment', 'production') ?? null)
    await click(btn('Done'))
    expect(detail('Environment')).toMatchObject({
      value: 'production',
      note: 'Deploys when a pull request into main is merged.',
    })
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    expect((el.querySelector('#iii-cloud-ne-branch') as HTMLInputElement).value).toBe('main')
    await click(btn('Done'))
    expect(detail('Environment')?.value).toBe('New environment · staging')
    expect(go()?.textContent).toBe('Create')
    expect(note()).toBe('Adds 1 environment to registry in iii cloudNothing deploys yet.')
  })

  it('a name iii cloud would refuse shows on the row and in the bar once Done closes it, not only inside Change', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    // The reported case: PRODUCTION. Typed in lower case, it is the project's own production.
    await type(el.querySelector('#iii-cloud-ne-name'), 'PRODUCTION')
    expect((el.querySelector('#iii-cloud-ne-name') as HTMLInputElement).value).toBe('production')
    const taken = 'The project already has an environment named production. Pick another name.'
    expect(text()).toContain(taken)
    await click(btn('Done'))
    expect(detail('Environment')?.note).toContain(taken)
    expect(note()).toContain(taken)
    expect(go()?.disabled).toBe(true)
    await click(changeOf('Environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'qa.1')
    await click(btn('Done'))
    expect(detail('Environment')?.note).toContain("qa.1 can't be an environment name")
    expect(note()).toContain("qa.1 can't be an environment name")
    await click(changeOf('Environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    await click(btn('Done'))
    expect(detail('Environment')?.note).not.toContain('staging')
    expect(go()?.disabled).toBe(false)
  })

  it('a new environment with no name yet waits and says why', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await click(btn('Done'))
    expect(go()?.disabled).toBe(true)
    expect(note()).toContain('Name the new environment first.')
  })

  it('Compose file: the files, the recommended one marked, one iii cloud cannot take off; the pick changes the row', async () => {
    await board('setup-existing')
    await click(changeOf('Compose file') ?? null)
    expect(radios('Compose file the cloud runs').map((r) => r.textContent)).toEqual([
      `${FILE}Recommended · Has its iii cloud settings · 11 workers`,
      'api/worker-compose.staging.yaml11 workers',
      'api/workers-compose.yamlnot a worker-compose*.yaml',
    ])
    expect(radio('Compose file the cloud runs', 'api/workers-compose.yaml')?.getAttribute('aria-disabled')).toBe('true')
    await click(radio('Compose file the cloud runs', 'api/worker-compose.staging.yaml') ?? null)
    await click(btn('Done'))
    expect(detail('Compose file')?.value).toBe('api/worker-compose.staging.yaml')
  })

  it("a test fixture is never the default compose file, though it is listed first and is the environment's own", async () => {
    const fixture = 'apps/iii-api/test/race/worker-compose.yaml'
    const real = 'apps/iii-api/worker-compose.yaml'
    const file = (path: string) => ({ path, choosable: true, suggested_environment: null, issue: null, workers: 2 })
    const s = boards['setup-existing'].status
    await mount(
      {
        ...s,
        project: {
          ...s.project!,
          environment: { ...s.project!.environment!, manifest: fixture },
          cloud_projects: s.project!.cloud_projects?.map((c) => ({
            ...c,
            environments: c.environments?.map((e) => ({ ...e, manifest: fixture })),
          })),
        },
        compose_files: [file(fixture), file(real)],
      },
      ctx({ at: 'setup', step: 'confirm' }),
    )
    expect(detail('Compose file')?.value).toBe(real)
    await click(changeOf('Compose file') ?? null)
    expect(radios('Compose file the cloud runs').map((r) => r.textContent)).toEqual([
      `${real}Recommended · 2 workers`,
      `${fixture}Looks like a test file · 2 workers`,
    ])
  })

  it('among test-looking files only, the environment keeps its own compose file', async () => {
    const own = 'examples/b/worker-compose.yaml'
    const other = 'examples/a/worker-compose.yaml'
    const file = (path: string) => ({ path, choosable: true, suggested_environment: null, issue: null, workers: 2 })
    const s = boards['setup-existing'].status
    await mount(
      {
        ...s,
        project: {
          ...s.project!,
          environment: { ...s.project!.environment!, manifest: own },
          environments: s.project!.environments.map((e) => ({ ...e, manifest: own })),
          cloud_projects: s.project!.cloud_projects?.map((c) => ({
            ...c,
            environments: c.environments?.map((e) => ({ ...e, manifest: own })),
          })),
        },
        compose_files: [file(other), file(own)],
      },
      ctx({ at: 'setup', step: 'confirm' }),
    )
    expect(detail('Compose file')?.value).toBe(own)
  })
})

describe('the button: creates what is new, selects it, and opens the environment', () => {
  it('an existing project and environment: use, never check; the file picked is kept for the check', async () => {
    const b = boards['setup-existing']
    const up = takesUp(b.status, DEV)
    const h = await mount(up.status, ctx(b.context), { ...cloudAnswers(b.cloud!), 'iii-cloud::project::use': up.use })
    await click(changeOf('Compose file') ?? null)
    await click(radio('Compose file the cloud runs', 'api/worker-compose.staging.yaml') ?? null)
    await click(btn('Done'))
    await click(go())
    expect(sent(h).filter((id) => id.startsWith('iii-cloud::project') || id === 'iii-cloud::check')).toEqual([
      'iii-cloud::project::use',
    ])
    expect(of(h, 'iii-cloud::project::use')).toEqual([
      { path: '/home/you/workspaces/registry', cloud_project_id: 'p1', environment_id: DEV.id, mode: 'worktree' },
    ])
    expect(of(h, 'iii-cloud::check')).toEqual([])
    expect(hubOf(h.host).pickedManifest(DEV.id)).toBe('api/worker-compose.staging.yaml')
    expect(where()).toBe('Home / registry · dev')
  })

  it('a new project: create, then use the made ids; the environment opens with a line that says what is in iii cloud', async () => {
    const made = {
      project_id: 'p-new',
      environment_id: 'e-new',
      cloud_projects: [
        {
          id: 'p-new',
          name: 'registry',
          slug: 'registry',
          team: { id: TEAM.id, name: TEAM.name },
          environments: [{ id: 'e-new', name: 'test', production: false, branch: 'develop', manifest: FILE }],
        },
      ],
    }
    const h = await board('setup-new', {}, { 'iii-cloud::project::create': made })
    await click(go())
    expect(sent(h)).toEqual(['iii-cloud::project::create', 'iii-cloud::project::use'])
    expect(of(h, 'iii-cloud::project::create')).toEqual([
      {
        path: '/home/you/workspaces/registry',
        team_id: TEAM.id,
        manifest: FILE,
        environment_name: 'test',
        production: false,
      },
    ])
    expect(of(h, 'iii-cloud::project::use')).toEqual([
      { path: '/home/you/workspaces/registry', cloud_project_id: 'p-new', environment_id: 'e-new', mode: 'worktree' },
    ])
    expect(hubOf(h.host).pickedManifest('e-new')).toBe(FILE)
  })

  it('a new environment in the project: create_environment copies a trial environment, then use', async () => {
    const made = {
      project_id: 'p1',
      environment_id: 'e-stg',
      cloud_projects: [
        {
          ...registry,
          environments: [
            ...registry.environments!,
            { id: 'e-stg', name: 'staging', production: false, branch: 'main', manifest: FILE },
          ],
        },
      ],
    }
    const b = boards['setup-existing']
    const up = takesUp(b.status, { id: 'e-stg', name: 'staging', production: false, branch: 'main' })
    const h = await mount(up.status, ctx(b.context), {
      ...cloudAnswers(b.cloud!),
      'iii-cloud::project::create_environment': made,
      'iii-cloud::project::use': up.use,
    })
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    await click(btn('Done'))
    await click(go())
    expect(sent(h).filter((id) => id.startsWith('iii-cloud::project') || id === 'iii-cloud::check')).toEqual([
      'iii-cloud::project::create_environment',
      'iii-cloud::project::use',
    ])
    expect(of(h, 'iii-cloud::project::create_environment')).toEqual([
      { cloud_project_id: 'p1', name: 'staging', branch: 'main', manifest: FILE, copy_from: DEV.id },
    ])
    expect(of(h, 'iii-cloud::project::use')[0]).toMatchObject({ cloud_project_id: 'p1', environment_id: 'e-stg' })
    expect(where()).toBe('Home / registry · staging')
  })

  it('a new environment iii cloud refuses opens its row again, where the name, the branch and the others are', async () => {
    const err = Object.assign(new Error("staging-2 isn't a branch of iii-hq/registry."), { code: 'BRANCH_NOT_FOUND' })
    const b = boards['setup-existing']
    const h = await mount(b.status, ctx(b.context), {
      ...cloudAnswers(b.cloud!),
      'iii-cloud::project::create_environment': err,
    })
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    await click(btn('Done'))
    expect(opened()).toEqual([])
    await click(go())
    expect(sent(h).filter((id) => id.startsWith('iii-cloud::project'))).toEqual([
      'iii-cloud::project::create_environment',
    ])
    expect(opened()).toEqual(['Environment'])
    expect(el.querySelector('#iii-cloud-ne-branch')).toBeTruthy()
    expect(go()?.disabled).toBe(false)
  })

  it('a check running on the page holds the button, and the bar says so', async () => {
    const h = await board('setup-existing')
    expect(go()?.disabled).toBe(false)
    await act(async () => hubOf(h.host).checking(1, 'e-dev'))
    expect(go()?.disabled).toBe(true)
    expect(note()).toContain('A check is running on this page: this waits until it ends.')
    await act(async () => hubOf(h.host).checking(-1, 'e-dev'))
    expect(go()?.disabled).toBe(false)
  })

  it('a create iii cloud refuses stops there: its own sentence, no use, and the button stays', async () => {
    const err = Object.assign(new Error('Only an Owner can create projects. (Your role is Developer.)'), {
      code: 'TEAM_FORBIDDEN',
    })
    const h = await board('setup-new', {}, { 'iii-cloud::project::create': err })
    await click(go())
    expect(sent(h)).toEqual(['iii-cloud::project::create'])
    expect(text()).toContain('iii cloud says: Your role is Developer.')
    expect(go()?.disabled).toBe(false)
    expect(stepOf()).toBe('Add a project, step 2 of 3')
  })

  it('PROJECT_DELETED on use: a panel with "Choose another", which picks another project', async () => {
    const other = { ...registry, id: 'p2', name: 'registry-eu', environments: [{ ...DEV, id: 'e-eu' }] }
    const s: Status = { ...base, project: { ...chosen, cloud_projects: [registry, other] }, check: null }
    const gone = Object.assign(new Error('registry no longer exists in iii cloud.'), { code: 'PROJECT_DELETED' })
    await mount(s, ctx({ at: 'setup', step: 'confirm' }), { 'iii-cloud::project::use': gone })
    await click(go())
    expect(text()).toContain('registry no longer exists in iii cloud.')
    await click(btn('Choose another'))
    expect(detail('Project')?.value).toBe('registry-eu')
    expect(detail('Environment')?.value).toBe('dev')
  })
})

describe('step 2: iii cloud cannot see the repository on GitHub (Ov17)', () => {
  const unseen = { ...notImported, github_access: false }
  const open = async (answers: Record<string, unknown> = {}, p = unseen) => {
    const h = fakeHost(
      { ...base, project: p, check: null },
      { 'iii-cloud::handoff': { id: 'h', marker: '[m]' }, ...answers },
    )
    await act(async () =>
      root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    return h
  }

  it('says so in place of the review, with what waits for the access; no agent button (DJ-05)', async () => {
    const h = await open()
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe("iii cloud can't see iii-hq/registry yet")
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    expect(go()).toBeNull()
    expect(text()).toContain('Giving access needs an Owner or Admin of iii-hq on GitHub.')
    expect(text()).toContain('What waits for it')
    expect(text()).toContain('New · registry')
    // The agent cannot import: the person's one click is the access. Nothing offers it.
    expect(btn('Ask your agent to do it')).toBeNull()
    expect(of(h, 'iii-cloud::handoff')).toHaveLength(0)
  })

  it("Give access on GitHub asks iii cloud for the team's installation page and opens it in a new tab", async () => {
    const opened: unknown[][] = []
    const real = window.open
    window.open = ((...a: unknown[]) => void opened.push(a)) as never
    try {
      const h = await open({
        'iii-cloud::api::write': {
          status: 200,
          body: { install_url: 'https://github.com/apps/iii-cloud/installations/new?state=s' },
        },
      })
      await click(btn('Give access on GitHub'))
      expect(of(h, 'iii-cloud::api::write')).toMatchObject([
        { method: 'POST', path: `/teams/${TEAM.id}/github/install` },
      ])
      expect(opened[0]?.[0]).toBe('https://github.com/apps/iii-cloud/installations/new?state=s')
    } finally {
      window.open = real
    }
  })

  it('a refusal of the installation is said in plain words, and nothing opens', async () => {
    const h = await open({
      'iii-cloud::api::write': { status: 403, body: { code: 'FORBIDDEN', message: 'Only an Owner or Admin can.' } },
    })
    await click(btn('Give access on GitHub'))
    expect(text()).toContain('Only an Owner or Admin can.')
    expect(of(h, 'iii-cloud::api::write')).toHaveLength(1)
  })

  it('coming back to the window and Check now read it again, with no team the person did not pick', async () => {
    const h = await open({ 'iii-cloud::project::resolve': {} }, { ...unseen, team: null })
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(0)
    expect(text()).toContain('Checks again when you come back to this window')
    // One return to the window fires both events: one read.
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'))
      window.dispatchEvent(new Event('focus'))
    })
    await flush()
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: unseen.path }])
    await click(btn('Check now'))
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(2)
  })

  it('a read again that fails says so on this screen', async () => {
    const down = Object.assign(new Error('iii cloud is not answering.'), { code: 'CLOUD_ERROR' })
    await open({ 'iii-cloud::project::resolve': down })
    await click(btn('Check now'))
    expect(text()).toContain('iii cloud had a problem. Try again in a moment.')
  })

  it('Back goes to step 1', async () => {
    const h = fakeHost({ ...base, project: unseen, check: null })
    ;(h.host as { chat?: unknown }).chat = undefined
    await act(async () =>
      root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    await click(el.querySelector('.iii-cloud-backlink'))
    expect(stepOf()).toBe('Add a project, step 1 of 3')
  })
})

describe('step 1: a folder on this machine (Ov14)', () => {
  const dir = '/home/you/workspaces'
  const folders = {
    path: dir,
    parent: '/home/you',
    folders: [
      { name: 'notes-app', path: `${dir}/notes-app`, git: true, repository: 'iii-hq/notes-app', branch: 'main' },
      { name: 'billing', path: `${dir}/billing`, git: true, repository: 'acme/billing', branch: 'dev' },
      { name: 'registry', path: `${dir}/registry`, git: true, repository: 'iii-hq/registry', branch: 'main' },
      { name: 'scratch', path: `${dir}/scratch`, git: true, repository: null, branch: null },
      { name: 'docs', path: `${dir}/docs`, git: false, repository: null, branch: null },
      {
        name: 'notes-app-iii-cloud',
        path: `${dir}/notes-app-iii-cloud`,
        git: true,
        worktree: true,
        repository: 'iii-hq/notes-app',
        branch: 'x',
      },
    ],
  }
  const teams = {
    [`/teams/${TEAM.id}/projects`]: {
      projects: [{ id: 'p-b', name: 'billing', repository: { full_name: 'acme/billing' }, environments: [{}] }],
    },
  }
  const add = ctx({ at: 'setup', adding: true })
  const answers = (more: Record<string, unknown> = {}) => ({
    ...cloudAnswers(teams),
    'iii-cloud::folders': folders,
    ...more,
  })
  const status: Status = { ...base, project: chosen, check: null }

  it('lists the git folders with where each stands, and a folder with no GitHub remote cannot be picked', async () => {
    await mount(status, add, answers())
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    expect(el.querySelector('.iii-cloud-add h1')?.textContent).toBe('Add a project')
    expect(text()).toContain('Git folders in ~/workspaces')
    expect(text()).toContain('4 found')
    const row = (name: string) =>
      [...el.querySelectorAll('.iii-cloud-listrow-item')].find(
        (r) => r.querySelector('.iii-cloud-listrow-name')?.textContent === name,
      )
    expect(row('notes-app')?.textContent).toContain('Not on iii cloud yet')
    expect(row('notes-app')?.querySelector('.iii-cloud-mono')?.textContent).toBe('~/workspaces/notes-app')
    expect(row('notes-app')?.querySelector('.iii-cloud-add-repo')?.textContent).toBe('iii-hq/notes-app · main')
    expect(row('billing')?.textContent).toContain('In iii cloud · team iii')
    expect(row('registry')?.textContent).toContain('On this machine')
    expect(row('scratch')?.textContent).toContain('Not on GitHub')
    expect(row('scratch')?.querySelector('.iii-cloud-add-repo')?.textContent).toBe('needs a GitHub remote')
    expect(row('scratch')?.querySelector('button')).toBeNull()
    expect(row('docs')).toBeUndefined()
    // The agent's copies (linked worktrees) are not project folders.
    expect(row('notes-app-iii-cloud')).toBeUndefined()
    expect(text()).toContain('A folder needs a GitHub remote')
  })

  it("a typed path lists that folder; the worker's refusal of a path is said in words", async () => {
    const h = await mount(
      status,
      add,
      answers({
        'iii-cloud::folders': (p: { path?: string }) => {
          if (p.path === '/root')
            throw Object.assign(new Error("can't read /root: Permission denied"), { code: 'INVALID_REQUEST' })
          return folders
        },
      }),
    )
    const field = el.querySelector('input[aria-label=Folder]') as HTMLInputElement
    expect(field.value).toBe('~/workspaces/')
    await type(field, '~/other')
    await act(async () => field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    await flush()
    expect(of(h, 'iii-cloud::folders').at(-1)).toEqual({ path: '~/other' })
    await type(field, '/root')
    await act(async () => field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    await flush()
    expect(text()).toContain("can't read /root: Permission denied")
  })

  it('Browse walks the folders: into one, up, and Choose this folder puts it in the field and lists it', async () => {
    const h = await mount(
      status,
      add,
      answers({
        'iii-cloud::folders': (p: { path?: string }) =>
          p.path === `${dir}/docs`
            ? { path: `${dir}/docs`, parent: dir, folders: [] }
            : !p.path || p.path.startsWith('~/workspaces') || p.path === dir
              ? folders
              : { path: p.path, parent: dir, folders: [] },
      }),
    )
    await click(btn('Browse'))
    expect(text()).toContain('docs')
    await click(
      [...el.querySelectorAll('.iii-cloud-add-browserlist .iii-cloud-listrow')].find((b) => b.textContent === 'docs'),
    )
    expect(el.querySelector('.iii-cloud-add-browserpath')?.textContent).toBe('~/workspaces/docs')
    expect(text()).toContain('No folders in here.')
    await click(el.querySelector('button[aria-label="Up one folder"]'))
    expect(el.querySelector('.iii-cloud-add-browserpath')?.textContent).toBe('~/workspaces')
    await click(btn('Choose this folder'))
    expect(of(h, 'iii-cloud::folders').at(-1)).toEqual({ path: dir })
    expect(el.querySelector('.iii-cloud-add-browser')).toBeNull()
  })

  it('Browse: a git repository is picked directly, not listed inside (UX-08)', async () => {
    const h = await mount(
      status,
      add,
      answers({
        'iii-cloud::folders': folders,
        'iii-cloud::project::resolve': () => ({ ...notImported, path: `${dir}/registry` }),
      }),
    )
    await click(btn('Browse'))
    await click(
      [...el.querySelectorAll('.iii-cloud-add-browserlist .iii-cloud-listrow')].find(
        (b) => b.textContent === 'registry',
      ),
    )
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: `${dir}/registry` }])
    expect(el.querySelector('.iii-cloud-add-browser')).toBeNull()
  })

  it('a folder that is itself a repository is listed as the pick, not "0 found" (UX-08)', async () => {
    const reg = `${dir}/registry`
    await mount(
      status,
      add,
      answers({
        'iii-cloud::folders': (p: { path?: string }) =>
          p.path === reg ? { path: reg, parent: dir, folders: [] } : folders,
      }),
    )
    const field = el.querySelector('input[aria-label=Folder]') as HTMLInputElement
    await type(field, reg)
    await act(async () => field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    await flush()
    await flush()
    expect(text()).toContain('1 found')
    expect(text()).not.toContain('0 found')
    expect(el.querySelector('.iii-cloud-sheet .iii-cloud-listrow-name')?.textContent).toBe('registry')
  })

  it('a folder with nothing to list offers the path as the project itself', async () => {
    const h = await mount(
      status,
      add,
      answers({
        'iii-cloud::folders': { path: dir, parent: '/home/you', folders: [] },
        'iii-cloud::project::resolve': () => ({ ...notImported, path: dir }),
      }),
    )
    expect(text()).toContain('No git folders in ~/workspaces.')
    await click(btn('Use ~/workspaces'))
    // As typed: the worker reads `~/` as the home folder.
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: '~/workspaces' }])
  })

  it('a folder that is not there says so in words, not the OS error', async () => {
    const err = Object.assign(new Error("can't read /home/you/workspaces: No such file or directory (os error 2)"), {
      code: 'INVALID_REQUEST',
    })
    await mount(status, add, answers({ 'iii-cloud::folders': err }))
    expect(text()).toContain('There is no folder at')
    expect(text()).toContain('Check the path, or pick the folder with Browse.')
    expect(text()).not.toContain('os error')
  })

  it('a worker that does not list folders says so, and Try again reads again', async () => {
    const err = Object.assign(new Error('The iii-cloud worker does not have iii-cloud::folders yet.'), {
      code: 'FUNCTION_NOT_FOUND',
    })
    const h = await mount(status, add, answers({ 'iii-cloud::folders': err }))
    expect(el.querySelector('.iii-cloud-sheet [role=status][data-variant=warn]')).not.toBeNull()
    await click([...el.querySelectorAll('.iii-cloud-sheet button')].find((b) => b.textContent === 'Try again') ?? null)
    expect(of(h, 'iii-cloud::folders')).toHaveLength(2)
  })

  const candidate = {
    ...project(false),
    path: `${dir}/notes-app`,
    repository: 'iii-hq/notes-app',
    cloud_project: null,
    cloud_projects: [],
    environments: [],
    environment: null,
  }

  it('a folder picked is read with project::resolve and the review opens for it; Back lists the folders again', async () => {
    let now: Status = { ...status, candidate: null }
    const h = await mount(
      () => now,
      add,
      answers({
        'iii-cloud::project::resolve': () => {
          now = { ...status, candidate }
          return candidate
        },
      }),
    )
    await click(
      [...el.querySelectorAll('.iii-cloud-listrow-item button')].find((b) => b.textContent?.startsWith('notes-app')),
    )
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: `${dir}/notes-app` }])
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    expect(detail('Project')?.value).toBe('New project · notes-app')
    expect(detail('Folder')?.value).toBe('~/workspaces/notes-app')
    await click(btn('Back'))
    expect(stepOf()).toBe('Add a project, step 1 of 3')
  })

  it('the review stays, and says what went wrong, when another project is taken up meanwhile (D-137)', async () => {
    // Nothing is in use yet: the folder read is the selection itself, as on a machine that never opened a project here.
    const none: Status = { ...status, project: null, candidate: null }
    const notes = { ...candidate, importable: notImported.importable }
    let now = none
    const refused = Object.assign(new Error('iii cloud had a problem.'), { code: 'CLOUD_ERROR' })
    const h = await mount(
      () => now,
      add,
      answers({
        'iii-cloud::project::resolve': () => {
          now = { ...status, project: notes, candidate: null }
          return notes
        },
        'iii-cloud::project::create': refused,
      }),
    )
    await click(
      [...el.querySelectorAll('.iii-cloud-listrow-item button')].find((b) => b.textContent?.startsWith('notes-app')),
    )
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    // An agent, or another tab, takes registry up: the worker drops the folder under review.
    now = { ...status, candidate: null }
    await act(async () => void (await hubOf(h.host).refresh(false)))
    await flush()
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    expect(detail('Folder')?.value).toBe('~/workspaces/notes-app')
    await click(go())
    await flush()
    expect(of(h, 'iii-cloud::project::create')).toMatchObject([{ path: `${dir}/notes-app` }])
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    expect(text()).toContain(plainMessage({ code: 'CLOUD_ERROR', message: 'iii cloud had a problem.' } as never))
  })

  it('"Put it online" on a project opens the review of its folder: which one it is was known (D-137)', async () => {
    let now: Status = { ...status, candidate: null }
    const read = {
      'iii-cloud::project::resolve': () => {
        now = { ...status, candidate }
        return candidate
      },
    }
    const at = ctx({ at: 'setup', adding: true, path: `${dir}/notes-app` })
    const h = await mount(() => now, at, answers(read))
    await flush()
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: `${dir}/notes-app` }])
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    // One that can't be read stays in the field, with why.
    const gone = Object.assign(new Error('The folder does not exist.'), { code: 'NOT_A_GIT_REPO' })
    await mount({ ...status, candidate: null }, at, answers({ 'iii-cloud::project::resolve': gone }))
    await flush()
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    expect((el.querySelector('input[aria-label=Folder]') as HTMLInputElement).value).toBe('~/workspaces/notes-app')
    expect(text()).toContain(plainMessage({ code: 'NOT_A_GIT_REPO', message: 'The folder does not exist.' } as never))
  })

  it('a chat folder that failed is forgotten once another folder is read: Back does not bring it back', async () => {
    const gone = Object.assign(new Error('The folder does not exist.'), { code: 'NOT_A_GIT_REPO' })
    let n = 0
    const none: Status = { ...status, project: null, candidate: null }
    let now = none
    await mount(
      () => now,
      { ...ctx({ at: 'setup' }), workingDir: `${dir}/registry-iii-cloud` },
      answers({
        'iii-cloud::project::resolve': () => {
          if (++n === 1) throw gone
          now = { ...status, candidate }
          return candidate
        },
      }),
    )
    const field = () => el.querySelector('input[aria-label=Folder]') as HTMLInputElement
    expect(field().value).toBe('~/workspaces/registry-iii-cloud')
    await click(
      [...el.querySelectorAll('.iii-cloud-listrow-item button')].find((b) => b.textContent?.startsWith('notes-app')),
    )
    await flush()
    await flush()
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    await click(btn('Back'))
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    expect(field().value).not.toContain('registry-iii-cloud')
  })

  it("the agent's copy is refused in place, with the main checkout offered", async () => {
    const copy = Object.assign(
      new Error('This is the copy your agent works in. Pick your own folder: /home/you/workspaces/billing'),
      {
        code: 'AGENT_COPY',
        fix: '/home/you/workspaces/billing',
      },
    )
    const h = await mount(
      status,
      add,
      answers({
        'iii-cloud::project::resolve': (p: { path: string }) => {
          if (p.path.endsWith('notes-app')) throw copy
          return candidate
        },
      }),
    )
    await click(
      [...el.querySelectorAll('.iii-cloud-listrow-item button')].find((b) => b.textContent?.startsWith('notes-app')),
    )
    expect(text()).toContain('This is the copy your agent works in.')
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    await click(btn('Use /home/you/workspaces/billing'))
    expect(of(h, 'iii-cloud::project::resolve').at(-1)).toEqual({ path: '/home/you/workspaces/billing' })
  })

  it('starts clean: nothing read, even with the chat folder; Back to Projects leaves', async () => {
    const h = await mount(status, { ...add, workingDir: `${dir}/billing` }, answers())
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([])
    await click(btn('Back to Projects'))
    expect(where()).toBe('Projects')
  })

  it('the first run has no Back to Projects, and the chat folder is read on arrival', async () => {
    const h = await mount(
      { ...boards['setup-new'].status, project: null },
      { ...ctx({ at: 'setup' }), workingDir: '/home/you/workspaces/registry' },
      answers(),
    )
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: '/home/you/workspaces/registry' }])
  })

  it('a chat folder that is gone leaves step 1 with no error about a folder nobody chose', async () => {
    const gone = Object.assign(new Error('The folder does not exist.'), { code: 'NOT_A_GIT_REPO' })
    await mount(
      { ...boards['setup-new'].status, project: null },
      { ...ctx({ at: 'setup' }), workingDir: '/home/you/workspaces/registry-iii-cloud' },
      answers({ 'iii-cloud::project::resolve': gone }),
    )
    expect(text()).not.toContain('does not exist')
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    expect(btn('Back to Projects')).toBeNull()
  })

  it('a chat folder that could not be read stays in the Folder field', async () => {
    const gone = Object.assign(new Error('The folder does not exist.'), { code: 'NOT_A_GIT_REPO' })
    await mount(
      { ...boards['setup-new'].status, project: null },
      { ...ctx({ at: 'setup' }), workingDir: '/home/you/workspaces/registry-iii-cloud' },
      answers({ 'iii-cloud::project::resolve': gone }),
    )
    expect((el.querySelector('input[aria-label="Folder"]') as HTMLInputElement | null)?.value).toBe(
      '~/workspaces/registry-iii-cloud',
    )
  })

  it("step 1's lead says iii cloud builds from GitHub", async () => {
    await mount({ ...base, candidate: null }, ctx({ at: 'setup', newProject: true }), answers())
    expect(text()).toContain('iii cloud builds your app from its GitHub repository')
  })

  it('the old context with newProject lands on step 1 with nothing read', async () => {
    const h = await mount({ ...base, candidate: null }, ctx({ at: 'setup', newProject: true }), answers())
    expect(stepOf()).toBe('Add a project, step 1 of 3')
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([])
  })
})

describe('step 1: a project in iii cloud (Ov15)', () => {
  const dir = '/home/you/workspaces'
  const listed = [
    { id: 'p-b', name: 'billing', repository: { full_name: 'acme/billing' }, environments: [{}] },
    { id: 'p-d', name: 'docs-site', repository: { full_name: 'iii-hq/docs-site' }, environments: [{}, {}] },
    { id: 'p1', name: 'registry', repository: { full_name: 'iii-hq/registry' }, environments: [{}, {}] },
    { id: 'p-n', name: 'norepo', repository: null },
  ]
  const folders = { path: dir, parent: '/home/you', folders: [] }
  const add = ctx({ at: 'setup', adding: true })
  const status: Status = { ...base, project: chosen, check: null }
  const answers = (more: Record<string, unknown> = {}) => ({
    ...cloudAnswers({ [`/teams/${TEAM.id}/projects`]: { projects: listed } }),
    'iii-cloud::folders': folders,
    ...more,
  })
  const tab = async () =>
    click([...el.querySelectorAll('[role=tab]')].find((t) => t.textContent === 'A project in iii cloud'))
  const rowOf = (name: string) =>
    [...el.querySelectorAll('.iii-cloud-listrow-item')].find(
      (r) => r.querySelector('.iii-cloud-listrow-name')?.textContent === name,
    )

  it('lists the projects of the teams, those on this machine with their folder, the others with Choose its folder', async () => {
    await mount(status, add, answers())
    await tab()
    expect(text()).toContain('A project your teams have in iii cloud')
    expect(text()).toContain('4 projects in your teams')
    expect(rowOf('acme/billing')?.textContent).toContain('team iii · 1 environment')
    expect(rowOf('acme/billing')?.textContent).toContain('Choose its folder')
    expect(rowOf('iii-hq/registry')?.textContent).toContain('On this machine · ~/workspaces/registry')
    // One with no repository can take no folder.
    expect(rowOf('norepo')?.textContent).toContain('No repository')
    expect(rowOf('norepo')?.textContent).not.toContain('Choose its folder')
    // Those to choose first, then those on this machine, one with no repository last; by name inside each (Ov15).
    const names = [...el.querySelectorAll('.iii-cloud-listrow-name')].map((n) => n.textContent)
    const at = (n: string) => names.indexOf(n)
    expect(at('acme/billing')).toBeLessThan(at('iii-hq/registry'))
    expect(at('iii-hq/registry')).toBeLessThan(at('norepo'))
  })

  it('searches by name or repository', async () => {
    await mount(status, add, answers())
    await tab()
    await type(el.querySelector('.iii-cloud-sheet input[type=search]'), 'docs')
    expect(text()).toContain('4 projects in your teams1 found')
    expect(rowOf('iii-hq/docs-site')).toBeDefined()
    expect(rowOf('acme/billing')).toBeUndefined()
    await type(el.querySelector('.iii-cloud-sheet input[type=search]'), 'zzz')
    expect(text()).toContain('No project matches.')
  })

  it("Choose its folder opens the project's folder and the clone command; Use this folder resolves with the project's id", async () => {
    const candidate = {
      ...project(false),
      path: `${dir}/billing`,
      repository: 'acme/billing',
      cloud_project: { id: 'p-b', name: 'billing', slug: 'billing' },
      cloud_projects: [
        {
          id: 'p-b',
          name: 'billing',
          slug: 'billing',
          team: registry.team,
          environments: [{ id: 'e-b', name: 'production', production: true, branch: 'main', manifest: null }],
        },
      ],
      environments: [{ id: 'e-b', name: 'production', production: true, branch: 'main' }],
      environment: null,
    }
    let now: Status = { ...status, candidate: null }
    const h = await mount(
      () => now,
      add,
      answers({
        'iii-cloud::project::resolve': () => {
          now = { ...status, candidate }
          return candidate
        },
      }),
    )
    await tab()
    await click(btn('Choose its folder'))
    expect(text()).toContain('Where is acme/billing on this machine?')
    expect(el.querySelector('input[aria-label="Folder of acme/billing"]')).not.toBeNull()
    expect(el.querySelector('[data-command]')?.textContent).toBe(
      'git clone https://github.com/acme/billing ~/workspaces/billing',
    )
    await type(el.querySelector('input[aria-label="Folder of acme/billing"]'), '~/workspaces/billing')
    await click(btn('Use this folder'))
    // The worker takes absolute folders: `~` is the home the page knows from the folders it lists.
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: '~/workspaces/billing', cloud_project_id: 'p-b' }])
    expect(stepOf()).toBe('Add a project, step 2 of 3')
    expect(detail('Project')?.value).toBe('billing')
    expect(go()?.textContent).toBe('Use')
  })

  it("a folder of another repository is refused in the project's own panel, with the worker sentence only", async () => {
    const sentence =
      'This folder is iii-hq/notes. billing is built from acme/billing: pick a folder of that repository.'
    await mount(
      status,
      add,
      answers({
        'iii-cloud::project::resolve': () => {
          throw Object.assign(new Error(`REPOSITORY_MISMATCH: ${sentence}`), { code: 'REPOSITORY_MISMATCH' })
        },
      }),
    )
    await tab()
    await click(btn('Choose its folder'))
    await click(btn('Use this folder'))
    expect(text().split(sentence)).toHaveLength(2)
    expect(text()).not.toContain('REPOSITORY_MISMATCH')
    expect(text()).toContain('Where is acme/billing on this machine?')
    expect(stepOf()).toBe('Add a project, step 1 of 3')
  })

  it("any refusal of a project's folder shows in that project's panel, and changing tabs drops it", async () => {
    await mount(
      status,
      add,
      answers({
        'iii-cloud::project::resolve': () => {
          throw Object.assign(new Error('This folder has no commits yet.'), { code: 'NO_COMMITS' })
        },
      }),
    )
    await tab()
    await click(btn('Choose its folder'))
    await click(btn('Use this folder'))
    expect(el.querySelector('.iii-cloud-add-panel')?.textContent).toContain('Commit something first')
    expect(text().split('Commit something first')).toHaveLength(2)
    await click([...el.querySelectorAll('[role=tab]')].find((t) => t.textContent === 'A folder on this machine'))
    expect(text()).not.toContain('Commit something first')
  })

  it('a team whose projects could not be read is said, never counted as empty', async () => {
    await mount(status, add, { 'iii-cloud::folders': folders, ...cloudAnswers({}) })
    await tab()
    expect(text()).toContain("iii cloud's projects could not be read")
    expect(el.querySelector('[role=status][data-variant=warn]')).not.toBeNull()
  })

  it('with more than one team, a team filter narrows the list', async () => {
    const two = {
      ...status,
      connection: {
        ...status.connection,
        teams: [
          { ...TEAM, role: 'Owner' },
          { id: 't2', name: 'acme', slug: 'acme', role: 'Member' },
        ],
      },
    } as Status
    await mount(
      two,
      add,
      answers({
        ...cloudAnswers({
          [`/teams/${TEAM.id}/projects`]: { projects: listed.slice(1) },
          '/teams/t2/projects': { projects: listed.slice(0, 1) },
        }),
      }),
    )
    await tab()
    expect(text()).toContain('4 projects in your teams')
    const select = el.querySelector('select[aria-label=Team]') as HTMLSelectElement
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value')?.set?.call(select, 't2')
      select.dispatchEvent(new Event('change', { bubbles: true }))
    })
    expect(text()).toContain('4 projects in your teams1 found')
    expect(rowOf('acme/billing')).toBeDefined()
  })
})

describe('the ways out: every refusal or odd state says what to do, and the page offers it', () => {
  const confirm = ctx({ at: 'setup', step: 'confirm' })
  const err = (code: string, message = code) => Object.assign(new Error(message), { code })
  const existing = boards['setup-existing']
  /** The existing project with every environment's own compose file set to `manifest`. */
  const owning = (manifest: string) => {
    const p = existing.status.project!
    return {
      ...existing.status,
      project: {
        ...p,
        environment: { ...p.environment!, manifest },
        environments: p.environments.map((e) => ({ ...e, manifest })),
        cloud_projects: p.cloud_projects?.map((c) => ({
          ...c,
          environments: c.environments?.map((e) => ({ ...e, manifest })),
        })),
      },
    }
  }

  it('a first environment named production is production unless turned off, which it says; a phone has the switch', async () => {
    ui.narrow = true
    await board('setup-new')
    await type(el.querySelector('#iii-cloud-np-env'), 'production')
    expect(el.querySelector('.iii-cloud-optcard:has(input:checked)')?.textContent).toContain('Production')
    await click(
      [...el.querySelectorAll('.iii-cloud-optcard input')].find((r) =>
        r.closest('label')?.textContent?.startsWith('Not production'),
      ) ?? null,
    )
    expect(text()).toContain('Named production but not production: turn Production on, or pick another name.')
    expect(labels()).toContain('Your agent')
  })

  it('a phone shows the folder path cut at its start: the path box carries the full path (UX-16)', async () => {
    ui.narrow = true
    await board('setup-new')
    const cut = el.querySelector('.iii-cloud-pathcut')
    expect(cut?.getAttribute('title')).toBe(cut?.textContent)
    expect(cut?.textContent).toMatch(/^~\//)
  })

  it('a new environment is never named production or prod: it would never be production', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'prod')
    await click(btn('Done'))
    expect(note()).toContain("A new environment here is never production, so it can't be named prod.")
    expect(go()?.disabled).toBe(true)
  })

  it('the closed row names what a new environment copies its secrets from', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    await click(btn('Done'))
    expect(detail('Environment')?.note).toContain('Its secrets and variables start as a copy of dev.')
  })

  it("an environment's own compose file not in this folder stays its own; the folder's can still be picked", async () => {
    const own = 'deploy/worker-compose.yaml'
    const file = { path: FILE, choosable: true, suggested_environment: null, issue: null, workers: 2 }
    await mount({ ...owning(own), compose_files: [file] }, ctx(existing.context), cloudAnswers(existing.cloud!))
    expect(detail('Compose file')?.value).toBe(own)
    expect(detail('Compose file')?.note).toContain('not in this folder')
    expect(changeOf('Compose file')).toBeTruthy()
  })

  it('a project with no environment names its first one in place, not behind Change', async () => {
    const p = existing.status.project!
    const empty = {
      ...existing.status,
      project: {
        ...p,
        environment: null,
        environments: [],
        cloud_projects: p.cloud_projects?.map((c) => ({ ...c, environments: [] })),
      },
    }
    await mount(empty, ctx(existing.context), cloudAnswers(existing.cloud!))
    expect(labels()).toContain('First environment')
    expect(note()).toContain('Name the new environment first.')
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    expect(go()?.disabled).toBe(false)
  })

  it('the only environment deleted meanwhile: Choose another reads the folder again and offers a new one', async () => {
    const s: Status = {
      ...base,
      project: { ...chosen, cloud_projects: [{ ...registry, environments: [DEV] }], environments: [DEV] },
      check: null,
    }
    const h = await mount(s, confirm, {
      'iii-cloud::project::use': err('ENVIRONMENT_DELETED', 'dev no longer exists in iii cloud.'),
      'iii-cloud::project::resolve': {},
    })
    await click(go())
    await click(btn('Choose another'))
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(1)
    expect(detail('Environment')?.value).toBe('New environment · …')
  })

  it('a sign-in refusal offers the browser sign-in', async () => {
    const h = await board(
      'setup-new',
      {},
      {
        'iii-cloud::project::create': err('NEEDS_BROWSER_SIGN_IN'),
        'iii-cloud::connect': {},
      },
    )
    await click(go())
    await click(btn('Sign in with your browser'))
    expect(of(h, 'iii-cloud::connect')).toEqual([{ method: 'browser' }])
  })

  it('a local run that holds the copy can be stopped from here', async () => {
    const h = await mount(existing.status, ctx(existing.context), {
      ...cloudAnswers(existing.cloud!),
      'iii-cloud::project::use': err(
        'RUN_BUSY',
        'A local run of dev is going since 10:00: stop it, or wait for it to end.',
      ),
      'iii-cloud::check::cancel': {},
    })
    await click(go())
    expect(text()).toContain('A local run of dev is going since 10:00')
    await click(btn('Stop the local run'))
    expect(of(h, 'iii-cloud::check::cancel')).toHaveLength(1)
    expect(text()).not.toContain('A local run of dev is going')
  })

  it("PROJECT_EXISTS keeps the worker's sentence and reads the folder again", async () => {
    const said =
      'iii-hq/registry already has a project in iii: open it from Add a project → Use a project already in iii cloud.'
    const h = await board(
      'setup-new',
      {},
      {
        'iii-cloud::project::create': err('PROJECT_EXISTS', said),
        'iii-cloud::project::resolve': {},
      },
    )
    await click(go())
    expect(text()).toContain(said)
    await click(btn('Read again'))
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(1)
  })

  it('a create whose answer was lost says it may be done, and reads the folder again', async () => {
    const h = await board(
      'setup-new',
      {},
      {
        'iii-cloud::project::create': new Error('call timed out after 180000ms'),
        'iii-cloud::project::resolve': {},
      },
    )
    await click(go())
    expect(text()).toContain('It may be done in iii cloud already')
    expect(text()).not.toContain('180000')
    await click(btn('Read again'))
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(1)
  })

  it('with several teams, the GitHub screen asks which team gets the access', async () => {
    const two = {
      ...base,
      connection: { ...base.connection, teams: [...base.connection.teams, { id: 't2', name: 'acme', role: 'Owner' }] },
      project: { ...notImported, github_access: false },
      check: null,
    } as Status
    const h = await mount(two, confirm, {
      'iii-cloud::api::write': { status: 200, body: {} },
    })
    const select = el.querySelector('select[aria-label=Team]') as HTMLSelectElement
    await act(async () => {
      select.value = 't2'
      select.dispatchEvent(new Event('change', { bubbles: true }))
    })
    await click(btn('Give access on GitHub'))
    expect(of(h, 'iii-cloud::api::write')).toMatchObject([{ method: 'POST', path: '/teams/t2/github/install' }])
  })

  it('a new project defaults to a team where the role can create, not the first one listed (GP-19)', async () => {
    const teams = [
      { id: 't0', name: 'guests', slug: 'guests', role: 'Developer' },
      { id: 't2', name: 'acme', slug: 'acme', role: 'Admin' },
    ]
    const two = {
      ...base,
      connection: { ...base.connection, teams },
      project: { ...notImported, team: null, teams: [], github_access: false },
      check: null,
    } as Status
    await mount(two, confirm)
    expect((el.querySelector('select[aria-label=Team]') as HTMLSelectElement).value).toBe('t2')
  })

  it('a chat folder the person has to fix keeps its reason on step 1', async () => {
    await mount(
      { ...boards['setup-new'].status, project: null },
      { ...ctx({ at: 'setup' }), workingDir: '/home/you/workspaces/registry' },
      {
        'iii-cloud::project::resolve': err('NO_COMMITS', 'This folder has no commits yet.'),
        'iii-cloud::folders': { path: '/home/you/workspaces', parent: '/home/you', folders: [] },
      },
    )
    expect(text()).toContain('Commit something first')
  })

  it('Browse after a path that is not there offers the home folder', async () => {
    const h = await mount({ ...base, project: chosen, check: null }, ctx({ at: 'setup', adding: true }), {
      ...cloudAnswers({}),
      'iii-cloud::folders': (q: { path?: string }) => {
        if (q.path === '~/nope')
          throw err('INVALID_REQUEST', "can't read ~/nope: No such file or directory (os error 2)")
        return { path: '/home/you', parent: null, folders: [] }
      },
    })
    await type(el.querySelector('input[aria-label=Folder]'), '~/nope')
    await click(btn('Browse'))
    await click(btn('Go to your home folder'))
    // No path: the worker lists the home folder.
    expect(of(h, 'iii-cloud::folders').at(-1)).toEqual({})
    expect(el.querySelector('.iii-cloud-add-browserpath')?.textContent).toBe('~')
  })

  it('a clone command quotes a folder with a space, and an OS error number is not shown', () => {
    expect(cloneCommand('acme/billing', '~/my projects/billing')).toBe(
      "git clone https://github.com/acme/billing ~/'my projects/billing'",
    )
    expect(cloneCommand('acme/billing', '~/workspaces/billing')).toBe(
      'git clone https://github.com/acme/billing ~/workspaces/billing',
    )
    expect(
      plainMessage({ code: 'INVALID_REQUEST', message: "can't read /root: Permission denied (os error 13)" }),
    ).toBe("can't read /root: Permission denied")
  })
})
