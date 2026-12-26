// The Deploy screen (DeployArea): one screen driven by state, no step rail. The check and Ready are CheckStage's
// (its own suite); here: opening with no check, Change, the deployment (stages, live, failed on the cloud, held), and
// the way out of each.
import { act } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { CloudPage } from '../CloudPage'
import { failureTitle } from '../FailureCard'
import { boards } from '../fixtures'
import { agent, apiPath, NOW } from '../fixtures/base'
import { DEV, devDeployments, live6, running6, serving5 } from '../fixtures/deploy'
import { hubOf } from '../hub'
import { pathOf } from '../route'
import type { BranchRef, Deploy, Status } from '../types'
import { type Call, fakeHost, push } from './host'
import {
  board,
  btn,
  byText,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  lastCall,
  mount,
  PRESS,
  place,
  root,
  text,
  type,
  ui,
  usePage,
  where,
  windowOpen,
  withProduction,
  withUnsentAuto,
} from './util'

usePage()

const worker = (calls: Call[]) =>
  calls.filter((c) => !['iii-cloud::status', 'iii-cloud::values', 'iii-cloud::api'].includes(c.id))
/** iii cloud's list of dev's deployments: #5 serves (the Change note and the Ready footer name it from this). */
const cloudList = (current: typeof serving5 | null = serving5, more: Record<string, unknown> = {}) =>
  cloudAnswers({
    ...more,
    [apiPath('/deployments', DEV.id)]: {
      deployments: [serving5, live6].map((d) => ({
        id: d.id,
        number: d.number,
        environment_id: DEV.id,
        type: 'push',
        status: 'ready',
        current: d.id === current?.id,
        commit: { sha: d.commit.sha },
        triggered_by: { user_id: null, api_key_id: null },
        created_at: d.created_at,
        finished_at: null,
      })),
    },
  })
const PASSED = /^9c04e7f passed at \d\d:\d\d, here, the way iii cloud will run it$/
const title = () =>
  (
    el.querySelector('.iii-cloud-cs-verdict > span') ??
    el.querySelector('.cl-pagehead h2') ??
    el.querySelector('h2.iii-cloud-h')
  )?.textContent
const path = where
const radio = (label: string) =>
  [...el.querySelectorAll('[role=radio]')].find((r) => r.textContent?.startsWith(label)) as HTMLElement | undefined
const region = (name: string) => el.querySelector(`[role=region][aria-label="${name}"], section[aria-label="${name}"]`)
const route = { at: 'deploy', env: DEV.id } as const

describe('one screen, no step rail', () => {
  it('deploy-what: a path bar and the screen; no rail, no "What goes" step', async () => {
    await board('deploy-what')
    expect(path()).toBe('Home / registry · dev / Check')
    // The project's sidebar stays, with Check as the place.
    expect(place()).toBe('Check')
    expect(text()).not.toMatch(/Check before deploy|What goes to dev\?|Review and deploy|app file/i)
  })

  it('opening it with no check starts nothing: what goes, and Check', async () => {
    const h = await board('deploy-what')
    expect(title()).toBe('Check feat/search-rank for dev')
    expect(text()).toContain("feat/search-rank: 3 commits dev doesn't have, to dev")
    expect(worker(h.calls)).toEqual([])
    expect(btn('Deploy to dev')?.hasAttribute('disabled')).toBe(true)
    await click(btn('Check'))
    expect(lastCall(h.calls)).toEqual({
      id: 'iii-cloud::check',
      payload: {
        expected_environment_id: DEV.id,
        run: true,
        from_page: true,
        manifest: 'api/worker-compose-prod.yaml',
      },
    })
  })

  it('Ready: Deploy, then the same screen follows the deployment', async () => {
    const h = await board('deploy-review', {}, { 'iii-cloud::deploy': { ...running6 } })
    expect(title()).toMatch(PASSED)
    expect(text()).toContain("6 commits dev doesn't have, 2 by your agent")
    // The plan's line opens in place: what it runs.
    await click(
      [...el.querySelectorAll('button.iii-cloud-pipe-step')].find((l) => l.textContent?.includes("iii cloud's plan")),
    )
    expect(el.querySelector('#iii-cloud-cs-detail')?.textContent).toContain('11 workers in 3 groups')
    expect(el.querySelector('input[type=checkbox]')).toBeNull()
    await click(btn('Deploy to dev'))
    // The confirmation says what the deploy does; confirming sends it.
    expect(el.querySelector('[role=dialog]')?.textContent).toContain("6 commits dev doesn't have, 2 by your agent")
    await click([...el.querySelectorAll('[role=dialog] button')].find((b) => b.textContent === 'Deploy'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({ check_id: 'chk-dev' })
  })

  it('a deployment that is not this environment’s is not followed', async () => {
    await board('deploy-follow-running', ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-elsewhere' }))
    expect(text()).toContain('Deployment not found')
    await click(btn('Back to dev'))
    expect(path()).toBe('Home / registry · dev')
  })
})

describe('Change', () => {
  it('opens under the header with the branch, the uncommitted files and the compose file; Cancel closes it', async () => {
    const h = await board('deploy-what', {}, cloudList())
    expect(region('What goes to dev')).toBeNull()
    await click(btn('Change'))
    const panel = region('What goes to dev')
    expect(panel?.textContent).toContain('dev serves d738d2f · deployment #5')
    expect(panel?.textContent).toContain('The check starts from feat/search-rank.')
    // The fixture has three changed entries; the .env is not counted and never advised to be committed.
    expect(panel?.textContent).toContain(
      'The 2 uncommitted changes in your folder stay there: commit them to include them.',
    )
    expect(el.querySelectorAll('[aria-label="Compose files in this folder"] [role=radio]')).toHaveLength(3)
    expect(radio('api/workers-compose.yaml')?.getAttribute('aria-disabled')).toBe('true')
    // The environment is not changed here: it says to open the other one, and that control is on screen.
    expect(panel?.textContent).toContain('to deploy somewhere else, open that environment from the sidebar or Home')
    // A label column, the chosen file framed (not only by its icon), Cancel a link, and the running check goes on.
    expect([...(panel?.querySelectorAll('.iii-cloud-cs-clabel') ?? [])].map((l) => l.textContent)).toEqual([
      'Code',
      'Compose file',
      'Environment',
    ])
    expect(radio('api/worker-compose-prod.yaml')?.hasAttribute('data-selected')).toBe(true)
    expect(radio('api/worker-compose.staging.yaml')?.hasAttribute('data-selected')).toBe(false)
    expect(btn('Cancel')?.className).toContain('iii-cloud-linkbtn')
    expect(btn('Cancel')?.getAttribute('data-variant')).toBeNull()
    expect(text()).toContain('Until you confirm a change, the check that is running goes on.')
    await click(btn('Cancel'))
    expect(region('What goes to dev')).toBeNull()
    expect(worker(h.calls)).toEqual([])
  })

  it('an environment on a test file: the fixture is marked and listed last, the real file is the one recommended', async () => {
    const st = boards['deploy-what'].status
    const p = st.project as NonNullable<Status['project']>
    const fixture = 'apps/iii-api/test/race/worker-compose.yaml'
    const real = 'apps/iii-api/worker-compose.yaml'
    const file = (path: string) => ({ path, choosable: true, suggested_environment: null, issue: null, workers: 2 })
    const h = await mount(
      {
        ...st,
        project: { ...p, environment: { ...p.environment!, manifest: fixture } },
        work_file: null,
        compose_files: [file(fixture), file(real)],
      },
      ctx(route),
    )
    await click(btn('Change'))
    const paths = [...el.querySelectorAll('[aria-label="Compose files in this folder"] [role=radio]')].map(
      (r) => r.textContent,
    )
    expect(paths[0]).toContain(real)
    expect(paths[0]).toContain('Recommended')
    expect(paths[1]).toContain(fixture)
    expect(paths[1]).toContain('Looks like a test file')
    expect(region('What goes to dev')?.textContent).toContain('runs a file that looks like a test file')
    expect(el.querySelector('.iii-cloud-cs-sub')?.textContent).toContain('looks like a test file')
    await click(radio(real))
    await click(btn('Check this instead'))
    expect(worker(h.calls)[1].payload).toMatchObject({ manifest: real })
  })

  it('with the branches the worker lists, Code is a choice: the folder first, then the others', async () => {
    const s = boards['deploy-what'].status
    const p = s.project as NonNullable<Status['project']>
    const ref = (name: string, ahead: number, over: Partial<BranchRef> = {}): BranchRef => ({
      name,
      remote: name.startsWith('origin/'),
      sha: 'c'.repeat(40),
      committed_at: new Date().toISOString(),
      ahead,
      is_env_branch: false,
      ...over,
    })
    const branches = [ref('feat/search-rank', 3), ref('main', 2), ref('origin/fix-billing', 1)]
    const h = await mount({ ...s, project: { ...p, checkout: { ...p.checkout, branches } } }, ctx(route))
    await click(btn('Change'))
    expect(radio('feat/search-rank')?.getAttribute('aria-checked')).toBe('true')
    expect(radio('feat/search-rank')?.textContent).toContain("your folder · 3 commits dev doesn't have")
    expect(radio('main')?.textContent).toContain("2 commits dev doesn't have")
    await click(radio('main'))
    expect(region('What goes to dev')?.textContent).not.toContain('uncommitted change')
    await click(btn('Check this instead'))
    const use = worker(h.calls)[0]
    expect(use.payload).toMatchObject({ from: 'checkout', source: 'main' })
  })

  it('Check this instead: project::use with the pick, then the check with the file; the panel closes', async () => {
    const h = await board('deploy-what')
    await click(btn('Change'))
    await click(radio('api/worker-compose.staging.yaml'))
    await click(btn('Check this instead'))
    const calls = worker(h.calls)
    expect(calls.map((c) => c.id)).toEqual(['iii-cloud::project::use', 'iii-cloud::check'])
    expect(calls[0].payload).toMatchObject({
      environment_id: DEV.id,
      mode: 'worktree',
      from: 'checkout',
    })
    expect(calls[1].payload).toEqual({
      expected_environment_id: DEV.id,
      run: true,
      from_page: true,
      manifest: 'api/worker-compose.staging.yaml',
    })
    expect(region('What goes to dev')).toBeNull()
  })

  it('restarts the check: the agent working in the copy is stopped first', async () => {
    const withAgent: Status = {
      ...boards['deploy-what'].status,
      agent: { ...boards['deploy-follow-running'].status.agent, handoff_id: 'ho-1', state: 'working' } as never,
    }
    const h = await mount(withAgent, ctx(route), { 'iii-cloud::handoff::stop': {} })
    await click(btn('Change'))
    await click(btn('Check this instead'))
    expect(worker(h.calls).map((c) => c.id)).toEqual([
      'iii-cloud::handoff::stop',
      'iii-cloud::project::use',
      'iii-cloud::check',
    ])
    expect(worker(h.calls)[0].payload).toEqual({ id: 'ho-1' })
  })

  it('Projects goes to the projects', async () => {
    await board('deploy-what')
    await click(btn('Change'))
    await click(btn('Home'))
    expect(path()).toBe('Projects')
  })
})

describe('the canvas: Change and the deployment', () => {
  it('one uncommitted change reads in the singular', async () => {
    const s = boards['deploy-what'].status
    const p = s.project as NonNullable<Status['project']>
    await mount({ ...s, project: { ...p, checkout: { ...p.checkout, changed_files: ['a.ts'] } } }, ctx(route))
    await click(btn('Change'))
    expect(region('What goes to dev')?.textContent).toContain(
      'The 1 uncommitted change in your folder stays there: commit it to include it.',
    )
  })

  it("failed: the failed deployment's own page, where it stopped as lines, the failed one open with the log link at its foot", async () => {
    await board('deploy-follow-failed')
    const marks = [...el.querySelectorAll('.iii-cloud-cs-cline .iii-cloud-mark')].map((m) =>
      m.getAttribute('data-mark'),
    )
    expect(marks).toEqual(['ok', 'ok', 'ok', 'bad', 'wait'])
    const open = region('Workers, open')
    expect(
      [...(open?.querySelectorAll('a') ?? [])].map((a) => a.textContent?.replace(' (opens in a new tab)', '')),
    ).toContain('Full log in iii cloud')
    const lines = [...el.querySelectorAll('.iii-cloud-cs-cline')]
    expect(lines.at(-1)?.textContent).toContain('not run')
    // One primary on the view.
    expect(el.querySelectorAll('button[data-variant=primary]')).toHaveLength(1)
  })

  it('a phone: the check place has one title row, its own (board Ov9)', async () => {
    ui.narrow = true
    await board('deploy-what')
    expect([...el.querySelectorAll('h2')].map((h) => h.textContent)).toContain('Check')
    expect(el.querySelector('.iii-cloud-placehead')).toBeNull()
  })
})

describe('Deploying, as the canvas has it (Next1 at 150 s)', () => {
  // The fixture starts #6 150 s before it loads: the clock stands there (only Date, timers run).
  beforeEach(() => void vi.useFakeTimers({ toFake: ['Date'], now: NOW }))
  afterEach(() => void vi.useRealTimers())
  const steps = () => [...el.querySelectorAll('.iii-cloud-nx-steps li')].map((c) => c.textContent)
  const group = (name: string) =>
    [...el.querySelectorAll('.iii-cloud-nx-group')].find((g) =>
      g.querySelector('.iii-cloud-nx-gname')?.textContent?.startsWith(name),
    ) as HTMLElement
  const toggle = (name: string) => click(group(name).querySelector('button[aria-expanded]'))
  const chips = (name: string) =>
    [...group(name).querySelectorAll('.iii-cloud-nx-chip')].map(
      (c) => `${c.textContent}:${c.getAttribute('data-state')}`,
    )
  const workerLogs = `${apiPath('/logs', DEV.id)}?worker=billing&deployment_id=dep-6`
  // The board's cloud answers, and these.
  const answers = (more: Record<string, unknown>) => cloudAnswers({ ...boards['next-deploying'].cloud, ...more })
  const logs = (h: { calls: Call[] }) =>
    h.calls.filter((c) => c.id === 'iii-cloud::api' && String(c.payload?.path).endsWith('/logs'))

  it('the hero says what, when and for how long; the status card the stages with "usually"', async () => {
    await board('next-deploying')
    expect(title()).toBe('Deploying 9c04e7f to dev')
    expect(el.querySelector('.iii-cloud-nx-meta')?.textContent).toMatch(
      /^#6 · you, from this machine · started \d\d:\d\d · 2 min 30 s so far$/,
    )
    expect(text()).not.toContain('No estimate yet')
    expect(el.querySelector('.iii-cloud-nx-eta')).toBeNull()
    const card = region('Where the deploy is')?.textContent
    expect(card).toContain('Starting the workers: 4 of 11 up')
    expect(card).toContain("7 workers in 3 groups aren't up yet.")
    expect(card).toMatch(/dev keeps serving #5 until #6 is live\. About 1 min left, live around \d\d:\d\d\./)
    expect(card).toContain("You can leave this screen: this page tells you when it's done.")
    expect(steps()).toEqual([
      expect.stringMatching(/^Plan3 susually 3 s$/),
      expect.stringMatching(/^Build2 min 10 susually 1 min 58 s$/),
      expect.stringMatching(/^Database and secrets6 susually 5 s$/),
      expect.stringMatching(/^Workers11 s so far4 of 11 up$/),
      expect.stringMatching(/^Addressnextusually 11 s$/),
    ])
    // No to-scale bar any more.
    expect(el.querySelector('.iii-cloud-sbar, .iii-cloud-nx-axis')).toBeNull()
    // The stage going on is filled by what it usually takes: 4 of 11 workers up.
    expect(el.querySelectorAll('.iii-cloud-nx-steps .iii-cloud-nx-bar > span')[3].getAttribute('style')).toContain(
      'width: 36%',
    )
  })

  it('workers: a row per machine group; its disclosure splits the workers into not up yet and up', async () => {
    await board('next-deploying')
    expect(region('Workers')?.textContent).toContain('4 of 11 up')
    expect(region('Workers')?.textContent).toContain('2 machines')
    // Closed to begin with: nothing in trouble.
    expect(el.querySelectorAll('.iii-cloud-nx-chip')).toHaveLength(0)
    const open = group('api').querySelector('button[aria-expanded]') as HTMLElement
    expect(open.getAttribute('aria-expanded')).toBe('false')
    expect(open.getAttribute('aria-label')).toBe('Show the 4 workers of api')
    await toggle('api')
    expect(open.getAttribute('aria-expanded')).toBe('true')
    expect(open.getAttribute('aria-label')).toBe('Hide the workers of api')
    expect(chips('api')).toEqual(['billing:starting', 'http:up', 'registry:up', 'auth:up'])
    const panel = group('api').textContent
    expect(panel).toContain('Not up yet · 1')
    expect(panel).toContain('Up · 3')
    expect(panel).toContain('Pick a worker to see only its lines below.')
    await toggle('search')
    expect(chips('search')).toEqual(['search:waiting', 'indexer:waiting', 'ranker:waiting'])
    expect(group('search').textContent).not.toContain('Up ·')
    await toggle('api')
    expect(chips('api')).toEqual([])
  })

  it('a group that is all up opens too, with every worker under Up', async () => {
    await board('deploy-follow-live')
    expect(group('app').textContent).toContain('All up')
    await toggle('app')
    expect(group('app').textContent).toContain('Up · 11')
    expect(group('app').textContent).not.toContain('Not up yet')
    expect(chips('app')).toHaveLength(11)
  })

  it('picking a worker reads its lines of this deployment from iii cloud; the × shows every worker again', async () => {
    const lines = [
      { time: '2026-01-01T10:00:02Z', worker: 'billing', message: 'second line', level: 'info' },
      { time: '2026-01-01T10:00:01Z', worker: 'billing', message: 'first line', level: 'info' },
    ]
    const h = await board('next-deploying', {}, answers({ [workerLogs]: { lines } }))
    expect(logs(h)).toHaveLength(0)
    await toggle('api')
    await click(btn('billing'))
    await flush()
    expect(logs(h).at(-1)?.payload).toMatchObject({ query: { worker: 'billing', deployment_id: 'dep-6' } })
    expect(btn('billing')?.getAttribute('aria-pressed')).toBe('true')
    const rows = () =>
      [...el.querySelectorAll('.iii-cloud-nx-lines > div')].map((r) =>
        [...r.children].map((c) => c.textContent).slice(1),
      )
    expect(rows()).toEqual([
      ['billing', 'first line'],
      ['billing', 'second line'],
    ])
    expect(el.querySelector('.iii-cloud-nx-pill')?.textContent).toBe('billing')
    await click(btn("Show every worker's lines"))
    expect(el.querySelector('.iii-cloud-nx-pill')).toBeNull()
    expect(rows()[0]).toEqual(['build', 'building 3 images'])
    await click(btn('billing'))
    await click(btn('billing'))
    expect(el.querySelector('.iii-cloud-nx-pill')).toBeNull()
  })

  it('a picked worker with no lines says so, and a failed read says why', async () => {
    await board('next-deploying')
    await toggle('api')
    await click(btn('billing'))
    await flush()
    // The fake cloud answers 404 for a path it was not given.
    expect(region('Latest lines')?.textContent).toContain("iii cloud can't find that")
    await board('next-deploying', {}, answers({ [workerLogs]: { lines: [] } }))
    await toggle('api')
    await click(btn('billing'))
    await flush()
    expect(region('Latest lines')?.textContent).toContain('No lines from billing in #6 yet.')
  })

  it("Open {worker}'s lines in Logs routes with the worker; unpicked, it is Open in Logs", async () => {
    await board('next-deploying')
    expect(btn('Open in Logs')).toBeTruthy()
    await toggle('api')
    await click(btn('billing'))
    await click(btn("Open billing's lines in Logs"))
    expect(path()).toContain('Logs')
    expect(el.textContent).toContain('billing')
  })

  it('a worker that keeps restarting: the warning, its group open, its lines picked', async () => {
    const b = boards['next-deploying']
    const sick = {
      ...(b.cloud[apiPath('/health', DEV.id)] as { workers: object[] }),
    }
    sick.workers = (sick.workers as { worker: string; restarts: number; crashloop: boolean }[]).map((w) =>
      w.worker === 'billing' ? { ...w, restarts: 4, crashloop: true } : w,
    )
    const h = await mount(b.status, ctx(b.context), {
      ...cloudAnswers({
        ...b.cloud,
        [apiPath('/health', DEV.id)]: sick,
        [workerLogs]: {
          lines: [{ time: '2026-01-01T10:00:01Z', worker: 'billing', message: 'panic: no config', level: 'error' }],
        },
      }),
    })
    const card = region('Where the deploy is')?.textContent
    expect(card).toContain('billing exits as it starts: restarted 4 times so far')
    expect(card).toContain(
      'The other 4 workers are up. The deploy waits for billing and fails if it never registers; dev keeps serving #5 either way. Its lines below say why it stops.',
    )
    expect(group('api').textContent).toContain('billing · exits as it starts · restarted 4 times')
    expect(btn('billing')?.getAttribute('aria-pressed')).toBe('true')
    expect(logs(h).at(-1)?.payload).toMatchObject({ query: { worker: 'billing' } })
    expect(region('Latest lines')?.textContent).toContain('panic: no config')
    // Clearing sticks: it is not picked for them again.
    await click(btn("Show every worker's lines"))
    expect(el.querySelector('.iii-cloud-nx-pill')).toBeNull()
    await click(btn('Its lines'))
    expect(el.querySelector('.iii-cloud-nx-pill')?.textContent).toBe('billing')
  })

  it('before the Workers stage starts, every worker waits, whatever the old deployment reports', async () => {
    const b = boards['next-deploying']
    const stages = b.status.deploys[0].stages.map((s) =>
      s.name === 'workers' ? { ...s, status: 'pending', started_at: null } : s,
    )
    await mount({ ...b.status, deploys: [{ ...b.status.deploys[0], stages }, serving5] }, ctx(b.context), {
      ...cloudAnswers(b.cloud),
    })
    await toggle('api')
    await toggle('search')
    await toggle('jobs')
    const waiting = [...el.querySelectorAll('.iii-cloud-nx-chip')].map((c) => c.getAttribute('data-state'))
    expect(waiting).toHaveLength(11)
    expect(new Set(waiting)).toEqual(new Set(['waiting']))
    expect(region('Where the deploy is')?.textContent).not.toContain('Starting the workers')
  })

  it('the stages that have not started yet are listed too, as next', async () => {
    const b = boards['next-deploying']
    const stages = b.status.deploys[0].stages.filter((s) => s.name !== 'workers' && s.name !== 'routes_tls')
    await mount({ ...b.status, deploys: [{ ...b.status.deploys[0], stages }, serving5] }, ctx(b.context), {
      ...cloudAnswers(b.cloud),
    })
    expect(steps().find((s) => s?.startsWith('Workers'))).toContain('next')
    expect(steps().find((s) => s?.startsWith('Address'))).toContain('next')
  })

  it("what keeps serving comes from iii cloud's list when this machine never recorded it", async () => {
    const b = boards['next-deploying']
    await mount({ ...b.status, deploys: [b.status.deploys[0]] }, ctx(b.context), { ...cloudAnswers(b.cloud) })
    expect(region('Where the deploy is')?.textContent).toContain('dev keeps serving #5 until #6 is live.')
  })

  it("what keeps serving is the list's current one, not the newest that went live (#65 replaced, #56 current)", async () => {
    const b = boards['next-deploying']
    const deployments = devDeployments.deployments.map((x) =>
      x.number === 5
        ? { ...x, status: 'replaced' as const, current: false }
        : x.number === 3
          ? { ...x, current: true }
          : x,
    )
    await mount({ ...b.status, deploys: [b.status.deploys[0]] }, ctx(b.context), {
      ...cloudAnswers({ ...b.cloud, [apiPath('/deployments', DEV.id)]: { deployments } }),
    })
    expect(region('Where the deploy is')?.textContent).toContain('dev keeps serving #3 until #6 is live.')
  })

  it('with no deploy that went live before, there is no estimate and no "No estimate yet"', async () => {
    const b = boards['next-deploying']
    await mount(b.status, ctx(b.context), {
      ...cloudAnswers({ ...b.cloud, [apiPath('/deployments', DEV.id)]: { deployments: [] } }),
    })
    expect(text()).not.toContain('No estimate yet')
    expect(text()).not.toMatch(/left|live around/)
    expect(region('Where the deploy is')?.textContent).toContain('Starting the workers: 4 of 11 up')
    expect(steps().join()).not.toContain('usually')
  })

  it('the log tail: the last eight lines, oldest first, with a clock and where each came from', async () => {
    await board('next-deploying')
    const rows = [...el.querySelectorAll('.iii-cloud-nx-lines > div')].map((r) =>
      [...r.children].map((c) => c.textContent),
    )
    expect(rows).toHaveLength(8)
    expect(rows[0].slice(1)).toEqual(['build', 'building 3 images'])
    expect(rows[7].slice(1)).toEqual(['auth', 'registered 4 functions'])
    expect(rows[7][0]).toMatch(/^\d\d:\d\d:\d\d$/)
    expect(byText('a', 'Full log in iii cloud')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/registry/dev/deployments/6',
    )
  })
})

describe('the deployment', () => {
  it('running: the hero, the stages in five columns, the live log from the cloud, and dev keeps serving #5', async () => {
    await board('deploy-follow-running')
    expect(title()).toBe('Deploying 9c04e7f to dev')
    expect(text()).toMatch(/#6 · you, from this machine · started \d\d:\d\d · \d+ min( \d+ s)? so far/)
    // Five stages in the canvas's words; config, secrets and the release command are one of them.
    const cols = [...(region('Where the deploy is')?.querySelectorAll('.iii-cloud-nx-steps li') ?? [])]
    expect(cols.map((c) => c.querySelector('.iii-cloud-nx-lname')?.textContent)).toEqual([
      'Plan',
      'Build',
      'Database and secrets',
      'Workers',
      'Address',
    ])
    expect(cols[4].textContent).toContain('next')
    expect(text()).not.toMatch(/Validation|Config and secrets|Routes and healthcheck/)
    expect(text()).toContain('applying migration 0008_trgm.sql · done')
    expect(text()).toContain('dev keeps serving #5 until #6 is live.')
    expect(text()).toContain('You can leave this screen')
    expect(btn('Go to dev')).toBeNull()
  })

  it('running from this machine: Cancel the deployment asks first, then posts the cancel to iii cloud', async () => {
    const h = await board('deploy-follow-running', {}, { 'iii-cloud::api::write': { status: 202, body: {} } })
    const writes = () => h.calls.filter((c) => c.id === 'iii-cloud::api::write')
    expect(btn('Cancel the deployment')?.closest('.iii-cloud-nx-hero')).toBeTruthy()
    await click(btn('Cancel the deployment'))
    expect(writes()).toEqual([])
    expect(text()).toContain('Cancel deployment #6?')
    await click(btn('Keep deploying'))
    expect(writes()).toEqual([])
    await click(btn('Cancel the deployment'))
    await click(btn('Cancel deployment #6'))
    await flush()
    expect(writes()).toHaveLength(1)
    expect(writes()[0].payload).toMatchObject({
      method: 'POST',
      path: expect.stringContaining('/deployments/dep-6/cancel'),
    })
  })

  it('live: dev is serving it, took how long, the address with Open and Copy', async () => {
    await board('deploy-follow-live')
    expect(title()).toBe('dev is serving 9c04e7f')
    expect(el.querySelector('.iii-cloud-nx-meta')?.textContent).toMatch(
      /^#6 · you, from this machine · started \d\d:\d\d · live at \d\d:\d\d · took 4 min/,
    )
    expect(region('Where the deploy is')?.textContent).toContain('#6 is live: all 11 workers are up')
    expect(region('Where the deploy is')?.textContent).toMatch(
      /dev moved from #5 to #6 at \d\d:\d\d\. If something's off, roll back to #5 in iii cloud \(opens in a new tab\)\./,
    )
    expect(text()).not.toContain('You can leave this screen')
    const address = region('After the deploy')
    // The address is the card's first line, in mono; Open is a link to it.
    expect(address?.querySelector('.iii-cloud-cs-addr')?.textContent).toBe('https://registry-2-dev.iii.cloud')
    expect(address?.querySelector('a')?.getAttribute('href')).toBe('https://registry-2-dev.iii.cloud')
    expect(address?.textContent).toContain('Copy')
    expect(byText('a', 'roll back to #5 in iii cloud')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/registry/dev/deployments/5',
    )
    // The stages say Deployments, never Deploys.
    expect(text()).not.toMatch(/\bDeploys?\b(?! \w{7} to)/)
    // The person is in dev already: no button to go there (D-193).
    expect(btn('Go to dev')).toBeNull()
  })

  it('live: one worker is "its worker", and what was read before it went live is not said beside it (D-193)', async () => {
    const b = boards['deploy-follow-live']
    const read = (over: object) =>
      cloudAnswers({
        ...b.cloud,
        [apiPath('/machines', DEV.id)]: {
          ...(b.cloud[apiPath('/machines', DEV.id)] as object),
          groups: [{ name: 'app', workers: ['web'], replicas: { min: 1, max: 1, current: 1 } }],
        },
        [apiPath('/health', DEV.id)]: {
          ...(b.cloud[apiPath('/health', DEV.id)] as object),
          workers: [{ group: 'app', worker: 'web', ready: false, restarts: 0, crashloop: false, ...over }],
        },
      })
    await mount(b.status, ctx(b.context), read({}))
    await flush()
    expect(region('Where the deploy is')?.textContent).toContain('#6 is live: its worker is up')
    expect(text()).toContain('1 of 1 up')
    expect(text()).not.toContain('0 of 1 up')
    // One that restarts since then is not up, and the headline does not say it is.
    await mount(b.status, ctx(b.context, 2), read({ restarts: 3, crashloop: true }))
    await flush()
    expect(region('Where the deploy is')?.textContent).toContain('#6 is live')
    expect(text()).not.toContain('its worker is up')
    expect(text()).toContain('0 of 1 up')
  })

  it('failed on the cloud: the cause in one sentence, the explanation, the log lines, the way out', async () => {
    await board('deploy-follow-failed', {}, cloudList())
    expect(title()).toBe('The search worker ran out of memory while starting')
    // The record's path names it; what serves comes from iii cloud's list.
    expect(path()).toBe('Home / registry · dev / #6')
    expect(text()).toContain('dev still serves #5. Nothing changed for your users.')
    const cause = region('Workers, open')
    expect(cause?.textContent).toContain('Machines in the jobs group on dev have 512 MB')
    expect(cause?.textContent).toContain('search: heap 498 MB / 512 MB')
    const log = [...(cause?.querySelectorAll('a') ?? [])].find((a) =>
      a.textContent?.startsWith('Full log in iii cloud'),
    )
    expect(log?.getAttribute('href')).toBe('https://cloud.iii.dev/iii/registry/dev/deployments/6')
    expect(btn('Fix with your agent')).toBeTruthy()
  })

  it("what serves is iii cloud's list: unread, no line says either way; the worker's latest records never decide it", async () => {
    // The worker's records hold no ready deployment of dev (only its latest ones): before the list, no claim.
    const failed = boards['deploy-follow-failed'].status
    const latest = { ...failed, deploys: failed.deploys.filter((d) => d.outcome !== 'ready') } as Status
    await mount(latest, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }), {})
    expect(text()).not.toContain('Nothing was live')
    expect(text()).not.toContain('still serves')
    // The list read: #5 serves, though the worker's records don't have it.
    await mount(latest, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }), cloudList())
    expect(text()).toContain('dev still serves #5. Nothing changed for your users.')
  })

  it('a build names the worker it built, also on a record stored with the plain title', () => {
    const d = {
      ...live6,
      outcome: 'failed' as const,
      failure: { code: 'BUILD_FAILED', title: 'The build failed', worker: 'rbac-auth', hint: null, log_tail: [] },
    } as unknown as Deploy
    expect(failureTitle(d)).toBe('The build of rbac-auth failed')
  })

  it('Fix with your agent hands the failure to the agent, and the screen stays on the failed deployment', async () => {
    const h = await board(
      'deploy-follow-failed',
      {},
      { 'iii-cloud::handoff': { id: 'ho-5', marker: '[iii-cloud handoff ho-5]', delivered: false } },
    )
    await click(btn('Fix with your agent'))
    await flush()
    const handoff = h.calls.find((c) => c.id === 'iii-cloud::handoff')
    expect(handoff?.payload).toMatchObject({ kind: 'deploy_fix', deployment_id: 'dep-6' })
    expect(title()).toBe('The search worker ran out of memory while starting')
    expect(region('Problems')).toBeNull()
  })

  it('a deploy-fix hand-off whose chat never started says so once, and Hand off again sends the same deploy-fix', async () => {
    const failed = boards['deploy-follow-failed'].status
    const dead = {
      ...failed,
      agent: {
        handoff_id: 'ho-5',
        session_id: null,
        state: 'stopped',
        kind: 'deploy_fix',
        started_at: new Date().toISOString(),
        last_activity_at: new Date().toISOString(),
        steps: 0,
        current: null,
        question: null,
        note: "The chat didn't start. Hand it off again from the page.",
      },
    } as unknown as Status
    const h = await mount(dead, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }), {
      'iii-cloud::handoff': { id: 'ho-6', marker: '[iii-cloud handoff ho-6]', delivered: false },
    })
    expect(text().split("The chat didn't start").length - 1).toBe(1)
    await click(btn('Hand off again'))
    await flush()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-6',
    })
  })

  it('Hand off again of the whole way keeps the mode the person chose', async () => {
    const failed = boards['deploy-follow-failed'].status
    const dead = {
      ...failed,
      handoff_brief: { kind: 'auto', auto: { mode: 'test', may_deploy: true, may_fill: true } },
      agent: {
        handoff_id: 'ho-5',
        session_id: null,
        state: 'stopped',
        kind: 'auto',
        started_at: new Date().toISOString(),
        last_activity_at: new Date().toISOString(),
        steps: 0,
        current: null,
        question: null,
        note: "The chat didn't start. Hand it off again from the page.",
      },
    } as unknown as Status
    const h = await mount(dead, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }), {
      'iii-cloud::handoff': { id: 'ho-6', marker: '[iii-cloud handoff ho-6]', delivered: false },
    })
    await click(btn('Hand off again'))
    await flush()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({ kind: 'auto', mode: 'test' })
  })

  it('a ready check has no "The chat didn\'t start" notice', async () => {
    const stopped = boards['state-stopped'].status
    const s = {
      ...stopped,
      check: { ...stopped.check!, ready: true, problems: [] },
      agent: { ...stopped.agent!, state: 'stopped', note: "The chat didn't start. Hand it off again from the page." },
    } as Status
    await mount(s, ctx({ at: 'deploy', env: DEV.id }))
    expect(text()).not.toContain("The chat didn't start")
  })

  it("an agent's proposal to cancel a deployment that has failed since says there is nothing to cancel", async () => {
    const failed = boards['deploy-follow-failed'].status
    await mount(failed, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6', cancel: true }))
    expect(text()).toContain('#6 is not running any more, so there is nothing to cancel')
    expect(title()).toBe('The search worker ran out of memory while starting')
  })

  it('arriving at a failed deployment the agent is fixing shows that deployment, with the agent on top, not an older check', async () => {
    const failed = boards['deploy-follow-failed'].status
    const fixing = {
      ...failed,
      agent: {
        handoff_id: 'ho-5',
        session_id: 'sess-5',
        state: 'working',
        kind: 'deploy_fix',
        started_at: new Date().toISOString(),
        last_activity_at: new Date().toISOString(),
        steps: 2,
        current: 'Reading the log',
        question: null,
      },
    } as Status
    windowOpen('ho-5')
    await mount(fixing, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }))
    // Its bar says what it does, over the failure it works on; the check comes when its fix is checked.
    expect(title()).toBe('The search worker ran out of memory while starting')
    expect(region('Your agent')?.textContent).toContain('Working')
    expect(region('Your agent')?.textContent).toContain('Reading the log')
    expect(text()).toContain('Next: its fix is checked, then you confirm the deploy.')
    expect(region('Problems')).toBeNull()
    expect(btn('Fix with your agent')).toBeNull()
    expect(btn('Stop')).toBeTruthy()
  })

  it("once the agent's fix is checked, the line says when and leads to that check", async () => {
    const failed = boards['deploy-follow-failed'].status
    const d6 = failed.deploys.find((d) => d.id === 'dep-6')!
    const after = new Date(Date.parse(d6.created_at) + 60_000).toISOString()
    const fixing = {
      ...failed,
      agent: {
        handoff_id: 'ho-5',
        session_id: 'sess-5',
        state: 'waiting_for_you',
        kind: 'deploy_fix',
        started_at: d6.created_at,
        last_activity_at: after,
        steps: 4,
        current: null,
        question: 'Push the fix?',
        question_source: 'agent',
      },
      check: failed.check
        ? { ...failed.check, environment_id: DEV.id, commit: 'f'.repeat(40), checked_at: after }
        : null,
    } as Status
    if (!fixing.check) return expect.fail('the board has a check')
    await mount(fixing, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }))
    expect(text()).toContain(`Its fix fffffff was checked at`)
    expect(text()).not.toContain('Next: its fix is checked')
    await click(btn('See the check'))
    expect(path()).toBe('Home / registry · dev / Check')
  })

  it('with no agent running, a check of another commit after the failure is still its fix: the line leads to it', async () => {
    const failed = boards['deploy-follow-failed'].status
    const d6 = failed.deploys.find((d) => d.id === 'dep-6')!
    const after = new Date(Date.parse(d6.created_at) + 60_000).toISOString()
    const st = {
      ...failed,
      agent: null,
      check: failed.check
        ? { ...failed.check, environment_id: DEV.id, commit: 'f'.repeat(40), checked_at: after }
        : null,
    } as Status
    await mount(st, ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }))
    expect(text()).toContain('Its fix fffffff was checked at')
    expect(btn('Fix with your agent')).not.toBeNull()
    await click(btn('See the check'))
    expect(path()).toBe('Home / registry · dev / Check')
  })

  it('a deployment iii cloud holds: Confirm deploy, with {check_id, deployment_id}', async () => {
    const held = {
      ...live6,
      status: 'needs_action' as const,
      outcome: 'running' as const,
      finished_at: null,
    }
    const h = await mount(
      { ...boards['deploy-review'].status, deploys: [held, serving5] },
      ctx({ at: 'deploy', env: DEV.id, deploy: 'dep-6' }),
      { 'iii-cloud::deploy': {} },
    )
    expect(title()).toBe('Deployment #6 needs your action')
    expect(text()).toContain('iii cloud holds this deployment until you approve')
    // Confirm is the one primary, with Cancel and the console link beside it.
    expect(el.querySelector('.iii-cloud-cs-stop .iii-cloud-cs-decide')).toBeTruthy()
    expect([...el.querySelectorAll('button[data-variant=primary]')].map((b) => b.textContent)).toEqual([
      'Confirm deploy',
    ])
    expect(btn('Cancel deployment #6')).toBeTruthy()
    expect(
      [...el.querySelectorAll('a')].map((a) => [
        a.textContent?.replace(' (opens in a new tab)', ''),
        a.getAttribute('href'),
      ]),
    ).toContainEqual(['Open it in iii cloud', held.console_url])
    await click(btn('Confirm deploy'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({
      check_id: 'chk-dev',
      deployment_id: 'dep-6',
    })
  })
})

describe('a deployment iii cloud holds says why and what to do next', () => {
  const heldBase = { ...live6, status: 'needs_action' as const, outcome: 'running' as const, finished_at: null }
  const sha = (d: { commit: { sha: string } }) => d.commit.sha.slice(0, 7)
  const blocked = {
    ...heldBase,
    check_id: null,
    approved_by_worker: false,
    checked_ready: false,
    from_console: false,
    stages: [{ name: 'validation', status: 'failed', detail: null, started_at: null, finished_at: null }],
    error: {
      code: 'LOCK_MISSING',
      stage: 'validation',
      worker: null,
      action: null,
      hint: 'The plan has 3 blocking issues: LOCK_MISSING, INVALID_COMPOSE_FILE. Resolve them on the plan, or push a fix and re-scan.',
    },
  }
  const at = ctx({ ...route, deploy: 'dep-6' })
  const status = (d: object) => ({ ...boards['deploy-review'].status, agent: null, deploys: [d, serving5] }) as Status
  const links = () =>
    [...el.querySelectorAll('a')].map((a) => [
      a.textContent?.replace(' (opens in a new tab)', ''),
      a.getAttribute('href'),
    ])
  const primaries = () => [...el.querySelectorAll('button[data-variant=primary]')].map((b) => b.textContent)

  it('what its plan blocks is fixed in one press, as a failed one: the worker starts the chat, with no draft (D-90)', async () => {
    const h = await mount(status(blocked), at, {
      ...cloudList(),
      'iii-cloud::handoff': {
        id: 'ho-5',
        marker: '[m]',
        delivered: true,
        session_id: 's-5',
        reused: false,
        asks: false,
      },
    })
    const chat = { openDraft: vi.fn(), openConversation: vi.fn() }
    Object.assign(h.host.chat as object, chat)
    expect(btn('Fix with your agent')?.parentElement?.textContent).toContain(PRESS.other)
    await click(btn('Fix with your agent'))
    await flush()
    const p = boards['deploy-review'].status.project
    expect(h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)).toEqual([
      {
        kind: 'deploy_fix',
        deployment_id: 'dep-6',
        text: `iii cloud's plan blocks ${sha(blocked)} on registry · dev. Fix it.`,
        pressed: true,
        target: { path: p?.path, cloud_project_id: p?.cloud_project?.id, environment_id: DEV.id },
      },
    ])
    expect(chat.openConversation).toHaveBeenCalledWith('s-5')
    expect(chat.openDraft).not.toHaveBeenCalled()
    // It stays on the deployment: that is where the agent's bar is.
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe("Deployment #6 can't start as it is")
  })

  it('what its plan blocks can be fixed while the message of "Do it for me" is not sent: nobody is on it (D-119)', async () => {
    await mount(withUnsentAuto(status(blocked), DEV.id), at, cloudList())
    expect(btn('Your agent is on it')).toBeNull()
    expect(btn('Fix with your agent')?.parentElement?.textContent).toContain(PRESS.other)
  })

  it('the button of what its plan blocks names the pull request when the environment is production', async () => {
    await mount(withProduction(status(blocked), DEV.id, true), at, cloudList())
    expect(btn('Fix with your agent')?.parentElement?.textContent).toContain(PRESS.production)
  })

  it("1. a plan with blocking problems: can't start, fix or check, no Confirm, cancel with the confirm", async () => {
    const h = await mount(status(blocked), at, {
      ...cloudList(),
      'iii-cloud::handoff': { id: 'ho-5', marker: '[iii-cloud handoff ho-5]', delivered: false },
      'iii-cloud::api::write': { status: 202, body: {} },
      'iii-cloud::check': {},
    })
    // The class the phone's wrap rules target.
    expect(el.querySelector('.iii-cloud-cs-stop .iii-cloud-cs-acts')).toBeTruthy()
    expect(el.querySelector('.iii-cloud-cs-stop')).toBeTruthy()
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe("Deployment #6 can't start as it is")
    const t = text()
    expect(t).toContain(`iii cloud's plan blocks ${sha(blocked)}`)
    expect(t).toContain('Lock missing; Invalid compose file.')
    expect(t).toContain(
      'A deployment like this is never started: it waits until you cancel it or a fixed commit replaces it.',
    )
    expect(btn('Confirm deploy')).toBeNull()
    expect(primaries()).toEqual(['Fix with your agent'])
    // It never started: no stage row says "started", and iii cloud's raw sentence is not repeated.
    expect(region('Deployment stages')).toBeNull()
    expect(t).not.toContain('The plan has 3 blocking issues')
    expect(links()).toContainEqual(['Open it in iii cloud', blocked.console_url])
    await click(btn('Cancel deployment #6'))
    expect(text()).toContain('dev keeps serving #5.')
    await click([...el.querySelectorAll('button')].filter((b) => b.textContent === 'Cancel deployment #6').at(-1))
    await flush()
    expect(h.calls.find((c) => c.id === 'iii-cloud::api::write')?.payload).toMatchObject({
      method: 'POST',
      path: expect.stringContaining('/deployments/dep-6/cancel'),
    })
    await click(btn('Fix with your agent'))
    await flush()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-6',
    })
  })

  it('the plan-held page has one agent button, and the window while the agent works', async () => {
    await mount(status(blocked), at, cloudList())
    const agentButtons = () =>
      [...el.querySelectorAll('.iii-cloud-cs-acts button')]
        .map((b) => b.textContent)
        .filter((t) => /agent|Do it for me/.test(t ?? ''))
    expect(agentButtons()).toEqual(['Fix with your agent'])
    expect(region('Your agent')).toBeNull()
    windowOpen('ho-1')
    await mount({ ...status(blocked), agent: { ...agent('working'), kind: 'deploy_fix' } } as Status, at, cloudList())
    expect(agentButtons()).toEqual(['Your agent is on it'])
    // The window, open (not the pill), is the one place that says the agent works: no bar repeats it.
    expect(region('Your agent')?.classList.contains('iii-cloud-mini')).toBe(true)
    expect(el.querySelectorAll('[aria-label="Your agent"]')).toHaveLength(1)
    // Minimized, it stays a pill until "Your agent is on it" opens it again.
    await click(btn('Minimize'))
    expect(region('Your agent')).toBeNull()
    await click(btn('Your agent is on it'))
    expect(region('Your agent')).toBeTruthy()
  })

  it('the plan-held page says the next action once the agent is done, not "Fix with your agent"', async () => {
    await mount({ ...status(blocked), agent: { ...agent('done'), kind: 'deploy_fix' } } as Status, at, cloudList())
    const labels = [...el.querySelectorAll('.iii-cloud-cs-acts button')].map((b) => b.textContent)
    expect(labels).toContain('Open the check')
    expect(labels).not.toContain('Fix with your agent')
  })

  it('D: the plan-held page is a place: one card, one row of actions, no "started" row, the crumb says the deployment', async () => {
    await mount(status(blocked), at, cloudList())
    expect(el.querySelector('.iii-cloud-body.iii-cloud-place')).toBeTruthy()
    expect(el.querySelectorAll('.iii-cloud-cs-stop')).toHaveLength(1)
    const row = el.querySelector('.iii-cloud-cs-stop .iii-cloud-cs-acts')
    expect(
      [...(row?.querySelectorAll('button, a') ?? [])].map((b) => b.textContent?.replace(' (opens in a new tab)', '')),
    ).toEqual(['Fix with your agent', 'Check dev here', 'Cancel deployment #6', 'Open it in iii cloud'])
    expect(text()).not.toMatch(/of [0-9a-f]{7} started/)
    expect(
      pathOf({ at: 'deploy', env: blocked.environment_id, deploy: blocked.id }, status(blocked)).at(-1)?.label,
    ).toBe('Deployment #6')
  })

  it('1b. checking here leaves the held deployment for the check, so the check shows while it runs', async () => {
    const h = await mount(status(blocked), at, { 'iii-cloud::check': {} })
    await click(btn('Check dev here'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({
      run: true,
      manifest: 'api/worker-compose-prod.yaml',
    })
    expect(title()).not.toContain('Deployment #6')
  })

  it('3b. started here, its check no longer the newest: a passed check of the same commit confirms it again', async () => {
    const mine = { ...heldBase, check_id: 'chk-older', approved_by_worker: true }
    await mount(status(mine), at, { 'iii-cloud::deploy': {} })
    expect(title()).toBe('Deployment #6 needs your action')
    expect(btn('Confirm deploy')).toBeTruthy()
  })

  it('3c. started here but its commit is not the passed check: it says no check matches any more, never "not started from this page"', async () => {
    const mine = { ...heldBase, check_id: 'chk-older', commit: { sha: 'b'.repeat(40), message: null } }
    await mount(status(mine), at, { 'iii-cloud::check': {} })
    expect(btn('Confirm deploy')).toBeNull()
    expect(text()).toContain('No passed check of bbbbbbb matches deployment #6 any more.')
    expect(text()).not.toContain('not started from this page')
  })

  it("the cancel dialog says what iii cloud's list serves, not what the worker remembers", async () => {
    const other = { ...heldBase, check_id: null, from_console: false, commit: { sha: 'a'.repeat(40), message: null } }
    const never = {
      id: 'dep-never-seen',
      number: 9,
      environment_id: DEV.id,
      type: 'push',
      status: 'ready',
      current: true,
      commit: { sha: 'c'.repeat(40) },
      triggered_by: { user_id: null, api_key_id: null },
      created_at: heldBase.created_at,
      finished_at: null,
    }
    await mount(status(other), at, cloudAnswers({ [apiPath('/deployments', DEV.id)]: { deployments: [never] } }))
    await click(btn('Cancel deployment #6'))
    expect(text()).toContain('dev keeps serving #9.')
    expect(text()).not.toContain('Nothing is live')
  })

  it('3. held with no passed check of that commit: check it first, no Confirm, Review plan or cancel in the links', async () => {
    const other = {
      ...heldBase,
      check_id: null,
      approved_by_worker: false,
      from_console: false,
      commit: { sha: 'a'.repeat(40), message: null },
    }
    const h = await mount(status(other), at, { 'iii-cloud::check': {} })
    // The class the phone's wrap rules target.
    expect(el.querySelector('.iii-cloud-cs-stop .iii-cloud-cs-decide')).toBeTruthy()
    expect(title()).toBe('Deployment #6 waits for your approval')
    expect(text()).toContain(
      'It was not started from this page, so nothing here has checked aaaaaaa. Check dev first: when a check of aaaaaaa passes, you confirm here. Or review its plan to approve it without a check.',
    )
    expect(btn('Confirm deploy')).toBeNull()
    expect(primaries()).toEqual(['Check dev here'])
    expect(btn('Review plan')).toBeTruthy()
    expect(links()).toContainEqual(['Open it in iii cloud', other.console_url])
    expect(btn('Cancel deployment #6')).toBeTruthy()
    await click(btn('Check dev here'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({
      run: true,
      manifest: 'api/worker-compose-prod.yaml',
    })
    expect(title()).not.toContain('Deployment #6')
  })
})

describe('a picked compose file', () => {
  it('is dropped once a check call is answered: the pick was for that first check', async () => {
    const s = boards['deploy-review'].status
    const h = await mount(s, ctx({ ...route }), { 'iii-cloud::check': {} })
    hubOf(h.host).setPickedManifest(DEV.id, 'api/prod.yaml')
    await click(btn('Check again'))
    expect(hubOf(h.host).pickedManifest(DEV.id)).toBeNull()
  })
})

describe('the review: Change, held deployments, who is serving, what a refusal says', () => {
  const held = { ...live6, status: 'needs_action' as const, outcome: 'running' as const, finished_at: null }
  const withAgent: Status = {
    ...boards['deploy-what'].status,
    agent: { ...boards['deploy-follow-running'].status.agent, handoff_id: 'ho-1', state: 'working' } as never,
  }

  it('a failed stop ends the Change there: nothing replaces the copy the agent works in, and the error shows', async () => {
    const h = await mount(withAgent, ctx(route), {
      'iii-cloud::handoff::stop': () => Promise.reject(Object.assign(new Error('x'), { code: 'NO_COMMITS' })),
    })
    await click(btn('Change'))
    await click(btn('Check this instead'))
    expect(worker(h.calls).map((c) => c.id)).toEqual(['iii-cloud::handoff::stop'])
    // The stop's own error stays on screen (the next call never hides it).
    expect(text()).toContain('Commit something first')
  })

  const refusedChange = {
    'iii-cloud::project::use': {},
    'iii-cloud::check': () => Promise.reject(Object.assign(new Error('x'), { code: 'NO_COMMITS' })),
  }
  const deployButtons = () => [...el.querySelectorAll('button')].filter((b) => /^Deploy\b/.test(b.textContent ?? ''))

  /** The worker's side of a Change: once the copy is moved (`use`), its status calls the shown check stale. */
  const movesOnUse = (ready: Status) => {
    let cur = ready
    return {
      status: () => cur,
      answers: {
        ...refusedChange,
        'iii-cloud::project::use': () => {
          cur = { ...ready, check_stale: true }
          return {}
        },
      },
      newCheck: (id: string) => {
        cur = { ...ready, check: { ...ready.check!, id }, check_stale: false }
      },
    }
  }

  it('after a Change the old check cannot be deployed: locked until a newer check exists', async () => {
    const base = boards['deploy-review'].status
    const ready = { ...base, check: { ...base.check!, environment_id: DEV.id } }
    const w = movesOnUse(ready)
    // The check after the `use` is refused: the old ready check is all the screen has, and it is of the old source.
    const h = await mount(w.status, ctx(route), w.answers)
    expect(title()).toMatch(PASSED)
    await click(btn('Change'))
    await click(btn('Check this instead'))
    await flush()
    expect(title()).not.toMatch(PASSED)
    expect(text()).toContain('Commit something first')
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
    expect(region('Problems')).toBeNull()
    // A check of the new source arrives and the worker no longer says stale: Deploy is back.
    w.newCheck('chk-after')
    await act(async () =>
      h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({
        kind: 'check',
        id: 'chk-after',
        terminal: true,
        summary: '',
        record: { ...ready.check!, id: 'chk-after', checked_at: new Date(Date.now() + 60_000).toISOString() },
      }),
    )
    await act(async () => hubOf(h.host).refresh(true))
    expect(title()).toMatch(PASSED)
    // ...and the check that arrived replaced the kept refusal.
    expect(text()).not.toContain('Commit something first')
  })

  it('a status the worker calls stale cannot be deployed, with nothing remembered by the page (a reload, another tab)', async () => {
    const base = boards['deploy-review'].status
    const ready = { ...base, check: { ...base.check!, environment_id: DEV.id } }
    await mount({ ...ready, check_stale: true }, ctx(route))
    expect(title()).not.toMatch(PASSED)
    expect(deployButtons().every((b) => b.hasAttribute('disabled'))).toBe(true)
  })

  it('opening another environment for a route (a plain use) does not lock a ready check', async () => {
    const base = boards['deploy-review'].status
    const ready = { ...base, check: { ...base.check!, environment_id: DEV.id } }
    const h = fakeHost(ready, { 'iii-cloud::project::use': {} })
    const page = (route: object, id: number) =>
      act(async () => root.render(<CloudPage host={h.host} panelSide="left" tabId="t" {...ctx(route, id)} />))
    await page(route, 1)
    await flush()
    await page({ at: 'env', env: 'e-prod' }, 2)
    await flush()
    await page(route, 3)
    await flush()
    expect(title()).toMatch(PASSED)
  })

  it("after a refused Change, Check again checks the compose file that was picked, not the old check's", async () => {
    const base = boards['deploy-review'].status
    const w = movesOnUse({ ...base, check: { ...base.check!, environment_id: DEV.id } })
    const h = await mount(w.status, ctx(route), w.answers)
    await click(btn('Change'))
    await click(radio('api/worker-compose.staging.yaml'))
    await click(btn('Check this instead'))
    await flush()
    await click(btn('Check again'))
    expect(lastCall(h.calls)).toMatchObject({
      id: 'iii-cloud::check',
      payload: { run: true, from_page: true, manifest: 'api/worker-compose.staging.yaml' },
    })
  })

  it('a refusal shows once and goes when a check arrives: no second copy comes back under the header', async () => {
    const h = await board('deploy-what', {}, { 'iii-cloud::check': refusedChange['iii-cloud::check'] })
    await click(btn('Check'))
    await flush()
    expect(text().match(/Commit something first/g)).toHaveLength(1)
    await act(async () =>
      h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({
        kind: 'check',
        id: 'chk-agent',
        terminal: true,
        summary: '',
        record: { ...boards['deploy-review'].status.check!, id: 'chk-agent', environment_id: DEV.id },
      }),
    )
    expect(text()).not.toContain('Commit something first')
  })

  it('a held push matched to the check by commit alone is not confirmable: no Confirm, it says so, and the action goes to the check', async () => {
    const s = boards['deploy-review'].status
    // No worker marker (no check_id, not approved, from the console), but the deployed commit is the ready check's.
    const byHand = {
      ...held,
      check_id: null,
      approved_by_worker: false,
      from_console: true,
      commit: { sha: s.check!.commit, message: 'pushed by hand' },
    }
    await mount({ ...s, deploys: [byHand, serving5] }, ctx({ ...route, deploy: 'dep-6' }))
    expect(btn('Confirm deploy')).toBeNull()
    // The title and the line under it agree with the notice: it waits in iii cloud, and deploying replaces it.
    expect(title()).toBe('Deployment #6 is waiting for confirmation in iii cloud')
    expect(text()).not.toContain('needs your action')
    expect(text()).toContain('not started from this page; deploying from the check replaces it')
    expect(text()).toContain('Deployment #6 was not started from this page')
    expect(text()).toContain('or deploy from the check to replace it.')
    expect(btn('Review plan')).toBeTruthy()
    await click(btn('Go to the check'))
    expect(path()).toBe('Home / registry · dev / Check')
    expect(title()).toMatch(PASSED)
  })

  it('Confirm deploy is off for every lock: signed out, a deploy-fix hand-off, another deployment running', async () => {
    const s = boards['deploy-review'].status
    const confirm = () => btn('Confirm deploy') as HTMLButtonElement | null
    const at = ctx({ ...route, deploy: 'dep-6' })
    await mount({ ...s, deploys: [held, serving5] }, at, { 'iii-cloud::deploy': {} })
    expect(confirm()?.disabled).toBe(false)
    // A kept SIGN_IN_REQUIRED no longer locks a connected page (the worker drops it on sign-in); a worker that
    // stopped answering does.
    const keptSignIn = {
      ...s,
      deploys: [held, serving5],
      check: { ...s.check!, problems: [{ ...s.check!.problems[0], code: 'SIGN_IN_REQUIRED' }] },
    }
    await mount(keptSignIn, ctx({ ...route, deploy: 'dep-6' }, 2))
    expect(confirm()?.disabled).toBe(false)
    let down = false
    const h = await mount(
      () => {
        if (down) throw new Error('down')
        return { ...s, deploys: [held, serving5] }
      },
      ctx({ ...route, deploy: 'dep-6' }, 6),
    )
    down = true
    await act(async () => void (await hubOf(h.host).refresh(false)))
    expect(confirm()?.disabled).toBe(true)
    // A deploy-fix agent locks it only when the check is of the failed deployment's own commit.
    const failedOf = (sha: string) =>
      ({
        ...serving5,
        id: 'dep-f',
        number: 3,
        status: 'failed',
        outcome: 'failed',
        commit: { sha, message: null },
      }) as Deploy
    const agentFix = { ...withAgent.agent, kind: 'deploy_fix' } as never
    await mount(
      { ...s, deploys: [held, failedOf(s.check!.commit), serving5], agent: agentFix },
      ctx({ ...route, deploy: 'dep-6' }, 3),
    )
    expect(confirm()?.disabled).toBe(true)
    await mount(
      { ...s, deploys: [held, failedOf('f'.repeat(40)), serving5], agent: agentFix },
      ctx({ ...route, deploy: 'dep-6' }, 5),
    )
    expect(confirm()?.disabled).toBe(false)
    const other = { ...running6, id: 'dep-9', number: 9 }
    await mount({ ...s, deploys: [other, held, serving5] }, ctx({ ...route, deploy: 'dep-6' }, 4))
    expect(confirm()?.disabled).toBe(true)
  })

  it('the production name dialog disables its own button, and says why, when a lock appears while it is open', async () => {
    const s = boards['deploy-review'].status
    const p = s.project as NonNullable<Status['project']>
    const prod = { ...p, environment: { ...p.environment!, production: true } }
    let status: Status = { ...s, project: prod, deploys: [held, serving5] }
    const h = await mount((() => status) as unknown as Status, ctx({ ...route, deploy: 'dep-6' }), {
      'iii-cloud::deploy': {},
    })
    await click(btn('Confirm deploy'))
    const dialog = () => el.querySelector('[role=dialog]')
    await type(dialog()?.querySelector('input') ?? null, 'dev')
    const go = () => [...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Confirm deploy')
    expect(go()?.hasAttribute('disabled')).toBe(false)
    // Another deployment of dev starts while the dialog is open.
    const other = { ...running6, id: 'dep-9', number: 9 }
    status = { ...status, deploys: [other, ...status.deploys] }
    await act(async () =>
      h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({
        kind: 'deploy',
        id: 'dep-9',
        terminal: false,
        summary: '',
        record: other,
      }),
    )
    expect(go()?.hasAttribute('disabled')).toBe(true)
    expect(dialog()?.textContent).toContain('Deployment #9 is still going.')
    expect(h.calls.some((c) => c.id === 'iii-cloud::deploy')).toBe(false)
  })

  it('the Change note names the deployment iii cloud says serves, and none before the list is read', async () => {
    await board('deploy-what', {}, cloudList(serving5))
    await click(btn('Change'))
    expect(region('What goes to dev')?.textContent).toContain('dev serves d738d2f · deployment #5')
    await board('deploy-what', ctx(route, 2), cloudAnswers({}))
    await click(btn('Change'))
    expect(region('What goes to dev')?.textContent).not.toMatch(/serves|Nothing is live/)
  })

  it('a deployment iii cloud holds on production: Confirm asks for the name first, then sends check_id and deployment_id', async () => {
    const s = boards['deploy-review'].status
    const p = s.project as NonNullable<Status['project']>
    const prod = { ...p, environment: { ...p.environment!, production: true } }
    const h = await mount({ ...s, project: prod, deploys: [held, serving5] }, ctx({ ...route, deploy: 'dep-6' }), {
      'iii-cloud::deploy': {},
    })
    await click(btn('Confirm deploy'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::deploy')).toBe(false)
    const dialog = el.querySelector('[role=dialog]')
    expect(dialog).toBeTruthy()
    await type(dialog?.querySelector('input') ?? null, 'dev')
    await click([...(dialog?.querySelectorAll('button') ?? [])].find((b) => b.textContent === 'Confirm deploy'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::deploy')?.payload).toEqual({
      check_id: 'chk-dev',
      deployment_id: 'dep-6',
    })
  })

  it('Cancel the deployment is not offered for one that did not start on this machine', async () => {
    const other = { ...running6, check_id: null, approved_by_worker: false, from_console: true }
    const s = boards['deploy-follow-running'].status
    await mount({ ...s, deploys: [other, serving5] }, ctx({ ...route, deploy: 'dep-6' }))
    expect(title()).toBe('Deploying 9c04e7f to dev')
    expect(btn('Cancel the deployment')).toBeNull()
  })

  it('a replaced deployment is not "serving" because its outcome says ready: iii cloud\'s list decides', async () => {
    const s = boards['deploy-follow-live'].status
    await mount({ ...s, deploys: [live6, serving5] }, ctx({ ...route, deploy: 'dep-5' }))
    expect(title()).not.toMatch(/is serving/)
  })

  it('a deleted project or environment shows what the environment page shows', async () => {
    const s = boards['deploy-what'].status
    await mount({ ...s, problems: [{ code: 'ENVIRONMENT_DELETED', message: 'gone' }] }, ctx(route))
    expect(text()).toContain('dev was deleted in iii cloud')
    expect(text()).not.toContain('Check feat/search-rank')
  })

  it('Change takes focus when it opens and gives it back when it closes; radios carry aria-checked only', async () => {
    await board('deploy-what')
    const trigger = btn('Change')
    await click(trigger)
    expect(document.activeElement?.classList.contains('iii-cloud-cs-change')).toBe(true)
    expect(el.querySelectorAll('[role=radio][aria-pressed]')).toHaveLength(0)
    await click(btn('Cancel'))
    expect(document.activeElement).toBe(btn('Change'))
  })
})

describe('a narrow pane', () => {
  it('the failed deployment: one column, Fix with your agent in the bar at the bottom', async () => {
    const { ui } = await import('./util')
    ui.narrow = true
    await board('deploy-follow-failed')
    expect(el.querySelector('.iii-cloud-recbar')?.textContent).toContain('Fix with your agent')
    expect(el.querySelector('.iii-cloud-rec-head button')).toBeNull()
  })
})

describe('what the deploy screen says when things go wrong', () => {
  it('a stage past its usual time says it takes longer, not "any moment now"', async () => {
    vi.useFakeTimers({ toFake: ['Date'], now: NOW + 20 * 60_000 })
    try {
      await board('next-deploying')
      const card = el.querySelector('[aria-label="Where the deploy is"]')?.textContent ?? ''
      expect(card).toContain('Taking longer than usual (')
      expect(card).toContain('cancel the deployment')
      expect(card).not.toContain('Any moment now')
    } finally {
      vi.useRealTimers()
    }
  })

  it('a stream that ends while it runs says why, and Follow again opens it anew', async () => {
    const h = await board('deploy-follow-running')
    const follows = () =>
      h.calls.filter((c) => c.id === 'iii-cloud::stream::follow' && c.payload?.kind === 'deployment')
    expect(follows()).toHaveLength(1)
    await act(async () => push(h, 'stream', { kind: 'deployment' }, { type: 'end', reason: 'unreachable' }))
    expect(text()).toContain('Following stopped')
    expect(text()).toContain('iii cloud could not be reached.')
    await click(btn('Follow again'))
    expect(follows()).toHaveLength(2)
    expect(text()).not.toContain('Following stopped')
  })

  it('Cancel the deployment is offered for a deployment this machine started by a merge too', async () => {
    const merged = { ...running6, pr: 12 }
    const s = boards['deploy-follow-running'].status
    await mount({ ...s, deploys: [merged, serving5] }, ctx({ ...route, deploy: 'dep-6' }))
    expect(btn('Cancel the deployment')).toBeTruthy()
  })

  it('a lock on Confirm deploy is said in words next to it, not in a tooltip', async () => {
    const s = boards['deploy-review'].status
    const held = { ...live6, status: 'needs_action' as const, outcome: 'running' as const, finished_at: null }
    let down = false
    const h = await mount(
      () => {
        if (down) throw new Error('down')
        return { ...s, deploys: [held, serving5] }
      },
      ctx({ ...route, deploy: 'dep-6' }),
    )
    down = true
    await act(async () => void (await hubOf(h.host).refresh(false)))
    expect((btn('Confirm deploy') as HTMLButtonElement).disabled).toBe(true)
    expect(text()).toContain('Sign in or refresh first.')
  })

  it('keeps one polite live region mounted, and puts Failed in it', async () => {
    await board('deploy-follow-live')
    const live = el.querySelector('.iii-cloud-sr[aria-live=polite]')
    expect(live?.textContent).toBe('Deployment #6 is live')
  })
})

describe('RUN_BUSY and a Change under a running local run', () => {
  const busy = {
    code: 'RUN_BUSY',
    message: 'A local run of dev is going since 10:42: stop it, or wait for it to end.',
    fix: 'Commit your fix, then wait on `iii-cloud::on-change` kind `run` with id 7b1c.',
  }
  const busyCheck = () => Promise.reject(Object.assign(new Error(busy.message), busy))

  it("RUN_BUSY says the worker's sentence (never its `fix`) and has a Stop that cancels with no id, then Check again", async () => {
    const h = await board('deploy-what', {}, { 'iii-cloud::check': busyCheck, 'iii-cloud::check::cancel': {} })
    await click(btn('Check'))
    await flush()
    expect(text()).toContain('A local run of dev is going since 10:42: stop it, or wait for it to end.')
    expect(text()).not.toContain('on-change')
    await click(btn('Stop the local run'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check::cancel')?.payload).toEqual({})
    expect(btn('Stop the local run')?.hasAttribute('disabled')).toBe(true)
    await click(btn('Check again'))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::check')).toHaveLength(2)
  })

  it('Check this instead cancels the local run going for this environment first, then moves the copy and checks', async () => {
    const h = await board('deploy-checking', {}, { 'iii-cloud::check::cancel': {}, 'iii-cloud::project::use': {} })
    await click(btn('Change'))
    await click(btn('Check this instead'))
    const calls = worker(h.calls)
    expect(calls.map((c) => c.id)).toEqual(['iii-cloud::check::cancel', 'iii-cloud::project::use', 'iii-cloud::check'])
    expect(calls[0].payload).toEqual({})
  })

  it('a cancel that fails ends the Change there: the copy is not moved', async () => {
    const h = await board(
      'deploy-checking',
      {},
      { 'iii-cloud::check::cancel': () => Promise.reject(Object.assign(new Error('x'), { code: 'NO_RUN' })) },
    )
    await click(btn('Change'))
    await click(btn('Check this instead'))
    expect(worker(h.calls).map((c) => c.id)).toEqual(['iii-cloud::check::cancel'])
  })

  it('with no local run going the Change goes on as before, with no cancel', async () => {
    const h = await board('deploy-what', {}, { 'iii-cloud::project::use': {} })
    await click(btn('Change'))
    await click(btn('Check this instead'))
    expect(worker(h.calls).map((c) => c.id)).toEqual(['iii-cloud::project::use', 'iii-cloud::check'])
  })
})
