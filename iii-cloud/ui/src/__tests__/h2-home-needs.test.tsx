// Home, round H2: what needs the person (truth, the agents of every project, order, calm), and the reads.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { agent, base, pr, TEAM } from '../fixtures/base'
import { agentRun, heldNoOrigin, home, hoursAgo, minAgo, quiet } from '../fixtures/home-h2'
import { ACME, AS_OF } from '../fixtures/start'
import type { Status } from '../types'
import { click, cloudAnswers, ctx, el, flush, homeCell, homeNames, mount, text, ui, usePage, where } from './util'

// Pressing a need goes to another page at once: what Home leaves for the mini chat is in the storage the console's
// `usePaneState` reads, written before the route changes. This environment has no working storage: a stand-in.
const store = new Map<string, string>()
const miniOpen = () => JSON.parse(store.get('iii-cloud:mini:open') ?? 'null')

usePage()
beforeEach(() => {
  store.clear()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  })
  // The fixtures read as of 14:40 (a deployment that started at 14:37 has gone 3 minutes), whatever the clock says.
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(AS_OF)
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const show = async (s: Status, cloud = home.cloud) => {
  const h = await mount(s, ctx({ at: 'start' }), cloudAnswers(cloud))
  await settle()
  return h
}
const needs = () => el.querySelector('[role=region][aria-label="Needs you"]')
// A row's words as the person reads where it is first: "billing · dev · asked 3 h ago", the sentence, the action.
const items = () =>
  [...(needs()?.querySelectorAll('.cl-row') ?? [])].map(
    (x) =>
      `${x.querySelector('.cl-row-sub')?.textContent ?? ''}${x.querySelector('.cl-row-title')?.textContent ?? ''}${x.querySelector('.cl-row-act')?.textContent ?? ''}`,
  )
const badge = () => Number(needs()?.querySelector('.cl-count')?.textContent ?? 0)
// A chip that needs the person is toned (amber or red) and says what waits in its tooltip: both, or it is not flagged.
const flagged = () =>
  [...el.querySelectorAll('.iii-cloud-prow-chip')].filter(
    (r) =>
      /warn|alert/.test(r.querySelector('.cl-envchip')?.getAttribute('data-tone') ?? '') && r.getAttribute('title'),
  ).length
const pressNeed = (name: RegExp) =>
  click([...(needs()?.querySelectorAll('button') ?? [])].find((b) => name.test(b.textContent ?? '')))

describe('Needs you tells the truth', () => {
  it('a held deployment with no origin is matched by its environment, and the flagged rows equal the badge', async () => {
    // docs-site's production (e-docs-prod) is held, and the worker knew nothing of where it came from.
    await show(quiet({ running_deploys: [heldNoOrigin('e-docs-prod', 38)] }))
    expect(items().some((i) => i.startsWith('docs-site · production') && i.includes('iii cloud holds #38'))).toBe(true)
    expect(homeCell('docs-site', 'production', 'now')).toBe('#38')
    expect(badge()).toBe(flagged())
    // Said how old, and for a Member on production, who approves it.
    expect(items().join()).toContain('until an Owner or Admin approves it')
    expect(items().join()).toContain('since')
    // Production held is an alert: its row is toned as one, and ranks with what failed.
    expect(el.querySelector('.iii-cloud-prow-chip .cl-envchip[data-tone=alert]')?.textContent).toContain('#38')
  })

  it("a held deployment only iii cloud's list knows is a need for another project too, so the badge counts it", async () => {
    const cloud = {
      ...home.cloud,
      [`/teams/${TEAM.id}/environments/e-docs-prod/deployments`]: {
        deployments: [
          {
            id: 'dep-x',
            number: 9,
            environment_id: 'e-docs-prod',
            type: 'manual',
            status: 'needs_action',
            current: false,
            commit: { sha: 'a'.repeat(40), branch: 'main', message: 'Held' },
            triggered_by: { user_id: 'u1', api_key_id: null },
            created_at: hoursAgo(3),
            started_at: hoursAgo(3),
            finished_at: null,
            stages: [],
          },
        ],
      },
    }
    await show(quiet(), cloud)
    expect(items().some((i) => i.startsWith('docs-site · production') && i.includes('iii cloud holds #9'))).toBe(true)
    expect(homeCell('docs-site', 'production', 'now')).toBe('#9')
    expect(badge()).toBe(flagged())
  })

  it('the agent is counted for what it owns: only its own problems are "fixing"', async () => {
    const base = home.status
    const problems = base.check!.problems.map((p, i) => ({
      ...p,
      owner: i < 2 ? ('agent' as const) : ('person' as const),
    }))
    await show({ ...base, check: { ...base.check!, problems } })
    expect(text()).toContain('Your agent is fixing 2 problems.')
  })

  it("the check's need is skipped when nothing in it is the person's and the agent is at work", async () => {
    await show({ ...home.status, secrets: [] })
    // Four blocking problems, all the agent's, the agent working: no need, and the row says what the agent does.
    expect(needs()?.textContent ?? '').not.toContain('The check found')
    expect(homeCell('release-control', 'test', 'last')).toBe(
      'Agent working · Bumping the sdk and regenerating the lock',
    )
  })

  it('a Member who is the approver of nothing is told so on production; an Owner is not', async () => {
    const owner = {
      ...quiet({ running_deploys: [heldNoOrigin('e-docs-prod', 38)] }),
      connection: {
        ...home.status.connection,
        teams: home.status.connection.teams.map((t) => ({ ...t, role: 'owner' })),
      },
    }
    await show(owner)
    expect(items().join()).toContain('until you approve it')
    expect(items().join()).not.toContain('Owner or Admin approves')
    // A Member is told who can approve it.
    await show(quiet({ running_deploys: [heldNoOrigin('e-docs-prod', 38)] }))
    expect(items().join()).toContain('until an Owner or Admin approves it')
    expect(items().join()).not.toContain('until you approve it')
  })
})

describe('Needs you: the agents of every project', () => {
  const asks = (over = {}) =>
    quiet({
      agents: [
        agentRun('waiting_for_you', {
          question: 'Keep path:// for http?',
          question_source: 'agent',
          last_activity_at: hoursAgo(3),
          ...over,
        }),
      ],
    })

  it("another project's question: who asks, since when, and Answer; pressing it leaves the mini chat open", async () => {
    const h = await show(asks())
    const item = items().find((i) => i.startsWith('billing · dev'))
    // The age leads, on the name's line; the sentence under it has the whole text as its title.
    expect(item).toContain('billing · dev · asked 3 h ago')
    expect(item).toContain('Your agent asks: Keep path:// for http?')
    expect(item).toContain('Answer')
    await pressNeed(/Answer/)
    // The mini chat opens on arrival: the hand-off is marked open before the route (a phone too).
    expect(miniOpen()).toEqual({ 'ho-b': true })
    expect(h.calls.find((c) => c.id === 'iii-cloud::project::use')?.payload).toMatchObject({
      cloud_project_id: 'p-billing',
      environment_id: 'e-billing-dev',
    })
  })

  it('on a phone too: the hand-off is marked open in storage before the page changes', async () => {
    ui.narrow = true
    await show(
      quiet({
        agents: [
          agentRun('waiting_for_you', { question: 'Which?', question_source: 'agent', last_activity_at: hoursAgo(1) }),
        ],
      }),
    )
    // Another hand-off was open already: the map keeps it.
    store.set('iii-cloud:mini:open', JSON.stringify({ 'ho-old': false }))
    await pressNeed(/Answer/)
    expect(miniOpen()).toEqual({ 'ho-old': false, 'ho-b': true })
  })

  it("a need names its own project's environment while the project is still read, never the one in use", async () => {
    let answer: (v: unknown) => void = () => undefined
    const slow = new Promise((r) => {
      answer = r
    })
    const cloud = cloudAnswers(home.cloud)
    await mount(
      quiet({ agents: [agentRun('waiting_for_you', { question: 'Q?', question_source: 'agent' })] }),
      ctx({ at: 'start' }),
      {
        ...cloud,
        'iii-cloud::api': (p: Record<string, unknown>) =>
          String(p.path).includes('/p-billing/') ? slow : (cloud['iii-cloud::api'] as (p: unknown) => unknown)(p),
      },
    )
    await settle()
    const item = items().find((i) => i.startsWith('billing')) ?? ''
    expect(item).toContain('Your agent asks: Q?')
    // release-control is in use, on its test environment: that is not billing's.
    expect(item).not.toContain('· test')
    answer({ status: 200, body: home.cloud[`/teams/${ACME.id}/projects/p-billing/environments`] })
    await settle()
    expect(items().find((i) => i.startsWith('billing · dev'))).toBeTruthy()
  })

  it.each([
    ['done', () => ({ pr_open: true }), 'Your agent is done: its PR waits for you to merge', 'Merge and deploy'],
    ['stalled', () => ({ last_activity_at: minAgo(25) }), 'Your agent stopped making progress · 25 min', 'Open'],
    [
      'starting',
      () => ({ draft: true, session_id: null }),
      "Your agent hasn't started: send the message in its chat",
      'Open',
    ],
  ] as const)('%s is a need with its own words', async (state, over, said, label) => {
    await show(quiet({ agents: [agentRun(state, over())] }))
    const item = items().find((i) => i.startsWith('billing · dev')) ?? ''
    expect(item).toContain(said)
    expect(item).toContain(label)
  })

  it('a fix that is done asks for no merge once it is live, though its pull request is still open (D-180)', async () => {
    const env = quiet().project!.environment!
    const status = (pr_open?: boolean) => {
      const mine = { ...agentRun('done', { handoff_id: 'ho-mine', environment_id: env.id }), pr_open }
      return quiet({
        agent: mine,
        // As the worker lists them: a done one of the environment in use, only while its pull request waits.
        agents: pr_open === false ? [] : [mine],
        pr: { ...pr, head: 'iii-cloud/fix-production' },
        check: { ...base.check!, environment_id: env.id, commit: pr.head_sha },
        handoff_brief: {
          commit: 'f00',
          worktree: { path: '/tmp/fix', branch: 'iii-cloud/fix-production' },
        } as Status['handoff_brief'],
      })
    }
    const merges = () => items().filter((i) => i.includes('waits for you to merge'))
    await show(status(true))
    expect(merges()[0]).toContain('Your agent is done: PR #12 waits for you to merge')
    await show(status(false))
    expect(merges()).toEqual([])
  })

  it("working is the row's note, not a need; the state stays", async () => {
    await show(quiet({ agents: [agentRun('working', { note: 'Bumping the sdk', environment_id: 'e-billing-prod' })] }))
    expect(items().some((i) => i.startsWith('billing'))).toBe(false)
    expect(homeCell('billing', 'production', 'now')).toBe('#12')
    expect(homeCell('billing', 'production', 'last')).toBe('Agent working · Bumping the sdk')
    // The row that deploys keeps saying so.
    expect(homeCell('billing', 'dev', 'last')).toBe('starting the workers · 3 min so far')
  })

  it("an agent whose chat can't be read says so with a relative time; a harness without chat is a note, not a need", async () => {
    await show(
      quiet({
        agents: [agentRun('waiting_for_you', { unreachable: true, last_activity_at: minAgo(12), question: 'Q?' })],
      }),
    )
    const said = items().find((i) => i.startsWith('billing · dev')) ?? ''
    expect(said).toContain("Can't reach your agent's chat · last heard 12 min ago")
    // The need's word is "Needs you", which the panel leaves out: no "Agent." before the sentence.
    expect(said).not.toContain('Agent.')
    await show(quiet({ agents: [agentRun('working', { chat_unsupported: true, environment_id: 'e-billing-prod' })] }))
    expect(items().some((i) => i.startsWith('billing'))).toBe(false)
    expect(homeCell('billing', 'production', 'last')).toBe("This machine's harness can't show your agent's chat here")
  })

  it("a question in a chat this machine can't show leads to Open, not Answer; a finished hand-off keeps its Live line", async () => {
    await show(quiet({ agents: [agentRun('waiting_for_you', { chat_unsupported: true, question: 'Q?' })] }))
    const item = items().find((i) => i.startsWith('billing · dev')) ?? ''
    expect(item).toContain('Your agent asks: Q?')
    expect(item).toMatch(/Open$/)
    expect(item).not.toContain('Answer')
    // Done or stopped: the note about the harness is not said over the row's own line.
    await show(quiet({ agents: [agentRun('stopped', { chat_unsupported: true, environment_id: 'e-billing-prod' })] }))
    expect(text()).not.toContain("This machine's harness can't show")
    expect(homeCell('billing', 'production', 'last')).toMatch(/^a12b2b3 · /)
  })

  it('a hand-off on an environment other than the one last used is found by its environment, not its folder', async () => {
    // No folder and no cloud project, as a hand-off of another environment arrives: only the environment says whose it is.
    await show(
      quiet({
        agents: [
          agentRun('waiting_for_you', {
            question: 'Which one?',
            question_source: 'agent',
            path: undefined,
            cloud_project_id: null,
            environment_id: 'e-billing-prod',
          }),
        ],
      }),
    )
    expect(items().find((i) => i.startsWith('billing · production'))).toContain('Your agent asks: Which one?')
  })

  it("the selected environment's agent still reaches Home from a worker that sends only `agent`", async () => {
    const s = quiet({
      agent: { ...agent('waiting_for_you'), question: 'Which region?', question_source: 'agent' as const },
    })
    await show(s)
    expect(items().join()).toContain('Your agent asks: Which region?')
  })

  it("an expired sign-in keeps the agent's need", async () => {
    const s = asks()
    await show({ ...s, connection: { ...s.connection, status: 'expired', teams: s.connection.teams } })
    expect(text()).toContain('Your sign-in to iii cloud expired')
    expect(items().join()).toContain('Your agent asks: Keep path:// for http?')
  })
})

describe('Order and reading', () => {
  it('failed before held, then oldest first, once every read is in', async () => {
    const cloud = {
      ...home.cloud,
      [`/teams/${TEAM.id}/environments/e-docs-prod/deployments`]: {
        deployments: [
          {
            id: 'dep-f',
            number: 3,
            environment_id: 'e-docs-prod',
            type: 'manual',
            status: 'failed',
            current: false,
            commit: { sha: 'b'.repeat(40), branch: 'main', message: 'Broke' },
            triggered_by: { user_id: 'u1', api_key_id: null },
            created_at: hoursAgo(1),
            started_at: hoursAgo(1),
            finished_at: hoursAgo(1),
            stages: [],
          },
        ],
      },
    }
    // The held one is older, but the failure comes first.
    await show(quiet({ running_deploys: [heldNoOrigin('e-rc-test', 5)] }), cloud)
    const list = items()
    expect(list[0]).toContain('docs-site · production')
    expect(list[0]).toContain('Failed #3')
    expect(list[1]).toContain('release-control · test')
  })

  it('while a project is still read: "Reading N more projects…", and the cards keep their order', async () => {
    let answer: (v: unknown) => void = () => undefined
    const slow = new Promise((r) => {
      answer = r
    })
    const cloud = cloudAnswers(home.cloud)
    const h = await mount(quiet(), ctx({ at: 'start' }), {
      ...cloud,
      'iii-cloud::api': (p: Record<string, unknown>) =>
        String(p.path).includes('/p-billing/') ? slow : (cloud['iii-cloud::api'] as (p: unknown) => unknown)(p),
    })
    await settle()
    expect(needs()?.textContent).toContain('Reading 1 more project…')
    // Not ranked yet: the order of the places (the project in use, then the recent ones, newest first).
    expect(homeNames()).toEqual(['release-control', 'registry-2', 'billing', 'docs-site'])
    answer({ status: 200, body: home.cloud[`/teams/${ACME.id}/projects/p-billing/environments`] })
    await settle()
    void h
    expect(text()).not.toContain('Reading')
    // Ranked once: what deploys comes before what is quiet (release-control, quiet, keeps its place after it).
    expect(homeNames()).toEqual(['billing', 'release-control', 'registry-2', 'docs-site'])
  })

  it('there is no cap: fourteen projects are fourteen cards', async () => {
    const many = Array.from({ length: 13 }, (_, i) => ({
      ...home.status.recent_projects![0],
      path: `/home/you/workspaces/p${i}`,
      cloud_project_id: `p-${i}`,
      cloud_project_name: `p${i}`,
    }))
    await show(quiet({ recent_projects: many }))
    expect(homeNames()).toHaveLength(14)
  })
})

describe('A project never deployed', () => {
  const none = (env: string) => ({ [`/teams/${ACME.id}/environments/${env}/deployments`]: { deployments: [] } })

  it('its next step is a need once, for the project: Check <name> before its first deploy', async () => {
    // Nothing of billing is deployed, in either environment: one need, on its first environment that is not production.
    const cloud = { ...home.cloud, ...none('e-billing-dev'), ...none('e-billing-prod') }
    const h = await show(quiet(), cloud)
    const mine = items().filter((i) => i.startsWith('billing'))
    expect(mine).toHaveLength(1)
    expect(mine[0]).toContain('billing · dev')
    expect(mine[0]).toContain('Check billing before its first deploy')
    expect(homeCell('billing', 'dev', 'line')).toBe('Not deployed yet')
    await pressNeed(/Open the check/)
    expect(h.calls.some((c) => c.id === 'iii-cloud::project::use')).toBe(true)
  })

  it('a project whose production is live has no first-deploy need for its empty dev', async () => {
    // billing's dev has no deployment, but production serves #12.
    await show(quiet(), { ...home.cloud, ...none('e-billing-dev') })
    expect(items().some((i) => i.includes('before its first deploy'))).toBe(false)
  })

  it('once its check passes, the need is Deploy <name> for the first time, and it opens the deploy', async () => {
    // release-control is in use; nothing of it is deployed, and its check on test passed.
    const passed = { ...home.status.check!, problems: [], ready: true, deployable: true }
    const empty = (env: string) => ({ [`/teams/${TEAM.id}/environments/${env}/deployments`]: { deployments: [] } })
    await show(quiet({ check: passed }), { ...home.cloud, ...empty('e-rc-test'), ...empty('e-rc-prod') })
    const item = items().find((i) => i.startsWith('release-control · test')) ?? ''
    expect(item).toContain('Deploy release-control for the first time')
    expect(item).not.toContain('Check release-control before')
    expect(text()).not.toContain('Nothing needs you')
    await pressNeed(/Deploy$/)
    expect(where()).toContain('Check')
  })
})

describe('Calm', () => {
  it('draws no all-good row when nothing needs the person (C8)', async () => {
    const cloud = {
      ...home.cloud,
      [`/teams/${TEAM.id}/environments/e-rc-test/deployments`]:
        home.cloud[`/teams/${TEAM.id}/environments/e-rc-prod/deployments`],
    }
    await show(quiet(), cloud)
    expect(text()).not.toContain('Nothing needs you')
    expect(needs()).toBeNull()
  })
})
