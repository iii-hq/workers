// Deployments on the environment page (Env1) and a deployment's record (Env3, Phone-Failed): every deployment reads
// the same here as everywhere (deployOrigin, deployState), a failed one opens its record, whose action hands off.
import { describe, expect, it } from 'vitest'
import { agent, apiPath, T } from '../fixtures/base'
import { deploymentStats } from '../fixtures/cloud-data'
import { DEV, devDeploys, devList } from '../fixtures/deploys'
import { envPageStatus } from '../fixtures/overview'
import { deployOrigin, deployState, servingId, when } from '../model'
import type { CloudDeployment, Status } from '../types'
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
  place,
  text,
  ui,
  usePage,
  where,
  windowOpen,
} from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const path = where
const rows = () => [...el.querySelectorAll('li.iii-cloud-dep')]
const rowOf = (n: number) => rows().find((r) => r.textContent?.startsWith(`#${n}`))
const cloudMap = {
  [apiPath('/deployments', DEV.id)]: devList,
  [apiPath('/deployments')]: { deployments: [] },
}
const cloud = cloudAnswers(cloudMap)

describe("Deployments: iii cloud's list", () => {
  it('lists iii cloud\'s deployments when this machine has no records of them, and never says "No deployments yet"', async () => {
    await mount({ ...envPageStatus, deploys: [] }, ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    expect(rows().map((r) => r.querySelector('.iii-cloud-mono')?.textContent)).toEqual(
      devList.deployments.map((d) => `#${d.number}`),
    )
    expect(text()).not.toContain('No deployments of dev yet')
    // Without a record there is no record to open.
    expect(rowOf(6)?.querySelector('button')).toBeNull()
    // Its link goes to that deployment's own page in iii cloud, not to the list.
    expect(rowOf(6)?.querySelector('.iii-cloud-dep-acts a')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/registry/dev/deployments/6',
    )
    // Its commit opens on GitHub: on a branch of its own it is in no `git log` of the default one.
    const sha = devList.deployments.find((d) => d.number === 6)?.commit?.sha
    expect(rowOf(6)?.querySelector('.iii-cloud-dep-text a')?.getAttribute('href')).toBe(
      `https://github.com/iii-hq/registry/commit/${sha}`,
    )
  })

  it('MOT-6333: an environment on its own branch says so, with what the default branch lacks', async () => {
    const on = (branch: string): Status => ({
      ...envPageStatus,
      project: {
        ...envPageStatus.project!,
        default_branch: 'main',
        environments: envPageStatus.project!.environments.map((e) => (e.id === DEV.id ? { ...e, branch } : e)),
      },
    })
    await mount(on('iii-cloud/dev'), ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    expect(text()).toContain('deploys from its own branch, iii-cloud/dev, not from main.')
    expect(byText('a', "See what main doesn't have")?.getAttribute('href')).toBe(
      'https://github.com/iii-hq/registry/compare/main...iii-cloud/dev',
    )
    // A branch name may hold what a URL reads as its own.
    const odd = on('iii-cloud/dev')
    await mount(
      { ...odd, project: { ...odd.project!, default_branch: 'release#1' } },
      ctx({ at: 'deployments', env: DEV.id }),
      cloud,
    )
    await settle()
    expect(byText('a', "See what release#1 doesn't have")?.getAttribute('href')).toBe(
      'https://github.com/iii-hq/registry/compare/release%231...iii-cloud/dev',
    )
    // One that follows the default branch, or a branch the person chose, needs no such line.
    await mount(on('main'), ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    expect(text()).not.toContain('deploys from its own branch')
  })

  it("a read that fails leaves this machine's records, and says so", async () => {
    const down = { 'iii-cloud::api': () => ({ status: 503, body: { code: 'CLOUD_ERROR', message: 'down' } }) }
    await mount(envPageStatus, ctx({ at: 'deployments', env: DEV.id }), down)
    await settle()
    expect(rows().length).toBeGreaterThan(0)
    // The cause in person words (no "didn't answer" for any refusal), then what the list holds instead.
    expect(text()).toContain(
      'iii cloud had a problem. Try again in a moment. Only the deployments this machine made are listed.',
    )
  })

  it('nothing anywhere: the empty state', async () => {
    await mount(
      { ...envPageStatus, deploys: [] },
      ctx({ at: 'deployments', env: DEV.id }),
      cloudAnswers({
        [apiPath('/deployments', DEV.id)]: { deployments: [], next_cursor: null },
      }),
    )
    await settle()
    expect(text()).toContain('No deployments of dev yet')
  })
})

describe('Deployments', () => {
  it('one row per deployment: its word, its title and its line are the ones every other place uses', async () => {
    await board('env-page', ctx({ at: 'deployments', env: DEV.id }))
    await settle()
    expect(rows().map((r) => r.querySelector('.iii-cloud-mono')?.textContent)).toEqual([
      '#6',
      '#5',
      '#4',
      '#3',
      '#2',
      '#1',
    ])
    const live = servingId(envPageStatus, DEV.id, devList.deployments as CloudDeployment[])
    for (const d of devDeploys) {
      const row = rowOf(d.number)
      // The word is deployState's (never Ready or Superseded), the line is deployOrigin's.
      expect(row?.querySelector('.iii-cloud-dstate-word')?.textContent).toBe(deployState(d, live).label)
      const o = deployOrigin(envPageStatus, d, devList.deployments.find((x) => x.id === d.id) as never)
      // The source column says where it came from and whether this machine checked it; the last column who and when.
      expect(row?.textContent).toContain(o.checked ? 'checked here' : 'not checked here')
      expect(row?.textContent).toContain(when(d.created_at))
      if (o.by) expect(row?.textContent).toContain(o.by)
    }
    expect(rowOf(6)?.textContent).toContain('Live')
    expect(rowOf(6)?.textContent).toContain('Search: rank by stars')
    expect(rowOf(5)?.textContent).toContain('Replaced')
    expect(rowOf(2)?.textContent).toContain('Failed')
    // iii cloud's words for a deployment never show; Data's "Ready" is a resource's.
    const deployments = [...el.querySelectorAll('[aria-label="Deployments"] .iii-cloud-dstate-word')]
      .map((n) => n.textContent)
      .join(' ')
    expect(deployments).not.toMatch(/Ready|Superseded|Cancelled/)
    expect(el.querySelector('[aria-label="dev deployment"]')?.textContent ?? '').not.toMatch(
      /Ready|Superseded|Cancelled/,
    )
  })

  it('a failed one says its cause in a sentence; every record of this machine has Open, the live one too', async () => {
    await board('env-page', ctx({ at: 'deployments', env: DEV.id }))
    await settle()
    expect(rowOf(2)?.textContent).toContain(
      'Your app starts its own web server; iii cloud only sends traffic to its http package',
    )
    expect(rowOf(2)?.querySelector('button')?.textContent).toBe('Diagnosis')
    // Every record of this machine opens from its menu, the live one too.
    for (const n of [1, 2, 6]) expect(rowOf(n)?.textContent).toContain(`Open #${n}'s record`)
  })

  it('says "your agent fixed 2" only where the worker records the check came from a hand-off', async () => {
    const status: Status = {
      ...envPageStatus,
      checks: [
        {
          id: 'chk-6c',
          environment_id: DEV.id,
          commit: 'a',
          checked_at: T(7),
          duration_ms: 1,
          ready: true,
          problems: 0,
          handoff_id: 'ho-1',
          manifest: null,
        },
        {
          id: 'chk-5b',
          environment_id: DEV.id,
          commit: 'b',
          checked_at: T(50),
          duration_ms: 1,
          ready: true,
          problems: 0,
          handoff_id: null,
          manifest: null,
        },
      ],
      handoff_brief: {
        handoff_id: 'ho-1',
        kind: 'ready',
        agent_problems: [1, 2].map((n) => ({ title: `p${n}`, file: null, line: null, detail: null, fix: null })),
        person_problems: [],
      } as never,
    }
    await mount(status, ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    expect(rowOf(6)?.textContent).toContain('checked here, your agent fixed 2')
    expect(rowOf(5)?.textContent).toContain('checked here')
    expect(rowOf(5)?.textContent).not.toContain('your agent')
    // A check of a hand-off that is no longer on file: said without a count.
    await mount({ ...status, handoff_brief: null }, ctx({ at: 'deployments', env: DEV.id }, 2), cloud)
    await settle()
    expect(rowOf(6)?.textContent).toContain("checked here, with your agent's fixes")
  })

  it('a canceled one names the deployment that replaced it', async () => {
    const canceled = {
      ...devDeploys[2],
      status: 'canceled' as const,
      outcome: 'canceled' as const,
      replaced_by: 'dep-5',
    }
    const status = { ...envPageStatus, deploys: [devDeploys[0], devDeploys[1], canceled] }
    await mount(status, ctx({ at: 'deployments', env: DEV.id }), cloud)
    await settle()
    expect(rowOf(4)?.textContent).toContain('Canceled')
    expect(rowOf(4)?.textContent).toContain('#5 replaced it before approval')
  })

  it('the place as a title row and a table (canvas Ov6): column heads, then 10, and Show more adds 20 at a time', async () => {
    // 33 of dev's: the fixture's six, copied with new numbers under them.
    const old = Array.from({ length: 27 }, (_, i) => ({
      ...devDeploys[devDeploys.length - 1],
      id: `old-${i}`,
      number: -i,
    }))
    await mount(
      { ...envPageStatus, deploys: [...envPageStatus.deploys, ...old] },
      ctx({ at: 'deployments', env: DEV.id }),
      cloud,
    )
    await settle()
    expect(el.querySelector('.cl-pagehead h2')?.textContent).toBe('Deployments')
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('dev')
    expect([...el.querySelectorAll('.iii-cloud-dephead > *')].map((s) => s.textContent)).toEqual([
      '#',
      'Status',
      'Commit',
      'Source',
      'Duration',
      'Stages',
      'Started',
      'Actions',
    ])
    const all = envPageStatus.deploys.filter((d) => d.environment_id === DEV.id).length + old.length
    expect(rows()).toHaveLength(10)
    await click(btn('Show 20 more'))
    expect(rows()).toHaveLength(30)
    await click(btn(`Show ${all - 30} more`))
    expect(rows()).toHaveLength(all)
    expect([...el.querySelectorAll('button')].some((b) => /^Show \d+ more$/.test(b.textContent ?? ''))).toBe(false)
  })

  it('its header goes to iii cloud for the full list and the logs; with none yet it says so', async () => {
    await board('env-page', ctx({ at: 'deployments', env: DEV.id }))
    await settle()
    expect(byText('.cl-pagehead a', 'Open in iii cloud')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/registry/dev/deployments',
    )
    await mount(
      { ...envPageStatus, deploys: [] },
      ctx({ at: 'deployments', env: DEV.id }, 2),
      cloudAnswers({ [apiPath('/deployments', DEV.id)]: { deployments: [] } }),
    )
    await settle()
    expect(text()).toContain('No deployments of dev yet')
  })

  it('a list that could not be read never says there are none', async () => {
    await mount({ ...envPageStatus, deploys: [] }, ctx({ at: 'deployments', env: DEV.id }, 3), cloudAnswers({}))
    await settle()
    expect(text()).not.toContain('No deployments of dev yet')
    expect(text()).toContain("dev's deployments couldn't be read")
    expect(btn('Try again')).toBeTruthy()
  })

  it('the record of a running deployment opens the deploy screen', async () => {
    const running = { ...devDeploys[0], outcome: 'running' as const, status: 'in_progress' as const }
    await mount({ ...envPageStatus, deploys: [running] }, ctx({ at: 'env', env: DEV.id, deploy: running.id }, 4), cloud)
    await settle()
    expect(btn('Open the deploy screen')).toBeTruthy()
  })
})

describe("a failed deployment's record (Env3)", () => {
  it('the cause first with Failed, what it was and what still serves, the steps as lines, the failed one open', async () => {
    const h = await board('manage-deploys-failed')
    await settle()
    const t = text()
    const title = 'Your app starts its own web server; iii cloud only sends traffic to its http package'
    expect(el.querySelector('.iii-cloud-cs-verdict > span')?.textContent).toBe(title)
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('Failed')
    // The three cells are one line under the title.
    expect(el.querySelectorAll('.iii-cloud-cell')).toHaveLength(0)
    expect(t).toMatch(/86c49e1 · started .* · a push to GitHub by a teammate · deployed without a check/)
    expect(t).toContain('dev still serves #1. Nothing changed for your users.')
    expect(t).toContain('Where it stopped')
    const lines = [...el.querySelectorAll('.iii-cloud-cs-cline')]
    expect(lines.map((l) => l.querySelector('.iii-cloud-cs-lname span')?.textContent)).toEqual([
      'Plan',
      'Build',
      'Database and secrets',
      'Workers',
      'Address',
    ])
    // The failed step is open with its lines; the one after it did not run.
    expect(lines[3].getAttribute('aria-expanded')).toBe('true')
    expect(lines[3].textContent).toContain('failed')
    expect(lines[4].textContent).toContain('not run')
    // A step's detail is said once, beside its name; its time alone, in the canvas's one format ("1 min 50 s").
    for (const l of lines) {
      const sub = l.querySelector('.iii-cloud-cs-lsub')?.textContent ?? ''
      const state = l.querySelector('.iii-cloud-cs-state')?.textContent ?? ''
      if (sub) expect(state).not.toContain(sub)
      expect(state).not.toMatch(/\d(m|s)\b|\d\.\ds/)
    }
    expect(el.querySelector('pre.iii-cloud-log')?.textContent).toContain('group app has no http package')
    expect(byText('a', 'Full log in iii cloud')?.getAttribute('href')).toContain('/deployments/2')
    expect(place()).toBe('Deployments')
    // Failed shows once, under the cause.
    expect(text().match(/Failed/g)).toHaveLength(1)
    // No rollback, no log tabs, no stages list: iii cloud has them, and no call asks for them.
    for (const gone of ['Roll back', 'Errors only', 'Open that deployment', 'Stages']) expect(t).not.toContain(gone)
    expect(
      h.calls.filter((c) => c.id === 'iii-cloud::api').some((c) => /logs|rollback/.test(String(c.payload?.path))),
    ).toBe(false)
  })

  it('the agent bar is only on the deployment it fixes; another failure keeps its own button', async () => {
    windowOpen('ho-1')
    const brief = {
      handoff_id: 'h1',
      kind: 'deploy_fix',
      agent_problems: [],
      person_problems: [],
      deploy: { id: 'dep-1', stage: null, worker: null, code: null, hint: null, log_tail: [] },
    } as never
    const status = {
      ...envPageStatus,
      deploys: envPageStatus.deploys.filter((d) => d.number <= 2),
      agent: { ...agent('working'), kind: 'deploy_fix' as const },
      handoff_brief: brief,
    }
    const h = await mount(status, ctx({ at: 'env', env: DEV.id, deploy: 'dep-2' }), {
      ...cloud,
      'iii-cloud::handoff': { id: 'h2', marker: '[h2]', reused: true, delivered: true, session_id: 's1' },
    })
    await settle()
    // Another failure is handed off too (into the same agent), not only its chat opened.
    expect(btn("Open your agent's chat")).toBeNull()
    const send = [...el.querySelectorAll('button[data-variant=primary]')].find((b) =>
      /your agent/.test(b.textContent ?? ''),
    ) as HTMLElement
    await click(send)
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-2',
    })
    await mount(status, ctx({ at: 'env', env: DEV.id, deploy: 'dep-1' }, 2), cloud)
    await settle()
    expect(el.querySelector('section[aria-label="Your agent"]')?.textContent).toContain('Working')
  })

  it('a failure with no failed step keeps its hint, its lines and the links, under the steps', async () => {
    const two = envPageStatus.deploys.find((d) => d.id === 'dep-2')!
    const noRoute = {
      ...two,
      outcome: 'no_route' as const,
      stages: two.stages.map((x) => ({ ...x, status: 'passed' as const })),
    }
    const status = { ...envPageStatus, deploys: envPageStatus.deploys.map((d) => (d.id === 'dep-2' ? noRoute : d)) }
    await mount(status, ctx({ at: 'env', env: DEV.id, deploy: 'dep-2' }), cloud)
    await settle()
    expect(text()).toContain('none marked failed')
    expect(text()).not.toMatch(/\d+ of \d+ steps failed/)
    expect(el.querySelector('pre.iii-cloud-log')?.textContent).toContain('group app has no http package')
    expect(byText('a', 'Full log in iii cloud')).not.toBeUndefined()
    expect(btn("Open #2's lines in Logs")).not.toBeNull()
  })

  it('nothing was live then: nobody saw an error', async () => {
    const only = { ...envPageStatus, deploys: [devDeploys[4]] }
    await mount(
      only,
      ctx({ at: 'env', env: DEV.id, deploy: 'dep-2' }),
      cloudAnswers({ [apiPath('/deployments', DEV.id)]: { deployments: [] } }),
    )
    await settle()
    expect(text()).toContain('Nothing was live on dev then, so nobody saw an error.')
  })

  it('Fix with your agent hands the failure to the agent, and the page stays: no jump to an older check', async () => {
    const h = await board('manage-deploys-failed')
    await settle()
    await click(btn('Fix with your agent'))
    await settle()
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-2',
      text: expect.stringContaining('failed at Workers'),
    })
    expect(h.compose).not.toHaveBeenCalled()
    expect(path()).toBe('Home / registry · dev / #2')
    expect(lastCall(h.calls).id).not.toBe('iii-cloud::deploy')
  })

  it('with the agent on it, its bar replaces the button: what it does, its chat and Stop, and what comes next', async () => {
    windowOpen('ho-1')
    const deploys = envPageStatus.deploys.filter((d) => d.number <= 2)
    const status = { ...envPageStatus, deploys, agent: { ...agent('working'), kind: 'deploy_fix' as const } }
    await mount(status, ctx({ at: 'env', env: DEV.id, deploy: 'dep-2' }), cloud)
    await settle()
    expect(btn('Fix with your agent')).toBeNull()
    const bar = el.querySelector('section[aria-label="Your agent"]')
    expect(bar?.textContent).toContain('Working')
    // Its chat button needs a console that opens chats (this one has none); Stop is always there.
    expect([...(bar?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toContain('Stop')
    expect(text()).toContain('Next: its fix is checked, then you confirm the deploy.')
    // In production the person merges its pull request here.
    const prodEnvs = status.project!.environments.map((e) => (e.id === DEV.id ? { ...e, production: true } : e))
    await mount(
      { ...status, project: { ...status.project!, environments: prodEnvs } },
      ctx({ at: 'env', env: DEV.id, deploy: 'dep-2' }, 3),
      cloud,
    )
    await settle()
    expect(text()).toContain('Next: its fix is checked, then you merge its pull request here.')
    // It asks: the bar says so, with its question.
    const asks = {
      ...status,
      agent: {
        ...status.agent,
        state: 'waiting_for_you' as const,
        question: 'Push it?',
        question_source: 'agent' as const,
      },
    }
    await mount(asks, ctx({ at: 'env', env: DEV.id, deploy: 'dep-2' }, 2), cloud)
    await settle()
    const asking = el.querySelector('section[aria-label="Your agent"]')
    expect(asking?.textContent).toContain('Asks you')
    expect(asking?.textContent).toContain('Push it?')
  })

  it('a deployment that did not fail shows its facts and the link, and no agent action', async () => {
    await mount(envPageStatus, ctx({ at: 'env', env: DEV.id, deploy: 'dep-6' }), cloud)
    await settle()
    expect(el.querySelector('h2.iii-cloud-h')?.textContent).toBe('Search: rank by stars')
    const cells = [...el.querySelectorAll('.iii-cloud-cell')].map((c) => c.textContent)
    expect(cells[1]).toContain('you, from this machine')
    expect(cells[2]).toBe('Checked firstYes, before it was deployed.')
    expect(byText('a', 'Full log in iii cloud')).not.toBeUndefined()
    expect(btn('Fix with your agent')).toBeNull()
    expect(text()).not.toContain('Where it stopped')
  })

  it('a deployment that is not among the latest 20 says so and goes back', async () => {
    await mount(envPageStatus, ctx({ at: 'env', env: DEV.id, deploy: 'dep-99' }), cloud)
    await settle()
    expect(text()).toContain('Deployment not found')
    await click(btn('Back to dev'))
    expect(path()).toBe('Home / registry · dev')
  })
})

describe('on a narrow pane (Phone-Failed)', () => {
  it('one column: the facts line, where it stopped, and the action in a bar at the bottom', async () => {
    ui.narrow = true
    await board('manage-deploys-failed')
    await settle()
    expect(el.querySelectorAll('.iii-cloud-cell')).toHaveLength(0)
    expect(text()).toContain('Where it stopped')
    const bar = el.querySelector('.iii-cloud-recbar')
    expect([...(bar?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toEqual([
      'Fix with your agent',
      "Read #2's logs",
      'Retry #2',
    ])
    expect(el.querySelector('.iii-cloud-rec-head button')).toBeNull()
    expect(bar?.textContent).toContain('Its fix goes through the check, and you confirm the deploy.')
  })
})

describe('Open on a row', () => {
  it('each Open names its deployment; a held one opens Review plan; a failed one its record', async () => {
    // One the worker never saw (no check, no approval of its own): its plan is read and approved here.
    const held = {
      ...devDeploys[0],
      status: 'needs_action' as const,
      outcome: 'running' as const,
      finished_at: null,
      check_id: null,
      approved_by_worker: false,
      from_console: true,
    }
    const status = { ...envPageStatus, deploys: [held, ...devDeploys.slice(1)] }
    // iii cloud's list says it is held too (its word wins over the worker's record).
    const heldList = {
      ...devList,
      deployments: devList.deployments.map((d) => (d.id === held.id ? { ...d, status: 'needs_action' } : d)),
    }
    await mount(
      status,
      ctx({ at: 'deployments', env: DEV.id }),
      cloudAnswers({ ...cloudMap, [apiPath('/deployments', DEV.id)]: heldList }),
    )
    await settle()
    expect(btn(`Open deployment #${held.number}`)).toBeTruthy()
    await click(btn(`Open deployment #${held.number}`))
    await settle()
    // A held one opens Review plan: its plan, with Approve and deploy.
    expect(path()).toBe('Home / registry · dev / Review plan for #6')
    expect(btn('Confirm deploy')).toBeNull()
    expect(btn('Approve and deploy')).toBeTruthy()
    await mount(envPageStatus, ctx({ at: 'deployments', env: DEV.id }, 2), cloud)
    await settle()
    // A failed one opens its diagnosis in place; its record is in its menu.
    await click(btn('Diagnosis of #2'))
    await settle()
    expect(el.querySelector('.cl-peek')).not.toBeNull()
    await click(byText('[role=menuitem]', "Open #2's record"))
    await settle()
    // A failed record has the cloud's page head of its own: the path bar is not drawn above it.
    expect(el.querySelector('.iii-cloud-failure .cl-pagehead')).not.toBeNull()
    expect(path()).toBe('Home / registry · dev / #2')
    await click(byText('[role=tab]', 'Deployments'))
    expect(path()).toBe('Home / registry · dev / Deployments')
  })
})

describe("Deployments in the cloud's look", () => {
  // dev's newest deployment is a failure: #2's record as #7.
  const two = devDeploys.find((d) => d.number === 2) as Status['deploys'][number]
  const newest = { ...two, id: 'dep-7', number: 7, created_at: T(1), finished_at: T(0) }
  const status: Status = { ...envPageStatus, deploys: [newest, ...envPageStatus.deploys] }
  const answers = cloudAnswers({
    [apiPath('/deployments', DEV.id)]: devList,
    [apiPath('/deployments/stats', DEV.id)]: deploymentStats,
  })

  it('a failed newest deployment is a red notice with its ways on, and its row is open as a peek', async () => {
    await mount(status, ctx({ at: 'deployments', env: DEV.id }), answers)
    await settle()
    const notice = el.querySelector('[role=alert]')?.textContent ?? ''
    expect(notice).toContain('#7 failed at')
    expect(notice).toContain('#6 is still live')
    expect(notice).toContain('Fix with your agent')
    expect(notice).toContain('Roll back to #5')
    // The peek: why, the stages, the lines from the error; the actions under it.
    const peek = rowOf(7)?.querySelector('.cl-peek')
    expect(peek?.textContent).toContain('Why it failed')
    expect(peek?.textContent).toContain('Stages')
    expect(peek?.textContent).toContain('The lines from the error')
    const acts = [...(rowOf(7)?.querySelectorAll('.cl-peek-actions button, .cl-peek-actions a') ?? [])].map((b) =>
      b.textContent?.replace(' (opens in a new tab)', ''),
    )
    expect(acts).toEqual(['Fix with your agent', 'Logs around it', 'Retry #7', 'Roll back to #5', 'Open in iii cloud'])
    // Diagnosis closes it.
    await click(btn('Diagnosis of #7'))
    expect(rowOf(7)?.querySelector('.cl-peek')).toBeNull()
  })

  it('Retry opens the dialog from the peek, and Cancel leaves everything as it was', async () => {
    const h = await mount(status, ctx({ at: 'deployments', env: DEV.id }, 3), answers)
    await settle()
    await click(btn('Retry #7'))
    await settle()
    expect(document.body.textContent).toContain('Retry #7 on dev?')
    await click([...document.querySelectorAll('button')].find((b) => b.textContent === 'Cancel'))
    expect(document.body.textContent).not.toContain('Retry #7 on dev?')
    expect(h.calls.some((c) => c.id === 'iii-cloud::api::write')).toBe(false)
  })

  it('the numbers over the list come from the stats; the tabs count and filter; Source and Started by filter too', async () => {
    await mount(envPageStatus, ctx({ at: 'deployments', env: DEV.id }, 2), answers)
    await settle()
    const kpis = el.querySelector('.cl-kpis')?.textContent ?? ''
    expect(kpis).toContain('Deployments · 7 days')
    expect(kpis).toContain('Success rate')
    expect(kpis).toContain('88.9%')
    expect(kpis).toContain('Median duration')
    expect(kpis).toContain('1 min 47 s')
    expect(kpis).toContain('p90 2 min 40 s')
    expect(kpis).toContain('Checked here')
    expect(kpis).toContain('#6')
    const tab = (t: string) =>
      [...el.querySelectorAll('.cl-ftab')].find((b) => b.textContent?.startsWith(t)) as HTMLElement
    expect(tab('All').textContent).toBe('All6')
    const bad = devDeploys.filter((d) => d.outcome === 'failed' || d.outcome === 'no_route')
    expect(tab('Failed').textContent).toBe(`Failed${bad.length}`)
    await click(tab('Failed'))
    expect(rows().map((r) => r.querySelector('.iii-cloud-mono')?.textContent)).toEqual(bad.map((d) => `#${d.number}`))
    await click(tab('Needs your action'))
    expect(text()).toContain('No deployment matches these filters')
    await click(tab('All'))
    expect(rows()).toHaveLength(6)
    // Days: one heading per day with its count.
    expect(el.querySelectorAll('.iii-cloud-dday').length).toBeGreaterThan(0)
  })

  it('a deployment iii cloud holds is an amber notice with Review', async () => {
    const held = { ...devDeploys[0], status: 'needs_action' as const, outcome: 'running' as const, finished_at: null }
    await mount(
      { ...envPageStatus, deploys: [held, ...devDeploys.slice(1)] },
      ctx({ at: 'deployments', env: DEV.id }, 4),
      answers,
    )
    await settle()
    expect(el.querySelector('[role=status]')?.textContent).toContain(`#${held.number} waits for you`)
    expect(btn('Review')).toBeTruthy()
  })
})
