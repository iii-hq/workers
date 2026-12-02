// First time: sign in once, then one confirmation with the four rows (folder, project, environment, compose
// file), each changeable in place. What happens after the button is the Deploy place's.
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { CloudPage } from '../CloudPage'
import { boards, cardRecords } from '../fixtures'
import { base, project, TEAM } from '../fixtures/base'
import { chosen, DEV, FILE, notImported, registry } from '../fixtures/setup'
import { startStatus } from '../fixtures/start'
import { hubOf } from '../hub'
import { assistedHow, plainMessage } from '../model'
import type { Status } from '../types'
import { type Call, fakeHost } from './host'
import { board, btn, click, cloudAnswers, ctx, el, flush, lastCall, mount, root, text, type, usePage } from './util'

usePage()

const radios = (group: string) => [...el.querySelectorAll(`[role=radiogroup][aria-label="${group}"] [role=radio]`)]
const radio = (group: string, label: string) => radios(group).find((r) => r.textContent?.startsWith(label))
const checked = (group: string) =>
  radios(group)
    .find((r) => r.getAttribute('aria-checked') === 'true')
    ?.textContent?.trim()
const of = (h: { calls: Call[] }, id: string) => h.calls.filter((c) => c.id === id).map((c) => c.payload)
/** The page's own calls, without the status and cloud reads. */
const sent = (h: { calls: Call[] }) =>
  h.calls.map((c) => c.id).filter((id) => id !== 'iii-cloud::status' && id !== 'iii-cloud::api')
const path = () => el.querySelector('[role=toolbar] nav')?.textContent
/** The four rows: label to its value (first line) and note. */
const detail = (label: string) => {
  const r = [...el.querySelectorAll('.iii-cloud-detail')].find(
    (x) => x.querySelector('.iii-cloud-detail-label')?.textContent === label,
  )
  return r
    ? {
        value: r.querySelector('.iii-cloud-detail-value')?.firstChild?.textContent,
        note: r.querySelector('.iii-cloud-detail-note')?.textContent,
        change: r.querySelector('button') as HTMLButtonElement,
      }
    : null
}
const changeOf = (label: string) => detail(label)?.change
const opened = () => [...el.querySelectorAll('.iii-cloud-detail-open .iii-cloud-setup-label')].map((x) => x.textContent)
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
const primary = () => el.querySelector('button[data-variant=primary]') as HTMLButtonElement | null

describe('sign in (First1)', () => {
  it('an expired code offers a new sign-in with a new code, not the same page again', async () => {
    const s = boards['setup-signin'].status
    const h = await mount(
      {
        ...s,
        connection: {
          ...s.connection,
          device: { ...s.connection.device!, expires_at: new Date(Date.now() - 1000).toISOString() },
        },
      },
      ctx({ at: 'setup' }),
    )
    expect(text()).toContain('This code expired.')
    expect(el.querySelector('a[href="https://cloud.iii.dev/device"]')).toBeNull()
    await click(btn('Get a new code'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
  })

  it('waiting: the code, the wait, the page again, one note, the API key under a disclosure; no list of steps, no rail', async () => {
    await board('setup-signin')
    expect(el.querySelector('h2#iii-cloud-signin')?.textContent).toBe('Sign in to iii cloud')
    expect(text()).toContain('check that it shows this code, then approve.')
    expect(el.querySelector('.iii-cloud-setup-lead')?.textContent).not.toContain('opened')
    expect(text()).toContain('WXYZ-1234')
    expect(text()).toMatch(/Waiting for your approval · the code expires in 9 min/)
    const link = el.querySelector('a[href="https://cloud.iii.dev/device"]')
    expect(link?.getAttribute('target')).toBe('_blank')
    expect(link?.textContent).toBe('Open cloud.iii.dev/device (opens in a new tab)')
    expect(el.innerHTML).not.toMatch(/href="[^"]*WXYZ/)
    expect(text()).toContain('The session stays on this machine. Your agent can use it but never reads it.')
    expect(text()).toContain('After you approve, this page goes on by itself.')
    expect(text()).not.toMatch(/You step in|Where you step in/)
    expect(el.querySelector('aside')).toBeNull()
    // A waiting sign-in can always be cancelled, on the first run too: it ends in the worker.
    expect(btn('Cancel')).toBeTruthy()
    expect(path()).toBe('Put this project on iii cloud')
  })

  it('with projects on this machine, Cancel ends the sign-in and goes back to Projects', async () => {
    const h = await mount(
      { ...startStatus, connection: boards['setup-signin'].status.connection },
      ctx({ at: 'setup' }),
    )
    expect(text()).toContain('WXYZ-1234')
    await click(btn('Cancel'))
    expect(of(h, 'iii-cloud::disconnect')).toEqual([{}])
    expect(path()).toBe('Home')
  })

  it('on the first run Cancel ends the sign-in and stays on the sign-in', async () => {
    const h = await board('setup-signin')
    await click(btn('Cancel'))
    expect(of(h, 'iii-cloud::disconnect')).toEqual([{}])
    expect(path()).toBe('Put this project on iii cloud')
  })

  it('a key iii cloud refuses stays typed: Save works again without typing it twice', async () => {
    const err = Object.assign(new Error('rejected'), { code: 'KEY_REJECTED' })
    const h = await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      {},
      { 'iii-cloud::connect': err },
    )
    await click(btn("Can't use a browser here? Use an API key"))
    expect(text()).toContain("under your team's API keys")
    expect(text()).toContain('Paste the key first.')
    const key = () => el.querySelector('input[type="password"]') as HTMLInputElement
    await type(key(), 'k-123')
    await click(btn('Save key'))
    expect(key().value).toBe('k-123')
    expect(btn('Save key')?.hasAttribute('disabled')).toBe(false)
    expect(text()).toContain('iii cloud rejected the API key')
    expect(of(h, 'iii-cloud::connect')).toHaveLength(1)
  })

  it('the key goes to the vault with secrets::set, then connect carries only its name', async () => {
    const h = await mount({ ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } })
    expect(text()).not.toContain('Waiting for your approval')
    // The browser button calls connect; the API key waits behind a disclosure, named IIICLOUD_API_KEY.
    await click(btn('Sign in with the browser'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
    expect(el.querySelector('#iii-cloud-secret-name')).toBeNull()
    await click(btn("Can't use a browser here? Use an API key"))
    expect((el.querySelector('#iii-cloud-secret-name') as HTMLInputElement).value).toBe('IIICLOUD_API_KEY')
    expect(text()).toContain("It can't create projects or environments, so adding a project needs the browser")
    await type(el.querySelector('input[type="password"]'), 'k-123')
    await click(btn('Save key'))
    expect(sent(h).slice(-2)).toEqual(['secrets::set', 'iii-cloud::connect'])
    expect(lastCall(h.calls)?.payload).toEqual({ method: 'api_key', secret: 'IIICLOUD_API_KEY' })
    expect(h.calls.filter((c) => JSON.stringify(c).includes('k-123')).map((c) => c.id)).toEqual(['secrets::set'])
  })

  it('a secret this save created is deleted when the key is definitively refused; never an existing one, never on a timeout', async () => {
    const cases = [
      [[], 'KEY_REJECTED', 1],
      [[], 'KEY_SIGN_IN_UNAVAILABLE', 1],
      [[{ name: 'IIICLOUD_API_KEY' }], 'KEY_REJECTED', 0],
      [[], 'TIMEOUT', 0],
    ] as const
    for (const [existing, code, deletes] of cases) {
      const refuse = Object.assign(new Error('no'), { code })
      const h = await mount(
        { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
        ctx({ at: 'setup' }),
        { 'secrets::list': { secrets: existing }, 'iii-cloud::connect': refuse },
      )
      await click(btn("Can't use a browser here? Use an API key"))
      await type(el.querySelector('input[type="password"]'), 'k-123')
      await click(btn('Save key'))
      await flush()
      expect(of(h, 'iii-cloud::connect').at(-1)).toEqual({ method: 'api_key', secret: 'IIICLOUD_API_KEY' })
      expect(of(h, 'secrets::delete')).toHaveLength(deletes)
      if (deletes) expect(of(h, 'secrets::delete')[0]).toEqual({ name: 'IIICLOUD_API_KEY' })
    }
  })

  it('KEY_SIGN_IN_UNAVAILABLE: plain words and a browser sign-in, not an error about ids', async () => {
    const err = Object.assign(new Error("This iii cloud can't sign in with an API key yet."), {
      code: 'KEY_SIGN_IN_UNAVAILABLE',
    })
    const h = await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      ctx({ at: 'setup' }),
      { 'iii-cloud::connect': (p: Record<string, unknown>) => (p.method === 'api_key' ? Promise.reject(err) : {}) },
    )
    await click(btn("Can't use a browser here? Use an API key"))
    await type(el.querySelector('input[type="password"]'), 'k-123')
    await click(btn('Save key'))
    expect(text()).toContain("can't sign in with an API key yet. Sign in with the browser instead.")
    expect(text()).not.toContain('Something went wrong')
    await click(btn('Sign in with the browser'))
    expect(lastCall(h.calls)).toEqual({ id: 'iii-cloud::connect', payload: { method: 'browser' } })
  })

  it('BROWSER_SIGN_IN_UNAVAILABLE: a warn panel with Try again; the key opens with its name focused', async () => {
    const err = Object.assign(new Error('This iii cloud does not accept worker sign-in yet; use an API key.'), {
      code: 'BROWSER_SIGN_IN_UNAVAILABLE',
    })
    await mount(
      { ...boards['setup-signin'].status, connection: { ...cardRecords.signedOut } },
      {},
      { 'iii-cloud::connect': err },
    )
    await click(btn('Sign in with the browser'))
    const panel = el.querySelector('[role=status][data-variant=warn]')?.textContent ?? ''
    expect(panel).toContain("Browser sign-in isn't available on this iii cloud yet")
    expect(panel).toContain('Use an API key below.')
    expect(btn('Sign in with the browser')).toBeNull()
    expect(btn('Try again')?.getAttribute('data-variant')).toBe('secondary')
    expect(document.activeElement?.id).toBe('iii-cloud-secret-name')
  })

  it('SIGN_IN_REQUIRED brings the page back to the sign-in, which goes on by itself afterwards', async () => {
    const p = { ...base.check!.problems[0], id: 'sir', code: 'SIGN_IN_REQUIRED', owner: 'person' as const }
    const h = await mount({ ...base, check: { ...base.check!, problems: [p] } }, ctx({ at: 'setup' }, 2))
    expect(text()).toContain('Your sign-in expired')
    await click(btn('Sign in again'))
    expect(of(h, 'iii-cloud::connect')).toEqual([{ method: 'browser' }])
  })

  it('signed in, the sign-in is never asked again: the confirmation shows at once', async () => {
    await board('setup-existing', ctx({ at: 'setup', step: 'signin' }))
    expect(text()).toContain('Put registry on iii cloud')
    expect(text()).not.toContain('Sign in to iii cloud')
  })
})

describe('confirm (First2): four rows, each filled with what the page found', () => {
  it('a repository iii cloud has not imported: the folder, a new project, a new environment, the recommended compose file', async () => {
    await board('setup-new')
    expect(el.querySelector('.iii-cloud-setup-title')?.textContent).toBe('Put registry on iii cloud')
    expect(text()).toContain(
      "The page read your folder and filled this in. Change anything that's wrong, then continue.",
    )
    expect([...el.querySelectorAll('.iii-cloud-detail-label')].map((l) => l.textContent)).toEqual([
      'Folder',
      'Project',
      'Environment',
      'Compose file',
    ])
    expect(detail('Folder')).toMatchObject({
      value: '~/workspaces/registry',
      note: 'iii-hq/registry on GitHub · you are on main',
    })
    expect(detail('Project')).toMatchObject({
      value: 'New project: registry',
      note: 'No project in team iii is built from this repository yet',
    })
    expect(detail('Environment')).toMatchObject({
      value: 'New environment: test',
      note: assistedHow(),
    })
    expect(detail('Compose file')).toMatchObject({ value: FILE, note: 'Has its iii cloud settings · 9 workers' })
    for (const label of ['Folder', 'Project', 'Environment', 'Compose file']) {
      expect(changeOf(label)?.textContent).toBe('Change')
      expect(changeOf(label)?.getAttribute('aria-label')).toBe(`Change ${label.toLowerCase()}`)
    }
    expect(text()).toContain(
      'Your agent works in a clean copy of what is committed, so your folder stays as it is. The 4 uncommitted changes in your folder stay there: commit them to include them.',
    )
    expect(el.querySelector('aside')).toBeNull()
    // The button says what it does, and what is created.
    expect(primary()?.textContent).toBe('Create registry in iii cloud')
    expect(text()).toContain(
      'This creates registry and its test environment in iii cloud. Nothing is checked or deployed until you press Deploy.',
    )
    // Nothing to go back to on the first run.
    expect(btn('Cancel')).toBeNull()
  })
})

describe('Change: each row opens in place, one at a time', () => {
  it('opening a row closes the other; Done closes it; nothing is called', async () => {
    const h = await board('setup-existing')
    await click(changeOf('Project') ?? null)
    expect(opened()).toEqual(['Project'])
    expect(detail('Project')).toBeNull()
    expect(detail('Folder')).not.toBeNull()
    await click(changeOf('Environment') ?? null)
    expect(opened()).toEqual(['Environment'])
    expect(detail('Project')).not.toBeNull()
    expect(text()).toContain('Picking one changes nothing in iii cloud.')
    await click(btn('Done'))
    expect(opened()).toEqual([])
    expect(sent(h)).toEqual([])
  })

  it('Folder: another folder reads again, with project::resolve, and the page stays here', async () => {
    const h = await board('setup-new')
    await click(changeOf('Folder') ?? null)
    // The picker, what was found, and "Let your agent edit this folder" closed by default.
    expect((el.querySelector('[data-directory-picker]') as HTMLInputElement).value).toBe(
      '/home/you/workspaces/registry',
    )
    expect(text()).toContain('iii-hq/registry on GitHub')
    expect(text()).toContain('4 uncommitted changes; they stay in your folder')
    expect(text()).toContain('To use another folder, click the folder above.')
    expect(el.querySelector('[role=alertdialog]')).toBeNull()
    expect(btn('Let your agent edit this folder instead of a copy')).toBeTruthy()
    await type(el.querySelector('[data-directory-picker]'), '/home/you/workspaces/other')
    expect(lastCall(h.calls)).toEqual({
      id: 'iii-cloud::project::resolve',
      payload: { path: '/home/you/workspaces/other' },
    })
    expect(text()).toContain('Put registry on iii cloud')
  })

  it('Folder: letting the agent edit the folder asks first; then the check uses it with no copy', async () => {
    const h = await board('setup-existing')
    await click(changeOf('Folder') ?? null)
    await click(btn('Let your agent edit this folder instead of a copy'))
    expect(el.querySelector('[role=alertdialog]')?.textContent).toContain('Let your agent edit your own files?')
    await click(btn('Edit my own files'))
    expect(text()).toContain('Your agent will change the files in this folder directly, with no separate copy.')
    await click(btn('Done'))
    expect(text()).toContain('Your agent changes the files in this folder directly, with no separate copy.')
    await click(primary())
    expect(of(h, 'iii-cloud::project::use')[0]).toMatchObject({ mode: 'checkout' })
    expect(of(h, 'iii-cloud::project::use')[0]).not.toHaveProperty('bring_changes')
  })

  it('Project: the project of this repository, "New project", the other repositories by name; the choice changes the row and the button', async () => {
    await board('setup-existing')
    // The repository has a project: it, the environment that is not production, the one in use is not asked.
    expect(detail('Project')).toMatchObject({
      value: 'registry',
      note: 'It is built from this repository · 2 environments',
    })
    expect(detail('Environment')?.value).toBe('dev')
    expect(detail('Environment')?.note).toBe(assistedHow())
    expect(detail('Compose file')?.value).toBe(FILE)
    // Nothing is created: the button only links the folder.
    expect(primary()?.textContent).toBe('Use registry')
    expect(text()).toContain(
      'This links the folder to registry · dev. Nothing is checked or deployed until you press Deploy.',
    )
    await click(changeOf('Project') ?? null)
    expect(radios('Built from iii-hq/registry (this folder)').map((r) => r.textContent)).toEqual([
      'registry2 environments',
    ])
    // Every project of the person's teams, with its repository: no dead end.
    expect(radios('Other projects').map((r) => r.textContent)).toEqual([
      'hello-iiiBuilt from iii-hq/hello-iii · 1 environment',
      'docs-siteBuilt from iii-hq/docs-site',
      'learn-iiiBuilt from iii-hq/learn-iii · 3 environments',
    ])
    expect(text()).toContain('Other projects of team iii')
    // The team already has a project built from this repository: iii cloud would refuse a second, so none is offered.
    expect(radios('New project')).toEqual([])
    expect(text()).toContain('already has a project built from iii-hq/registry')
    expect(checked('Built from iii-hq/registry (this folder)')).toMatch(/^registry/)
    expect(text()).not.toContain('Open their folder to work on')
    expect(text()).not.toContain('are built from other repositories')
  })

  it('Environment: the environments with what iii cloud has live, a new one with its name and branch', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    expect(text()).toContain(
      'Each environment is one live copy of the app, with its own address, database and secrets.',
    )
    expect(radios('Environment').map((r) => r.textContent)).toEqual([
      'productionDeploys when a pull request into main is merged.',
      'devCheck, then deployLive · 9c04e7f',
      'New environmentYou pick a name. Its secrets and variables start as a copy, and it is deployed after a check.',
    ])
    // The one sentence of the assisted deploy is said once, under the rows.
    expect(text()).toContain(assistedHow())
    expect(checked('Environment')).toMatch(/^dev/)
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
    expect(detail('Environment')?.value).toBe('New environment: staging')
    expect(primary()?.textContent).toBe('Add staging to registry')
  })

  it('New environment: the branch hint says whether it gets its own branch (default, shared, own)', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await type(el.querySelector('#iii-cloud-ne-name'), 'staging')
    const hint = () => el.querySelector('#iii-cloud-ne-branch-hint')?.textContent
    const branch = el.querySelector('#iii-cloud-ne-branch')
    expect(el.querySelector('label[for=iii-cloud-ne-branch]')?.textContent).toBe('Branch')
    // The default branch: never pushed.
    expect(hint()).toBe('Its first checked deploy gives it its own branch, iii-cloud/staging. main is never pushed.')
    // A branch another environment follows (dev's).
    await type(branch, 'develop')
    expect(hint()).toBe('Its first checked deploy gives it its own branch, iii-cloud/staging. develop is never pushed.')
    // A branch nobody follows.
    await type(branch, 'feature')
    expect(hint()).toBe(
      'A deploy sends the checked commit to feature. A push to feature from anywhere else deploys without the check.',
    )
  })

  it('Environment of a new project: its name and whether it is production', async () => {
    await board('setup-new')
    await click(changeOf('Environment') ?? null)
    await type(el.querySelector('#iii-cloud-np-env'), 'prod')
    expect(text()).toContain('Not production: you confirm each deploy here.')
    await click(el.querySelector('input[type=checkbox]'))
    expect(text()).toContain('Deploys when a pull request into main is merged.')
    await click(btn('Done'))
    expect(detail('Environment')).toMatchObject({
      value: 'New environment: prod',
      note: 'Deploys when a pull request into main is merged.',
    })
  })

  it('a new project\'s first environment takes the name rule: "Staging" waits, with the rule and the reason', async () => {
    await board('setup-new')
    await click(changeOf('Environment') ?? null)
    await type(el.querySelector('#iii-cloud-np-env'), 'Staging')
    expect(text()).toContain('Lowercase letters, digits and hyphens, at most 30.')
    expect(el.querySelector('#iii-cloud-np-env')?.getAttribute('aria-invalid')).toBe('true')
    expect(primary()?.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('Name the first environment with lowercase letters, digits and hyphens')
    await type(el.querySelector('#iii-cloud-np-env'), 'staging')
    expect(primary()?.hasAttribute('disabled')).toBe(false)
  })

  it('a folder with no compose file shows no file and no fallback name, and waits with the reason', async () => {
    await mount(
      { ...base, project: { ...notImported, importable: null }, compose_files: [], check: null },
      ctx({ at: 'setup', step: 'confirm' }),
    )
    expect(detail('Compose file')?.note).toBe('None found in this folder yet')
    expect(text()).not.toContain('worker-compose.yaml')
    expect(primary()?.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('No compose file was found in this folder yet.')
  })

  it('INVALID_REQUEST outside a value save is not "Nothing was saved"', () => {
    expect(plainMessage({ code: 'INVALID_REQUEST', message: 'the vault did not answer' })).toBe(
      'the vault did not answer',
    )
    expect(plainMessage({ code: 'INVALID_REQUEST', message: 'x\nstderr: boom' })).toBe("That request can't be taken.")
    expect(
      plainMessage({ code: 'NO_PROJECT', message: 'No environment is selected. Call iii-cloud::project::use.' }),
    ).not.toContain('iii-cloud::')
  })

  it("a test fixture is never the default compose file, though it is listed first and is the environment's own", async () => {
    const fixture = 'apps/iii-api/test/race/worker-compose.yaml'
    const real = 'apps/iii-api/worker-compose.yaml'
    const file = (path: string) => ({ path, choosable: true, suggested_environment: null, issue: null, workers: 2 })
    const s = boards['setup-existing'].status
    await mount(
      {
        ...s,
        project: { ...s.project!, environment: { ...s.project!.environment!, manifest: fixture } },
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
    await click(radio('Compose file the cloud runs', fixture) ?? null)
    expect(checked('Compose file the cloud runs')).toContain(fixture)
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
          // The environment on screen is the cloud project's: its file is the one to keep.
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

  it('adding a folder of a project iii cloud already has still lists its compose files', async () => {
    const s = boards['setup-existing'].status
    const file = { path: 'worker-compose.yaml', choosable: true, suggested_environment: null, issue: null, workers: 1 }
    await mount(
      { ...s, compose_files: [], candidate: { ...s.project!, importable: null }, candidate_compose_files: [file] },
      ctx({ at: 'setup', adding: true, path: s.project!.path, step: 'confirm' } as never),
    )
    expect(text()).not.toContain('No compose file was found')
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
})

describe('the button: imports only, then the environment page', () => {
  it('an existing project and environment: use, never check; the file picked is kept for the check; then the environment', async () => {
    const b = boards['setup-existing']
    const up = takesUp(b.status, DEV)
    const h = await mount(up.status, ctx(b.context), { ...cloudAnswers(b.cloud!), 'iii-cloud::project::use': up.use })
    await click(changeOf('Compose file') ?? null)
    await click(radio('Compose file the cloud runs', 'api/worker-compose.staging.yaml') ?? null)
    await click(btn('Done'))
    await click(primary())
    expect(sent(h).filter((id) => id.startsWith('iii-cloud::project') || id === 'iii-cloud::check')).toEqual([
      'iii-cloud::project::use',
    ])
    expect(of(h, 'iii-cloud::project::use')).toEqual([
      {
        path: '/home/you/workspaces/registry',
        cloud_project_id: 'p1',
        environment_id: DEV.id,
        mode: 'worktree',
      },
    ])
    expect(of(h, 'iii-cloud::check')).toEqual([])
    expect(hubOf(h.host).pickedManifest(DEV.id)).toBe('api/worker-compose.staging.yaml')
    expect(path()).toBe('Home / registry · dev')
  })

  it('the file kept for the later check is always the one the row shows, the environment’s own included', async () => {
    const h = await board('setup-existing')
    await click(primary())
    expect(hubOf(h.host).pickedManifest(DEV.id)).toBe(FILE)
    expect(of(h, 'iii-cloud::check')).toEqual([])
  })

  it('the compose file is the own of the environment on screen, not of the one selected first', async () => {
    // The folder read selects production; the Environment row shows dev, whose file is another.
    const STAGING = 'api/worker-compose.staging.yaml'
    const b = boards['setup-existing']
    const envs = [registry.environments![0], { ...DEV, manifest: STAGING }]
    const status = { ...b.status, project: { ...chosen, cloud_projects: [{ ...registry, environments: envs }] } }
    const h = await mount(status, ctx(b.context!), cloudAnswers(b.cloud ?? {}))
    expect(text()).toContain(STAGING)
    await click(primary())
    expect(hubOf(h.host).pickedManifest(DEV.id)).toBe(STAGING)
  })

  it('a project with no repository is not offered: no folder could be picked for it', async () => {
    const b = boards['setup-existing']
    const listed = (b.cloud as Record<string, { projects: unknown[] }>)[`/teams/${TEAM.id}/projects`]
    await mount(
      b.status,
      ctx(b.context!),
      cloudAnswers({
        ...b.cloud,
        [`/teams/${TEAM.id}/projects`]: { projects: [...listed.projects, { id: 'x9', name: 'loose-ends' }] },
      }),
    )
    await click(changeOf('Project') ?? null)
    expect(text()).toContain('docs-site')
    expect(text()).not.toContain('loose-ends')
  })

  it('the projects read failing says it in plain words, never the raw text', async () => {
    const b = boards['setup-existing']
    const raw = { status: 500, body: { code: 'CLOUD_ERROR', message: 'fatal: unable to access the host' } }
    await mount(b.status, ctx(b.context!), {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::api': (q: Record<string, unknown>) =>
        String(q.path) === `/teams/${TEAM.id}/projects` ? raw : cloudAnswers(b.cloud ?? {})['iii-cloud::api'](q),
    })
    await click(changeOf('Project') ?? null)
    expect(text()).toContain('projects could not be read')
    expect(text()).toContain('iii cloud had a problem. Try again in a moment.')
    expect(text()).not.toContain('fatal:')
  })

  it('a new project: create, then use the made ids; its first environment is the one opened', async () => {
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
    await click(primary())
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
      {
        path: '/home/you/workspaces/registry',
        cloud_project_id: 'p-new',
        environment_id: 'e-new',
        mode: 'worktree',
      },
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
    await click(primary())
    expect(sent(h).filter((id) => id.startsWith('iii-cloud::project') || id === 'iii-cloud::check')).toEqual([
      'iii-cloud::project::create_environment',
      'iii-cloud::project::use',
    ])
    expect(primary()).toBeNull()
    expect(of(h, 'iii-cloud::project::create_environment')).toEqual([
      { cloud_project_id: 'p1', name: 'staging', branch: 'main', manifest: FILE, copy_from: DEV.id },
    ])
    expect(of(h, 'iii-cloud::project::use')[0]).toMatchObject({ cloud_project_id: 'p1', environment_id: 'e-stg' })
    expect(path()).toBe('Home / registry · staging')
  })

  it('a create iii cloud refuses stops there: its own sentence, no use, and the button stays', async () => {
    const err = Object.assign(new Error('Only an Owner can create projects. (Your role is Developer.)'), {
      code: 'TEAM_FORBIDDEN',
    })
    const h = await board('setup-new', {}, { 'iii-cloud::project::create': err })
    await click(primary())
    expect(sent(h)).toEqual(['iii-cloud::project::create'])
    expect(text()).toContain('iii cloud says: Your role is Developer.')
    expect(primary()?.disabled).toBe(false)
    expect(path()).toBe('Put this project on iii cloud')
  })

  it('PROJECT_DELETED on use: a panel with "Choose another", which picks another project', async () => {
    const other = { ...registry, id: 'p2', name: 'registry-eu', environments: [{ ...DEV, id: 'e-eu' }] }
    const s: Status = { ...base, project: { ...chosen, cloud_projects: [registry, other] }, check: null }
    const gone = Object.assign(new Error('registry no longer exists in iii cloud.'), { code: 'PROJECT_DELETED' })
    await mount(s, ctx({ at: 'setup', step: 'confirm' }), { 'iii-cloud::project::use': gone })
    await click(primary())
    expect(text()).toContain('registry no longer exists in iii cloud.')
    await click(btn('Choose another'))
    expect(detail('Project')?.value).toBe('registry-eu')
    expect(detail('Environment')?.value).toBe('dev')
  })

  it('a folder with nothing uncommitted: the copy sentence has no second part', async () => {
    const clean = { ...notImported, checkout: { ...notImported.checkout, changed_files: [] } }
    await mount({ ...base, project: clean, check: null }, ctx({ at: 'setup', step: 'confirm' }))
    expect(text()).toContain('Your agent works in a clean copy of what is committed, so your folder stays as it is.')
    expect(text()).not.toContain('uncommitted change')
  })

  it('only secret-like files uncommitted: they are not counted and never advised to be committed', async () => {
    const secrets = { ...notImported, checkout: { ...notImported.checkout, changed_files: ['.env', '.env.local'] } }
    await mount({ ...base, project: secrets, check: null }, ctx({ at: 'setup', step: 'confirm' }))
    expect(text()).not.toContain('uncommitted change')
    expect(text()).not.toContain('commit them')
    expect(text()).toContain('2 look like secrets and stay on this machine.')
  })

  it('iii cloud cannot see the repository on GitHub: the button waits and says why; the agent imports it', async () => {
    const unseen = { ...notImported, github_access: false }
    const h = fakeHost({ ...base, project: unseen, check: null }, { 'iii-cloud::handoff': { id: 'h', marker: '[m]' } })
    await act(async () =>
      root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    expect(primary()?.disabled).toBe(true)
    expect(text()).toContain("iii cloud can't see iii-hq/registry on GitHub yet.")
    await click(btn('Ask the agent to import it'))
    expect(of(h, 'iii-cloud::handoff')[0]).toMatchObject({ kind: 'import' })
    expect(h.compose.mock.calls[0][0].text).toContain('Import iii-hq/registry')
  })

  it('Do it for me asks how far to go, recommends a test, and hands the agent an auto hand-off with the mode', async () => {
    const unseen = { ...notImported, github_access: false }
    const h = fakeHost({ ...base, project: unseen, check: null }, { 'iii-cloud::handoff': { id: 'h', marker: '[m]' } })
    await act(async () =>
      root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    await click(btn('Do it for me'))
    expect(of(h, 'iii-cloud::handoff')).toHaveLength(0)
    // The recommended choice is first and marked: not imported yet, so a test.
    const choices = [...el.querySelectorAll('[role=dialog] button')].map((b) => b.textContent)
    expect(choices.slice(0, 2)).toEqual(['Just test the deploy (recommended)', 'Get it production-ready'])
    await click(btn('Just test the deploy (recommended)'))
    expect(of(h, 'iii-cloud::handoff')[0]).toMatchObject({ kind: 'auto', mode: 'test' })
    expect(h.compose.mock.calls[0][0].text).toContain('the whole way')
    // The other choice sends its own mode.
    const h2 = fakeHost({ ...base, project: unseen, check: null }, { 'iii-cloud::handoff': { id: 'h', marker: '[m]' } })
    await act(async () =>
      root.render(<CloudPage host={h2.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    await click(btn('Do it for me'))
    await click(btn('Get it production-ready'))
    expect(of(h2, 'iii-cloud::handoff')[0]).toMatchObject({ kind: 'auto', mode: 'production' })
  })

  it('while the repository is not visible, coming back to the window and Refresh read it again', async () => {
    const unseen = { ...notImported, github_access: false, team: null }
    const h = fakeHost({ ...base, project: unseen, check: null }, { 'iii-cloud::project::resolve': {} })
    await act(async () =>
      root.render(<CloudPage host={h.host} panelSide="right" tabId="t" {...ctx({ at: 'setup', step: 'confirm' })} />),
    )
    await flush()
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(0)
    expect(text()).toContain('checks again when you come back')
    // One return to the window fires both events: one read, and no team the person did not pick.
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'))
      window.dispatchEvent(new Event('focus'))
    })
    await flush()
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: unseen.path }])
    await click(btn('Refresh'))
    expect(of(h, 'iii-cloud::project::resolve')).toHaveLength(2)
  })

  it('a new environment with no name yet: the button waits and says why', async () => {
    await board('setup-existing')
    await click(changeOf('Environment') ?? null)
    await click(radio('Environment', 'New environment') ?? null)
    await click(btn('Done'))
    expect(primary()?.disabled).toBe(true)
    expect(text()).toContain('Name the new environment first.')
  })
})

describe('no folder known yet, and adding a project', () => {
  it('no project yet: the chat folder resolves on arrival; the picker shows until it does', async () => {
    const h = await mount(
      { ...boards['setup-new'].status, project: null },
      { ...ctx({ at: 'setup', step: 'confirm' }), workingDir: '/home/you/workspaces/registry' },
    )
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: '/home/you/workspaces/registry' }])
    expect(primary()).toBeNull()
  })

  it('a chat folder that is gone: the empty picker, no error about a folder nobody chose', async () => {
    const gone = Object.assign(new Error('The folder does not exist.'), { code: 'NOT_A_GIT_REPO' })
    await mount(
      { ...boards['setup-new'].status, project: null },
      { ...ctx({ at: 'setup', step: 'confirm' }), workingDir: '/home/you/workspaces/registry-iii-cloud' },
      { 'iii-cloud::project::resolve': gone },
    )
    expect(text()).not.toContain('does not exist')
    expect(el.querySelector('[data-directory-picker]')?.getAttribute('placeholder')).toBe('Choose folder')
    // A person must see it is a choice: the dropdown-looking trigger, with a caret, never plain text.
    expect(el.querySelector('[data-directory-picker]')?.getAttribute('data-appearance')).toBe('chip')
  })

  it('the first step: the Folder editor is in a card, the picker says "Choose folder", no Done and no note about a button below', async () => {
    await mount({ ...base, project: null, check: null }, ctx({ at: 'setup' }))
    expect(el.querySelector('.iii-cloud-detailcard [data-directory-picker]')?.getAttribute('placeholder')).toBe(
      'Choose folder',
    )
    expect(btn('Done')).toBeNull()
    expect(text()).toContain('Pick the folder of your project. The page reads it and fills in the rest.')
    expect(primary()).toBeNull()
    expect(text()).not.toContain('Only the button below does')
    expect(el.querySelector('.iii-cloud-setup-title')?.textContent).toBe("Choose your project's folder")
    // Who is signed in is in the bar, as on the board.
    expect(el.querySelector('[role=toolbar]')?.textContent).toMatch(/you@example.com · team .+\(.+\)/)
  })

  it("the bar names the person as the console's header does: name, team, role capitalised", async () => {
    const b = { ...base, project: null, check: null }
    await mount(
      {
        ...b,
        connection: {
          ...b.connection,
          user: { id: 'u1', email: 'ana@example.com', name: 'Ana' },
          teams: b.connection.teams.map((t) => ({ ...t, role: 'owner' })),
        },
      },
      ctx({ at: 'setup' }),
    )
    expect(el.querySelector('[role=toolbar]')?.textContent).toContain('Ana · team iii (Owner)')
  })

  const candidate = {
    ...project(false),
    path: '/home/you/workspaces/billing',
    repository: 'iii-hq/billing',
    cloud_project: { id: 'p-billing', name: 'billing', slug: 'billing' },
    cloud_projects: [
      {
        id: 'p-billing',
        name: 'billing',
        slug: 'billing',
        team: registry.team,
        environments: [{ id: 'e-b', name: 'production', production: true, branch: 'main', manifest: null }],
      },
    ],
    environments: [{ id: 'e-b', name: 'production', production: true, branch: 'main' }],
    environment: null,
  }
  const stale: Status = { ...base, candidate }
  const add = ctx({ at: 'setup', adding: true })
  const projectsOf = (t: string) => `/teams/${t}/projects`
  const listed = [
    { id: 'p-billing', name: 'billing', repository: { full_name: 'iii-hq/billing' } },
    { id: 'p-docs', name: 'docs-site', repository: { full_name: 'iii-hq/docs-site' } },
  ]
  const cloud = cloudAnswers({ [projectsOf(TEAM.id)]: { projects: listed } })
  const folder = async (dir: string) => {
    await type(el.querySelector('[data-directory-picker]'), dir)
    await flush()
  }

  it('starts clean: the folder first, nothing read, even with the chat folder and an earlier candidate; no "how to start" screen', async () => {
    const h = await mount(stale, { ...add, workingDir: '/home/you/workspaces/billing' }, cloud)
    expect(path()).toBe('Home / Add a project')
    expect(el.querySelector('.iii-cloud-setup-title')?.textContent).toBe("Choose your project's folder")
    expect(text()).not.toContain('Choose how to start')
    expect(text()).not.toContain('Use a project already in iii cloud')
    expect(text()).not.toContain('Or pick a project already in iii cloud')
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([])
    expect(detail('Folder')).toBeNull()
    await click(btn('Cancel'))
    expect(path()).toBe('Home')
  })

  it('a folder of a repository iii cloud does not have: the same screen, a new project', async () => {
    const fresh = { ...candidate, cloud_project: null, cloud_projects: [], environments: [] }
    const h = await mount({ ...base, candidate: fresh }, add, { ...cloud, 'iii-cloud::project::resolve': () => fresh })
    await folder('/home/you/workspaces/billing')
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: '/home/you/workspaces/billing' }])
    expect(detail('Project')?.value).toBe('New project: billing')
    expect(primary()?.textContent).toBe('Create billing in iii cloud')
  })

  it('a folder whose repository already has a project: that project is filled in, no "Already" step', async () => {
    await mount(stale, add, { ...cloud, 'iii-cloud::project::resolve': () => candidate })
    await folder('/home/you/workspaces/billing')
    expect(text()).not.toContain('is already billing in iii cloud')
    expect(detail('Project')?.value).toBe('billing')
    expect(primary()?.textContent).toBe('Use billing')
  })

  // The status the worker would hold: the candidate is whatever the last `resolve` read.
  const following = (answer: (p: { path: string; cloud_project_id?: string }) => typeof candidate) => {
    let now: Status = { ...base, candidate: null }
    return {
      status: (() => now) as unknown as Status,
      resolve: (p: { path: string; cloud_project_id?: string }) => {
        const out = answer(p)
        now = { ...base, candidate: out }
        return out
      },
    }
  }
  const fresh = {
    ...candidate,
    path: '/home/you/workspaces/notes',
    repository: 'iii-hq/notes',
    cloud_project: null,
    cloud_projects: [],
    environments: [],
  } as unknown as typeof candidate
  const lastPicker = () => {
    const pickers = el.querySelectorAll('[data-directory-picker]')
    return pickers[pickers.length - 1]
  }

  it('Project › Change lists a project of another repository; picking it asks for its folder in place and resolves with its id', async () => {
    const f = following((p) => (p.cloud_project_id ? candidate : fresh))
    const h = await mount(f.status, add, { ...cloud, 'iii-cloud::project::resolve': f.resolve })
    await folder('/home/you/workspaces/notes')
    expect(detail('Project')?.value).toBe('New project: notes')
    await click(changeOf('Project') ?? null)
    expect(radios('Other projects').map((r) => r.textContent)).toEqual([
      'billingBuilt from iii-hq/billing',
      'docs-siteBuilt from iii-hq/docs-site',
    ])
    expect(text()).toContain('Other projects of team iii')
    expect(text()).not.toContain('Open their folder')
    await click(radio('Other projects', 'billing') ?? null)
    expect(text()).toContain('Where is iii-hq/billing on this machine?')
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([{ path: '/home/you/workspaces/notes' }])
    await type(lastPicker(), '/home/you/workspaces/billing')
    await flush()
    expect(of(h, 'iii-cloud::project::resolve').at(-1)).toEqual({
      path: '/home/you/workspaces/billing',
      cloud_project_id: 'p-billing',
    })
    expect(detail('Folder')?.value).toBe('~/workspaces/billing')
    expect(detail('Project')?.value).toBe('billing')
    expect(detail('Environment')?.value).toBe('production')
    expect(primary()?.textContent).toBe('Use billing')
  })

  it('a folder of another repository is refused in place, with the worker sentence', async () => {
    const sentence =
      'This folder is iii-hq/notes. billing is built from iii-hq/billing: pick a folder of that repository.'
    const f = following((p) => {
      // As the engine hands it over: the code in front of the worker's sentence.
      if (p.cloud_project_id)
        throw Object.assign(new Error(`REPOSITORY_MISMATCH: ${sentence}`), { code: 'REPOSITORY_MISMATCH' })
      return fresh
    })
    await mount(f.status, add, { ...cloud, 'iii-cloud::project::resolve': f.resolve })
    await folder('/home/you/workspaces/notes')
    await click(changeOf('Project') ?? null)
    await click(radio('Other projects', 'billing') ?? null)
    await type(lastPicker(), '/home/you/workspaces/notes')
    await flush()
    expect(text().split(sentence)).toHaveLength(2)
    expect(text()).toContain('Where is iii-hq/billing on this machine?')
    expect(opened()).toEqual(['Project'])
    // The sentence only, never the code; and the button can't import the folder read before while billing waits.
    expect(text()).not.toContain('REPOSITORY_MISMATCH')
    expect(primary()?.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('Pick the folder of iii-hq/billing first.')
  })

  it('the import button creates nothing checked: use, never check, then the environment page', async () => {
    const h = await mount(stale, add, { ...cloud, 'iii-cloud::project::resolve': () => candidate })
    await folder('/home/you/workspaces/billing')
    expect(text()).toContain(
      'This links the folder to billing · production. Nothing is checked or deployed until you press Deploy.',
    )
    // A project already in iii cloud lists no file of the folder: the one shown is the environment's, said so.
    expect(text()).not.toContain('None found in this folder yet')
    await click(primary())
    expect(of(h, 'iii-cloud::project::use')).toEqual([
      { path: '/home/you/workspaces/billing', cloud_project_id: 'p-billing', environment_id: 'e-b', mode: 'worktree' },
    ])
    expect(of(h, 'iii-cloud::check')).toEqual([])
  })

  it("the agent's copy is refused in the Folder row, with the main checkout offered", async () => {
    const copy = Object.assign(
      new Error('This is the copy your agent works in. Pick your own folder: /home/you/workspaces/billing'),
      { code: 'AGENT_COPY', fix: '/home/you/workspaces/billing' },
    )
    const h = await mount(stale, add, {
      ...cloud,
      'iii-cloud::project::resolve': (p: { path: string }) => {
        if (p.path.endsWith('-iii-cloud')) throw copy
        return candidate
      },
    })
    await folder('/home/you/workspaces/billing-iii-cloud')
    expect(text()).toContain('This is the copy your agent works in. Pick your own folder: /home/you/workspaces/billing')
    expect(detail('Folder')).toBeNull()
    await click(btn('Use /home/you/workspaces/billing'))
    expect(of(h, 'iii-cloud::project::resolve').at(-1)).toEqual({ path: '/home/you/workspaces/billing' })
  })

  it('the old context with newProject lands on the folder picker with nothing read', async () => {
    const h = await mount(stale, ctx({ at: 'setup', newProject: true }), cloud)
    expect(el.querySelector('[data-directory-picker]')).not.toBeNull()
    expect(of(h, 'iii-cloud::project::resolve')).toEqual([])
  })
})
