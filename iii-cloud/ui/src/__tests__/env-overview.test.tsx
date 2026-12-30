// An environment's page (Env1, Env2): the next-action card, one state at a time and in a fixed order; Live now;
// and what is no longer on this page (machines, domains, restart, stop).
import { afterEach, describe, expect, it, vi } from 'vitest'
import { clock } from '../asked'
import { type Next, nextAction } from '../EnvOverview'
import { valueName, needsYou as youOf } from '../findings'
import { agent, apiPath, base, check, DEPLOY_BASE, ENV, pr, problems, ready, request, T } from '../fixtures/base'
import { DEV, devDeploys } from '../fixtures/deploys'
import { NEW_SHA } from '../fixtures/manage'
import { boards, envPageStatus } from '../fixtures/overview'
import type { FixWaits } from '../fixWaits'
import { hubOf } from '../hub'
import { appFile, withAppFile } from '../model'
import { secretsNote } from '../parts'
import type { CloudDeployment, CommitLine, Deploy, Status } from '../types'
import {
  board,
  btn,
  byText,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  mount,
  PRESS,
  PRESS_PUBLISH,
  text,
  usePage,
  where,
  withUnsentAuto,
} from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const path = where
const card = () => el.querySelector('section[aria-label=Next]')
/** The clock 30 min on: what went live in the fixtures is past its first 10 minutes, so Live now is the strip again. */
const later = () => {
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(Date.now() + 30 * 60_000)
}
afterEach(() => vi.useRealTimers())

// ---- the pure function ----

const LIVE = devDeploys[0]
const live = { id: LIVE.id, sha: LIVE.commit.sha }
type Folder = NonNullable<Status['project']>['checkout']
/** dev as the Env1 board has it (one commit to deploy), with `over` on the status and `folder` on the checkout. */
const dev = (over: Partial<Status> = {}, folder: Partial<Folder> = {}): Status => ({
  ...envPageStatus,
  ...over,
  project: { ...envPageStatus.project!, checkout: { ...envPageStatus.project!.checkout, ...folder } },
})
const clean = { not_served: [], changed_files: [] }
/** Up to date: dev serves the folder's head. */
const atHead = { id: LIVE.id, sha: NEW_SHA }
const next = (s: Status, over: Parameters<typeof nextAction>[2] = {}): Next =>
  nextAction(s, DEV.id, { live, now: Date.now(), ...over })
const deploy = (n: number, over: Partial<Deploy> = {}): Deploy => ({
  ...DEPLOY_BASE,
  id: `dep-${n}`,
  number: n,
  environment_id: DEV.id,
  commit: { sha: String(n).repeat(40).slice(0, 40), message: 'Add slow-query stats' },
  type: 'push',
  pr: null,
  approved_by_worker: false,
  checked_ready: false,
  created_at: T(3),
  ...over,
})
const failed7 = deploy(7, {
  status: 'failed',
  outcome: 'failed',
  finished_at: T(1),
  failure: {
    code: 'MIGRATION_RIGHTS',
    stage: 'config_secrets',
    worker: null,
    title: "a migration needs rights iii cloud doesn't give",
    hint: null,
    log_tail: [],
  },
})
// Started from this page (a check of its own): a push from another machine reads differently.
const running7 = deploy(7, {
  check_id: 'chk-7',
  stages: [{ name: 'workers', status: 'in_progress', detail: '2 of 3 ready', started_at: T(1), finished_at: null }],
})
const held7 = deploy(7, { status: 'needs_action' })
const passed = { ...ready, environment_id: DEV.id, commit: NEW_SHA, checked_at: T(2) }
const needsYou = {
  ...check(false, false),
  environment_id: DEV.id,
  problems: problems.filter((p) => p.owner === 'person'),
}
const agentOnly = {
  ...check(false, false),
  environment_id: DEV.id,
  problems: problems.filter((p) => p.owner === 'agent').slice(0, 2),
}

describe('the next-action card: one state for each combination of Env2', () => {
  it('after a rollback, deploying the branch says it brings back the deployment rolled away from', () => {
    const cloud = (n: number, sha: string, over = {}) =>
      ({
        id: `c${n}`,
        number: n,
        environment_id: DEV.id,
        type: 'push',
        status: 'ready',
        current: false,
        commit: { sha },
        triggered_by: { user_id: null, api_key_id: null },
        created_at: T(1),
        finished_at: T(2),
        ...over,
      }) as never
    const sha = NEW_SHA
    const n = next(dev(), {
      live: { id: 'c7', sha: 'a'.repeat(40) },
      cloud: [cloud(7, 'a'.repeat(40), { type: 'rollback', current: true }), cloud(6, sha), cloud(5, 'b'.repeat(40))],
    })
    expect(n.detail).toContain('Deploying feat/search-rank brings back deployment #6')
    expect(next(dev()).detail).not.toContain('brings back')
  })

  it('something to deploy: the folder has a commit the environment does not serve', () => {
    const n = next(dev())
    expect(n).toMatchObject({
      state: 'deploy',
      wait: true,
      primary: true,
      action: { label: 'Deploy to dev', kind: 'check' },
    })
    expect(n.title).toBe("1 commit on feat/search-rank isn't on dev · 2be71d0 Search: tweak weights")
    expect(n.detail).toBe('Nothing uncommitted in your folder. The check runs it here first, the way iii cloud will.')
  })

  it('uncommitted changes are not a deploy: they are said to stay in the folder', () => {
    expect(next(dev({}, { ...clean, changed_files: ['a.ts', 'b.ts'] })).state).toBe('current')
    expect(next(dev({}, { changed_files: ['a.ts', 'b.ts'] })).detail).toBe(
      '2 uncommitted changes stay in your folder. The check runs it here first, the way iii cloud will.',
    )
    expect(next(dev({}, { changed_files: ['a.ts'] })).detail).toBe(
      '1 uncommitted change stays in your folder. The check runs it here first, the way iii cloud will.',
    )
  })

  it('the check needs you: its title counts what only you can do, and the agent working meanwhile is said', () => {
    const n = next(dev({ check: needsYou }))
    expect(n).toMatchObject({
      state: 'you',
      wait: true,
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: DEV.id } },
    })
    expect(n.title).toBe('2 things need you before dev can get feat/search-rank')
    const meanwhile = next(dev({ check: needsYou, agent: agent('working') }))
    expect(meanwhile.state).toBe('you')
    expect(meanwhile.detail).toContain('Your agent is fixing 1 problem meanwhile.')
  })

  it('values: the card says the two measures in the two shared sentences, never "Set N values"', () => {
    const item = (name: string, over: object) =>
      ({
        name,
        need: 'required',
        default: null,
        type: 'secret',
        database: false,
        containers: ['api'],
        line: 1,
        in_cloud: 'unset',
        value: null,
        updated_at: null,
        asked: null,
        suggestions: [],
        here: 'not_needed',
        here_file: null,
        skipped: false,
        ...over,
      }) as never
    const values = {
      environment_id: DEV.id,
      environment: 'dev',
      manifest: 'worker-compose.yaml',
      read_from: 'workspace',
      cloud: 'read',
      save: 'ok',
      items: [
        item('NEEDS_CLOUD', {}),
        item('ONLY_HERE', { in_cloud: 'set', here: 'unset' }),
        item('ALSO_HERE', { in_cloud: 'set', here: 'unset' }),
      ],
    } as never
    const quiet = { ...check(false, false), environment_id: DEV.id, problems: [] }
    const n = next(dev({ check: quiet, secrets: [] }), { values })
    expect(n.detail).toContain(
      "1 value iii cloud doesn't have yet and 2 names have no value for the run on this machine",
    )
    expect(n.detail).not.toContain('Set ')
  })

  it('the agent is working and nothing needs you: a plain card with Open the check as the secondary action', () => {
    const n = next(dev({ check: agentOnly, agent: agent('working') }))
    expect(n).toMatchObject({
      state: 'agent',
      wait: false,
      primary: false,
      action: { label: 'Open the check', kind: 'go', to: { at: 'deploy', env: DEV.id } },
    })
    expect(n.title).toBe('Your agent is fixing 1 problem for dev')
    expect(n.detail).toMatch(/^Working \d+ min in a separate copy\./)
    // It began just now (D-360).
    const began = { ...agent('working')!, started_at: new Date().toISOString() }
    expect(next(dev({ check: agentOnly, agent: began })).detail).toMatch(/^Working in a separate copy\./)
  })

  it('the check passed on a commit the environment does not serve: Review and deploy', () => {
    const n = next(dev({ check: passed }))
    expect(n).toMatchObject({
      state: 'passed',
      wait: true,
      action: { label: 'Review and deploy', kind: 'go', to: { at: 'deploy', env: DEV.id } },
    })
    expect(n.title).toBe(`2be71d0 passed the check at ${clock(T(2))}`)
    expect(n.detail).toContain('It waits for you.')
  })

  it("what waits to go live says which of the person's commits it leaves out (D-194)", () => {
    const mine = { sha: 'f'.repeat(40), message: 'Prepara as ofertas' }
    const commits = [{ sha: passed.commit, message: 'Add the lock' }]
    const s = dev({ check: { ...passed, commits } })
    const at = {
      ...s,
      project: { ...s.project!, checkout: { ...s.project!.checkout, unsent: [mine, ...commits] } },
    } as Status
    const left = 'Leaves out your commit Prepara as ofertas, not on GitHub yet.'
    expect(next(at).detail).toContain(`${left} It waits for you.`)
    const fix = { title: 'Fix #8 ready', detail: 'Checked here.', commit: passed.commit } as FixWaits
    expect(nextAction(at, DEV.id, { fix }).detail).toBe(`Checked here. ${left}`)
    // The item of Needs you says it already: once, in its words, also when the folder has moved since (D-261).
    for (const own of [left, 'Leaves out your 2 commits, not on GitHub yet: Prepara as ofertas, Muda o rodapé.'])
      expect(nextAction(at, DEV.id, { fix: { ...fix, detail: `Checked here. ${own}` } }).detail).toBe(
        `Checked here. ${own}`,
      )
    // The check on the page is of another commit: what that fix has isn't known here.
    expect(nextAction(at, DEV.id, { fix: { ...fix, commit: 'c'.repeat(40) } }).detail).toBe('Checked here.')
    expect(next(s).detail).not.toContain('Leaves out')
  })

  it('a check that was deployed is no next step: what failed after it is, or nothing (D-130)', () => {
    const up = { ...passed, went_up: true }
    expect(next(dev({ check: up }, clean)).state).toBe('current')
    expect(next(dev({ check: up, deploys: [failed7, ...devDeploys] }, clean))).toMatchObject({
      state: 'failed',
      deployId: 'dep-7',
    })
    // Merged on GitHub: the worker made no deployment of it, and the branch has another commit.
    const merged = { ...pr, state: 'MERGED' as const, head_sha: passed.commit }
    const later = { ...devDeploys[0], id: 'dep-7', number: 7, created_at: T(-1) }
    expect(next(dev({ check: passed, pr: merged, deploys: [later, ...devDeploys] }, clean)).state).toBe('current')
    expect(next(dev({ check: passed, pr: merged }, clean)).state).toBe('passed')
  })

  it('a deployment is running: nothing to do, and Follow goes to that deployment (canvas Ov2)', () => {
    const n = next(dev({ deploys: [running7, ...devDeploys] }))
    expect(n).toMatchObject({
      state: 'running',
      wait: false,
      action: { label: 'Follow', kind: 'go', to: { at: 'deploy', env: DEV.id, deploy: 'dep-7' } },
    })
    expect(n.title).toMatch(new RegExp(`^Deploying ${running7.commit.sha.slice(0, 7)} to dev`))
    expect(n.detail).toContain("Nothing to do: you can leave this screen, this page tells you when it's live.")
  })

  it('a deployment iii cloud holds for approval needs you: Review it, on Review plan', () => {
    const n = next(dev({ deploys: [held7, ...devDeploys] }))
    expect(n).toMatchObject({
      state: 'held',
      wait: true,
      action: { label: 'Review it', to: { at: 'deploy', env: DEV.id, deploy: 'dep-7', review: true } },
    })
  })

  it('the last deployment failed: what failed and what still serves, the cause; its actions are the card’s own', () => {
    const n = next(dev({ deploys: [failed7, ...devDeploys] }, clean))
    expect(n).toMatchObject({ state: 'failed', wait: false, primary: true, deployId: 'dep-7' })
    expect(n.action).toBeUndefined()
    expect(n.title).toBe('#7 failed at Database and secrets; dev still serves #6')
    expect(n.detail).toBe(
      "iii cloud stopped it after 2 min: a migration needs rights iii cloud doesn't give. The last three deploys of dev took about 2 min in all.",
    )
  })

  it('secret-like files are not counted and never advised, but said by number; templates and certificates count', () => {
    const n = (files: string[]) => next(dev({}, { not_served: [], changed_files: files }), { live: atHead })
    expect(n(['.env', 'api/id_rsa', 'a.ts']).detail).toBe(
      'dev serves feat/search-rank at 2be71d0, its newest commit. 1 uncommitted change stays in your folder: commit to deploy it. 2 look like secrets and stay on this machine.',
    )
    expect(n(['.env', 'certs/app.key']).detail).toBe(
      'dev serves feat/search-rank at 2be71d0, its newest commit. Commit a change to deploy it. 2 look like secrets and stay on this machine.',
    )
    expect(n(['.env.example', 'certs/rds-ca.pem', '.env.local', 'deploy.key', '.envrc']).detail).toBe(
      'dev serves feat/search-rank at 2be71d0, its newest commit. 3 uncommitted changes stay in your folder: commit to deploy them. 2 look like secrets and stay on this machine.',
    )
    expect(secretsNote(['a.ts'])).toBeNull()
    expect(secretsNote(['.env.production'])).toBe('1 looks like a secret and stays on this machine.')
  })

  it('up to date: it says a commit is what deploys, and the way on is production (D-138)', () => {
    const s = dev({}, clean)
    const n = next(s, { live: atHead })
    expect(n).toMatchObject({ state: 'current', wait: false })
    const p = s.project as NonNullable<Status['project']>
    const prod = p.environments.find((e) => e.production)
    expect(n.action).toEqual({ label: 'Go to production', kind: 'go', to: { at: 'env', env: prod?.id } })
    expect(n.title).toBe('Nothing new to deploy to dev')
    expect(n.detail).toBe('dev serves feat/search-rank at 2be71d0, its newest commit. Commit a change to deploy it.')
  })

  it('up to date in a project with no production: the way to add it, as the review promised (D-138)', () => {
    const s = dev({}, clean)
    const p = s.project as NonNullable<Status['project']>
    const only = { ...s, project: { ...p, environments: p.environments.filter((e) => !e.production) } }
    const n = next(only, { live: atHead })
    expect(n.detail).toContain('Production comes next: add it in iii cloud')
    expect(n.action).toMatchObject({ label: 'Add production', kind: 'link' })
    expect(n.action).toHaveProperty('href', expect.stringMatching(/\/dev\/new-environment$/))
    // Production serves this very commit: there is nothing to take there.
    const same = {
      ...devDeploys[0],
      id: 'dep-p',
      environment_id: p.environments.find((e) => e.production)?.id ?? '',
      commit: { sha: atHead.sha, message: null },
    }
    expect(next({ ...s, deploys: [...s.deploys, same] }, { live: atHead }).action).toBeUndefined()
  })

  it("up to date with the agent's fixes live: it names what serves and its branch, not the folder's head or branch", () => {
    const live = { id: 'c7', sha: 'dd997f4'.padEnd(40, '0') }
    // With the folder's not-live list known, and without it (null): the same line.
    for (const not_served of [[], null]) {
      const n = next(dev({}, { not_served, changed_files: [] }), { live })
      expect(n.state).toBe('current')
      expect(n.detail).toBe('dev serves dd997f4 on dev. Commit a change to deploy it.')
    }
    // The live deployment's own branch wins over the environment's.
    const cloud = [{ id: 'c7', number: 7, commit: { sha: live.sha, branch: 'iii-cloud/dev' } }] as CloudDeployment[]
    expect(next(dev({}, clean), { live, cloud }).detail).toBe(
      'dev serves dd997f4 on iii-cloud/dev. Commit a change to deploy it.',
    )
  })

  it('not deployed yet where a pull request deploys: Open pull request #n, a link, with who merges it', () => {
    const s: Status = { ...base, deploys: [], check: null, pr: { ...pr, number: 170 } }
    const n = nextAction(s, ENV.id, { live: null })
    expect(n).toMatchObject({
      state: 'pull-request',
      wait: false,
      action: { label: 'Open pull request #170', kind: 'link', href: pr.url },
    })
    expect(n.title).toBe('Nothing is live on production yet')
    expect(n.detail).toBe("It deploys when pull request #170 into main is merged. You're allowed to merge it.")
    const role = (r: string): Status => ({
      ...s,
      connection: { ...s.connection, teams: [{ ...s.connection.teams[0], role: r }] },
    })
    expect(nextAction(role('Developer'), ENV.id, { live: null }).detail).toContain(
      "An Owner or Admin merges it; you're a Developer.",
    )
    expect(nextAction(role('Admin'), ENV.id, { live: null }).detail).toContain("You're allowed to merge it.")
  })

  it('a new environment before its first check (Ov18): the check first, run here or by the agent', () => {
    const n = next(dev({ deploys: [] }, clean), { live: null })
    expect(n).toMatchObject({
      state: 'empty',
      first: true,
      wait: true,
      primary: true,
      action: { label: 'Check now', kind: 'check' },
    })
    expect(n.title).toBe('Check registry before its first deploy')
    expect(n.detail).toBe(
      'The check reads api/worker-compose-prod.yaml, the values it needs and the build, the way iii cloud runs it. A few minutes the first time.',
    )
  })

  it('a check of the environment ends the first-check state: a failed one shows the failed-check card, not "check before its first deploy"', () => {
    const n = next(dev({ deploys: [], check: needsYou }, clean), { live: null })
    expect(n.first).toBeUndefined()
    expect(n.title).not.toContain('before its first deploy')
  })

  it('production with nothing live and nothing to deploy keeps its words: a pull request deploys it', () => {
    const s = dev({ deploys: [] }, clean)
    const prod = {
      ...s,
      project: { ...s.project!, environments: s.project!.environments.map((e) => ({ ...e, production: true })) },
    }
    const n = nextAction(prod, DEV.id, { live: null })
    expect(n).toMatchObject({ state: 'empty', action: { label: 'Open the check', kind: 'go' } })
    expect(n.first).toBeUndefined()
  })
})

describe('the next-action card: the same count and the same agent states as the Deploy screen', () => {
  it('missing required values count as one thing, the one the Deploy title counts, or no number before the read', () => {
    const person = problems.find((p) => p.owner === 'person')!
    const secrets = ['NAME_A', 'NAME_B', 'NAME_C'].map((n) => ({
      ...person,
      id: `p-${n}`,
      code: 'SECRET_MISSING',
      severity: 'block' as const,
      title: `${n} has no value`,
      detail: `See api/x.yaml:1. (at containers.api.environment.${n})`,
    }))
    const s = dev({ check: { ...needsYou, problems: secrets }, deploys: [] })
    const total = youOf(s).count
    expect(next(s).title).toMatch(new RegExp(`^${total} things? (needs|need) you`))
    // Three missing required values are ONE thing, whoever knows them, and are not rows of the list.
    expect(total).toBe(1)
    expect(youOf(s).items.flatMap((i) => valueName(i) ?? [])).toEqual([])
    expect(youOf(s).values).toHaveLength(3)
    // The read has not arrived: no number the card cannot stand behind.
    expect(next(s, { valuesPending: true }).title).toMatch(/^Things need you before dev can get /)
  })

  it('an agent that is observing is not "working": the card says what it waits for', () => {
    const n = next(dev({ agent: { ...agent('waiting'), waiting_for: 'the run here to end' } }))
    expect(n.title).toBe('Your agent waits for the run here to end')
    expect(n.detail).toContain('Waiting')
    expect(n.detail).not.toContain('Working')
  })

  it('a ready check whose agent asks something is "Ready to deploy" here too, and a pull-request hand-off\'s question is not counted', () => {
    const ask = { ...agent('waiting_for_you'), question: 'Keep path:// for http?', question_source: 'agent' as const }
    const n = next(dev({ check: { ...passed, ready: true }, agent: ask }))
    expect(n.title).toBe('Ready to deploy; your agent has a question')
    expect(n.detail).toContain('Keep path://')
    // no card shows a pull-request hand-off's question: nothing counts it
    const before = youOf(dev({ check: needsYou })).count
    expect(youOf(dev({ check: needsYou, agent: { ...ask, kind: 'pull_request' as const } })).count).toBe(before)
    expect(youOf(dev({ check: needsYou, agent: ask })).count).toBe(before + 1)
    // The card's title counts it too, once.
    expect(next(dev({ check: needsYou, agent: ask })).title).toMatch(new RegExp(`^${before + 1} things? `))
  })

  it('a question is matched against whole value names, not pieces of words', () => {
    const read = {
      environment_id: DEV.id,
      environment: 'dev',
      manifest: 'api/worker-compose-prod.yaml',
      read_from: 'workspace' as const,
      cloud: 'read' as const,
      save: 'ok' as const,
      items: [
        {
          name: 'KEY',
          need: 'required' as const,
          default: null,
          type: 'secret' as const,
          database: false,
          containers: [],
          line: 1,
          in_cloud: 'unset' as const,
          value: null,
          updated_at: null,
          asked: null,
          suggestions: [],
        },
      ],
    }
    const ask = (q: string) => ({ ...agent('waiting_for_you'), question: q, question_source: 'agent' as const })
    expect(youOf(dev({ check: needsYou, agent: ask('What is KEY?') }), read).asks).toBe(false)
    expect(youOf(dev({ check: needsYou, agent: ask('Is MONKEY fine?') }), read).asks).toBe(true)
  })

  it('"Your agent is fixing N problems meanwhile" only while it works, not while it waits, stalls or asks', () => {
    const needs = { ...needsYou }
    for (const state of ['waiting', 'stalled', 'waiting_for_you'] as const) {
      const ag = { ...agent(state), working_on: ['p1'], waiting_for: 'the deploy to end' }
      expect(next(dev({ check: needs, agent: ag })).detail, state).not.toContain('is fixing')
    }
    const w = { ...agent('working'), working_on: ['p1'] }
    expect(next(dev({ check: needs, agent: w })).detail).toContain('Your agent is fixing 1 problem meanwhile.')
  })

  it.each([
    'waiting_for_you',
    'stalled',
  ] as const)('an agent that is %s: the check needs you, not "Deploy to dev"', (state) => {
    const n = next(dev({ agent: agent(state) }))
    expect(n).toMatchObject({ state: 'you', action: { label: 'Open the check', kind: 'go' } })
    expect(n.title).toBe('The check for dev needs you')
  })

  it("a hand-off whose chat never started asks nothing of the person, in the worker's words or an older worker's", () => {
    const why = "The chat didn't start. Hand it off again from the page."
    for (const a of [
      { ...agent('stopped'), note: why },
      { ...agent('waiting_for_you'), question: why, question_source: 'agent' as const },
      { ...agent('stalled'), question: why },
    ]) {
      const n = next(dev({ agent: a }))
      expect(n.title).not.toMatch(/needs you|has a question/)
      expect(youOf(dev({ agent: a })).asks).toBe(false)
    }
  })

  it("a stalled agent says why when the worker did: its question is the card's detail", () => {
    const why = 'The worktree is on another branch than iii-cloud/ready-dev.'
    const n = next(dev({ agent: { ...agent('stalled'), question: why } }))
    expect(n.detail).toBe(why)
    expect(next(dev({ agent: agent('stalled') })).detail).toContain('no progress')
  })
})

describe('the next-action card: when two states apply, the first of the order wins', () => {
  it('a failed last deployment while a new check is running: the running check', () => {
    const running = { ...passed, ready: false, run: { ...ready.run!, status: 'running' as const } }
    const n = next(dev({ deploys: [failed7, ...devDeploys], check: running }, clean))
    expect(n.state).toBe('agent')
    expect(n.title).toBe('A check of dev is running')
  })

  it('what needs you beats the agent working, which beats a passed check, which beats a failed deployment', () => {
    expect(next(dev({ check: needsYou, agent: agent('working') })).state).toBe('you')
    expect(next(dev({ check: passed, agent: agent('working') })).state).toBe('agent')
    expect(next(dev({ check: passed, deploys: [failed7, ...devDeploys] })).state).toBe('passed')
    // A deployment running beats a check that needs you; a held one beats a running one.
    expect(next(dev({ deploys: [running7, ...devDeploys], check: needsYou })).state).toBe('running')
    const second = { ...running7, id: 'dep-8', number: 8 }
    expect(next(dev({ deploys: [second, held7, ...devDeploys], check: needsYou })).state).toBe('held')
    // A passed check of the very commit whose deployment failed is not offered again: the failure comes first.
    const same = { ...passed, commit: failed7.commit.sha }
    expect(next(dev({ check: same, deploys: [failed7, ...devDeploys] }, clean)).state).toBe('failed')
  })

  it('a passed check of what the environment already serves is no state: it serves everything', () => {
    expect(next(dev({ check: { ...passed, commit: LIVE.commit.sha } }, clean)).state).toBe('current')
  })

  it('a failed deployment while the folder has moved on (newer commits): deploy again', () => {
    const newer = { sha: 'f'.repeat(40), message: 'Fix the migration' }
    const same = { sha: failed7.commit.sha, message: 'Add slow-query stats' }
    const state = (not_served: { sha: string; message: string }[]) =>
      next(dev({ deploys: [failed7, ...devDeploys] }, { ...clean, not_served })).state
    // The failed commit is in the list under a newer one: the folder moved past it.
    expect(state([newer, same])).toBe('deploy')
    // It is the newest of the list: still the failure.
    expect(state([same])).toBe('failed')
    expect(state([same, newer])).toBe('failed')
    // Not in the list at all (a fix branch, a teammate's push): the failure keeps its card.
    expect(state([newer])).toBe('failed')
  })

  it('a commit of the folder that production lacks goes by a pull request: its button takes it there (R11)', () => {
    const p = base.project!
    const mine = { sha: '87a7c60'.padEnd(40, '0'), message: 'Prepare the offers' }
    const s = (head: string | null, unsent = [mine]): Status => ({
      ...base,
      check: null,
      pr: null,
      agent: null,
      project: {
        ...p,
        checkout: { ...p.checkout, changed_files: [], not_served: [mine], unsent },
        cloud_projects: [{ ...p.cloud_project!, environments: [{ ...ENV, head }] }],
      } as NonNullable<Status['project']>,
    })
    const at = (x: Status) => nextAction(x, ENV.id, { live: { id: 'x', sha: 'a'.repeat(40) } })
    for (const one of [at(s('a'.repeat(40))), at(s(null))]) {
      expect(one.title).toContain("isn't on production · 87a7c60 Prepare the offers")
      expect(one.detail).toBe(PRESS_PUBLISH('it'))
      expect(one.action).toEqual({ label: 'Publish with your agent', kind: 'publish' })
    }
    // The branch has it: a check takes it from there, as it does with nothing known.
    for (const one of [at(s(mine.sha)), at(s(null, []))])
      expect(one.action).toEqual({ label: 'Deploy to production', kind: 'check' })
  })

  it('what is live in a commit of GitHub is not offered again: the folder is told how to bring it (D-237)', () => {
    const p = base.project!
    const line = (message: string) => ({ sha: `${message.length}`.repeat(40), message })
    const [mine, before, more] = ['Set the default lead time', 'Two days', 'Add the zones'].map(line)
    const at = (live_as_another: CommitLine[], not_served: CommitLine[] = [], files: string[] = []) => {
      const checkout = { ...p.checkout, changed_files: files, not_served, live_as_another, unsent: not_served }
      const deploys = [{ ...LIVE, environment_id: ENV.id, number: 19 }]
      const s = { ...base, check: null, pr: null, agent: null, deploys, project: { ...p, checkout } } as Status
      return nextAction(s, ENV.id, { live: { id: LIVE.id, sha: '3f9dbe7'.padEnd(40, '0') } })
    }
    const one = at([mine])
    expect(one).toMatchObject({ state: 'current', wait: false, primary: false, title: 'Your commit is live in #19' })
    expect(one.action).toBeUndefined()
    expect(one.detail).toBe(
      "production serves “Set the default lead time” in 3f9dbe7, a commit from GitHub that your folder doesn't have yet. To bring it, run this there: ",
    )
    expect(one.run).toBe('git pull --no-rebase origin main')
    expect(at([mine, before]).title).toBe('Your 2 commits are live in #19')
    // A new commit over them is what goes, alone.
    const next = at([mine, before], [more])
    expect(next.title).toMatch(/^1 commit on .* isn't on production · 1313131 Add the zones$/)
    expect(next.action).toEqual({ label: 'Publish with your agent', kind: 'publish' })
    // Pulled: nothing to bring.
    expect(at([]).title).toBe('Nothing new to deploy to production')
  })

  it('a pull request beats the folder when nothing is live, and never when something is', () => {
    const s: Status = {
      ...base,
      deploys: [],
      check: null,
      pr,
      project: {
        ...base.project!,
        checkout: { ...base.project!.checkout, not_served: [{ sha: 'a'.repeat(40), message: 'Fix' }] },
      },
    }
    expect(nextAction(s, ENV.id, { live: null }).state).toBe('pull-request')
    expect(nextAction(s, ENV.id, { live: { id: 'x', sha: 'a' } }).state).toBe('deploy')
  })
})

// ---- the page ----

describe('the environment page', () => {
  it('the card, Live now, the list and its side: Env1 (canvas Env5)', async () => {
    later()
    await board('env-page')
    await settle()
    expect(card()?.textContent).toContain("1 commit on feat/search-rank isn't on dev")
    // What serves is iii cloud's deployment card (canvas Ov1); how the workers are is the Workers card under it.
    expect(el.querySelector('section[aria-label="Live now"]')).toBeNull()
    const liveNow = el.querySelector('section[aria-label="dev deployment"]')?.textContent ?? ''
    expect(liveNow).toContain('Deployment#6 · 9c04e7f')
    expect(liveNow).toContain('9c04e7fSearch: rank by stars')
    // The commit in the card is mono; "Next" is the label, not a note.
    expect(card()?.querySelector('.iii-cloud-mono')?.textContent).toBe('2be71d0')
    expect(card()?.querySelector('.iii-cloud-next-label')?.textContent).toBe('Next')
    // Something serves: its logs' counts are the strip's last cell (the machines are each group's, in Workers).
    const kpis = el.querySelector('section[aria-label="Environment"]')?.textContent ?? ''
    expect(kpis).toContain('Logs · 7 days')
    expect(kpis).toContain('6 errors')
    expect(kpis).toContain('227 warnings')
    // Logs opens the page's own Logs, warnings and errors (logs.test.tsx); only the Logs page links to the console.
    expect(byText('button', 'Logs')).toBeTruthy()
    expect(liveNow).not.toContain('Deploys from')
    expect(card()?.querySelector('.iii-cloud-next-aside')).toBeNull()
    // Under the card: the workers, then what iii cloud made beside the other environments; the secrets under the list.
    const side = (name: string) => el.querySelector(`[aria-label="${name}"]`)?.textContent ?? ''
    expect(side('Workers')).toContain('11 of 11 up')
    expect(side('Workers')).toContain('appRunning')
    expect(side('Data')).toContain('Postgres primaryShared · used by databaseReady')
    expect(side('Data')).toContain('State defaultused by stateReady')
    expect(side('Other environments')).toContain('production')
    // Activity closes the left column (canvas b03); the secrets are a tab with their count.
    expect(el.querySelector('[aria-label="Activity"] .cl-panel-foot')?.textContent).toBe(
      'The newest entries of dev: checks here and deployments.',
    )
    expect(el.querySelector('.cl-tabs')?.textContent).toContain('Secrets & variables22')
    expect(text()).not.toContain("iii cloud's console")
    // Every link to the console is a page it has: never `/<team>/<project>` and never `/variables`.
    const hrefs = [...el.querySelectorAll('a')]
      .map((a) => a.getAttribute('href') ?? '')
      .filter((h) => h.startsWith('https://cloud.iii.dev/'))
    expect(hrefs.length).toBeGreaterThan(1)
    for (const h of hrefs) {
      expect(h).not.toMatch(/\/variables$/)
      expect(h).not.toMatch(/^https:\/\/cloud\.iii\.dev\/[^/]+\/[^/]+$/)
    }
    expect(path()).toBe('Home / registry · dev')
  })

  it("Secrets & variables counts only the person's names, not iii cloud's built-ins, and none when there are none", async () => {
    const vars = (variables: object[]) =>
      mount(base, ctx({ at: 'env', env: ENV.id }), cloudAnswers({ [apiPath('/variables')]: { variables } }))
    await vars([
      { name: 'IIICLOUD_GIT_BRANCH', type: 'builtin' },
      { name: 'IIICLOUD_API_KEY', type: 'builtin' },
      { name: 'MINE', type: 'variable' },
    ])
    await settle()
    expect(el.querySelector('.cl-tabs')?.textContent).toContain('Secrets & variables1')
    await vars([{ name: 'IIICLOUD_GIT_BRANCH', type: 'builtin' }])
    await settle()
    expect(el.querySelector('.cl-tabs')?.textContent).toMatch(/Secrets & variables(?!\d)/)
  })

  it('an environment that deploys from a pull request and has nothing live says so on the Ov18 card', async () => {
    await mount(base, ctx({ at: 'env', env: ENV.id }), cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }))
    await settle()
    expect(el.querySelector('section[aria-label="Live now"]')).toBeNull()
    expect(el.querySelector('[aria-label="Deployment"]')?.textContent).toContain(
      'Not deployed yetIt deploys when a pull request into main is merged.',
    )
  })

  it('nothing live, but other environments: the Ov18 card, no Visit, and the other environments listed', async () => {
    const e = { ...ENV, name: 'test', production: false, manifest: null, url: 'https://iii-test.iii.cloud' }
    const other = { ...ENV, id: 'e-prod', name: 'production', production: true }
    const s: Status = {
      ...base,
      check: { ...needsYou, environment_id: ENV.id },
      deploys: [],
      project: { ...base.project!, environment: e, environments: [e, other] },
    }
    await mount(s, ctx({ at: 'env', env: ENV.id }), cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }))
    await settle()
    expect(card()?.textContent).not.toContain('before its first deploy')
    expect(el.querySelector('section[aria-label=Deployment]')?.textContent).toContain('Not deployed yet')
    expect(byText('a', 'Visit')).toBeUndefined()
    expect(byText('a', 'Open in iii cloud')).toBeTruthy()
    expect(el.querySelector('section[aria-label="Other environments"]')?.textContent).toContain('production')
  })

  it("a new environment before its first check (Ov18): the board's four cards, no Other environments", async () => {
    const e = { ...ENV, name: 'test', production: false, manifest: null, url: null }
    const s: Status = {
      ...base,
      check: null,
      deploys: [],
      project: { ...base.project!, environment: e, environments: [e] },
    }
    const h = await mount(
      s,
      ctx({ at: 'env', env: ENV.id }),
      cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }),
    )
    await settle()
    expect(card()?.textContent).toContain('before its first deploy')
    expect(btn('Do it for me')).toBeTruthy()
    expect(btn('Check now')).toBeTruthy()
    expect(el.querySelector('section[aria-label=Deployment]')?.textContent).toContain(
      'Not deployed yetThe first deployment starts after the check passes. test deploys from',
    )
    expect(el.querySelector('section[aria-label="No workers yet"]')?.textContent).toContain(
      'They show here once test runs.',
    )
    expect(el.querySelector('section[aria-label="Other environments"]')).toBeNull()
    expect(el.querySelector('.cl-pagehead-title')?.textContent).toContain('Not deployed yet')
    await click(btn('Check now'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(true)
  })

  it('the only environment: Data is the row by itself, with no Other environments beside it (no empty half)', async () => {
    const b = boards['env-page']
    const solo: Status = { ...b.status, project: { ...b.status.project!, environments: [DEV] } }
    await mount(solo, ctx(b.context), cloudAnswers(b.cloud))
    await settle()
    expect(el.querySelector('.cl-ov-cols [aria-label="Data"]')).toBeTruthy()
    expect(el.querySelector('[aria-label="Other environments"]')).toBeNull()
  })

  it('Do it for me on a new environment reads its plan first: the whole way starts from a check (Ov18)', async () => {
    const e = { ...ENV, name: 'test', production: false, manifest: null, url: null }
    const s: Status = {
      ...base,
      check: null,
      deploys: [],
      project: { ...base.project!, environment: e, environments: [e] },
    }
    const first = { ...base.check!, id: 'ck-first', environment_id: ENV.id }
    const h = await mount(s, ctx({ at: 'env', env: ENV.id }), {
      ...cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }),
      'iii-cloud::check': first,
    })
    await settle()
    // The compose file picked when the environment was added is the one checked, then dropped.
    hubOf(h.host).setPickedManifest(ENV.id, 'api/worker-compose.staging.yaml')
    await click(btn('Do it for me'))
    // What the press is the OK for, before it (D-378).
    expect(el.querySelector('[role=dialog]')?.textContent).toContain(
      'Your agent takes test to a deploy without asking: it works in a copy of your code, pushes your commits and its changes to a branch of its own and deploys when the check passes.',
    )
    await click([...el.querySelectorAll('button')].find((b) => b.textContent?.startsWith('Just test the deploy')))
    await settle()
    const ids = h.calls.map((c) => c.id)
    const checked = h.calls.find((c) => c.id === 'iii-cloud::check')
    expect(checked?.payload).toMatchObject({
      from_page: true,
      run: false,
      manifest: 'api/worker-compose.staging.yaml',
    })
    expect(hubOf(h.host).pickedManifest(ENV.id)).toBeNull()
    expect(ids.indexOf('iii-cloud::check')).toBeLessThan(ids.indexOf('iii-cloud::handoff'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({
      kind: 'auto',
      check_id: 'ck-first',
      pressed: true,
    })
  })

  it('Do it for me whose plan read is refused hands nothing off and says why', async () => {
    const e = { ...ENV, name: 'test', production: false, manifest: null, url: null }
    const s: Status = {
      ...base,
      check: null,
      deploys: [],
      project: { ...base.project!, environment: e, environments: [e] },
    }
    const h = await mount(s, ctx({ at: 'env', env: ENV.id }), {
      ...cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }),
      'iii-cloud::check': () => Promise.reject(Object.assign(new Error('x'), { code: 'NO_COMMITS' })),
    })
    await settle()
    await click(btn('Do it for me'))
    await click([...el.querySelectorAll('button')].find((b) => b.textContent?.startsWith('Just test the deploy')))
    await settle()
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
    expect(text()).toContain('Commit something first')
  })

  it('a refused check is not lost on the way: the Deploy place shows what it said', async () => {
    const h = await board(
      'env-page',
      {},
      { 'iii-cloud::check': () => Promise.reject(Object.assign(new Error('x'), { code: 'NO_COMMITS' })) },
    )
    await settle()
    await click(btn('Deploy to dev'))
    await settle()
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(true)
    expect(path()).toBe('Home / registry · dev / Check')
    expect(text()).toContain('Commit something first')
  })

  it('Deploy to dev checks the compose file picked when the project was put on iii cloud', async () => {
    const h = await board('env-page')
    hubOf(h.host).setPickedManifest(envPageStatus.project!.environment!.id, 'worker-compose-picked.yaml')
    await settle()
    await click(btn('Deploy to dev'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({
      manifest: 'worker-compose-picked.yaml',
    })
    hubOf(h.host).setPickedManifest(envPageStatus.project!.environment!.id, null)
  })

  it('Deploy to dev starts the check and goes to the Deploy place', async () => {
    const h = await board('env-page')
    await settle()
    await click(btn('Deploy to dev'))
    expect(h.calls.find((c) => c.id === 'iii-cloud::check')?.payload).toMatchObject({ run: true, from_page: true })
    expect(path()).toBe('Home / registry · dev / Check')
  })

  it.each([
    ['Open the check', { check: needsYou }, 'Home / registry · dev / Check'],
    ['Review and deploy', { check: passed }, 'Home / registry · dev / Check'],
    ['Follow', { deploys: [running7, ...devDeploys] }, 'Home / registry · dev / Check'],
  ] as [
    string,
    Partial<Status>,
    string,
  ][])('"%s" goes where Env2 says, and starts no work', async (label, over, to) => {
    const h = await mount(
      dev(over, over.deploys ? clean : {}),
      ctx({ at: 'env', env: DEV.id }),
      cloudAnswers({ [apiPath('/deployments', DEV.id)]: { deployments: [] } }),
    )
    await settle()
    await click(btn(label))
    expect(path()).toBe(to)
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(false)
  })

  it('a card that waits for you has a strong outline, one that does not a plain one, a failed one is marked', async () => {
    await board('env-page')
    expect(card()?.hasAttribute('data-wait')).toBe(true)
    await mount(dev({ deploys: [failed7, ...devDeploys] }, clean), ctx({ at: 'env', env: DEV.id }, 2), cloudAnswers({}))
    await settle()
    expect(card()?.hasAttribute('data-wait')).toBe(false)
    expect(card()?.hasAttribute('data-failed')).toBe(true)
  })

  it('no restart, stop or domain to add here; after the first 10 minutes each read is made once, never polled', async () => {
    later()
    const h = await board('env-page')
    await settle()
    for (const gone of ['Restart a group', 'Add a domain', 'Stop dev', 'Your domains', 'Change…']) {
      expect(text()).not.toContain(gone)
    }
    const reads = h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => String(c.payload?.path))
    const once = reads.filter((p) => /machines|domains|logs|resources/.test(p)).map((p) => p.split(DEV.id)[1])
    expect(once.sort()).toEqual(['/domains', '/logs/histogram', '/machines', '/machines/usage', '/resources'])
    expect(reads.some((p) => /rollback/.test(p))).toBe(false)
    // Rolling back is on this page now, as the person's action: its way is in the list, not in the console's words.
    expect(btn('Roll back to #5')).toBeTruthy()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::api::write')).toEqual([])
  })
})

describe('a page that is out of date', () => {
  it('cannot start a check or approve a deployment, but can still be read and followed', async () => {
    let down = false
    const status = () => {
      if (down) throw new Error('worker gone')
      return envPageStatus
    }
    await mount(status as unknown as Status, ctx({ at: 'env', env: DEV.id }), cloudAnswers({}))
    await settle()
    expect((btn('Deploy to dev') as HTMLButtonElement).disabled).toBe(false)
    down = true
    await click(btn('Refresh'))
    expect((btn('Deploy to dev') as HTMLButtonElement).disabled).toBe(true)
  })
})

describe("the compose file of an environment's work is the worker's answer", () => {
  it("Next and a page check name `work_file`, and the environment's own when it has none", () => {
    const x = 'api/worker-compose-cloud.yaml'
    const s = dev({ check: { ...passed, manifest: x }, work_file: x })
    expect(appFile(s)).toMatchObject({ path: x, switches: true })
    expect(withAppFile(s, { run: true })).toEqual({ run: true, manifest: x })
    const own = dev({ check: { ...passed, manifest: null }, work_file: null })
    expect(withAppFile(own).manifest).toBe(appFile(own).path)
    expect(appFile(own).switches).toBe(false)
  })

  it("the newest check's file is not named again once the worker says the environment's file changed", () => {
    const x = 'api/worker-compose-cloud.yaml'
    // The person set another file in the console: the worker's answer is none, whatever the old check was of.
    const s = dev({ check: { ...passed, manifest: x }, work_file: null })
    expect(appFile(s).switches).toBe(false)
    expect(appFile(s).path).not.toBe(x)
    expect(withAppFile(s).manifest).toBe(appFile(s).path)
  })
})

describe('production on a branch iii cloud can’t deploy (canvas Env6)', () => {
  const reads = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
    h.calls.filter((c) => c.id === 'iii-cloud::api').map((c) => String(c.payload?.path))

  it('the card names what blocks a deploy, where, and the way out; the warnings stay out', async () => {
    const h = await board('env-blocked')
    await settle()
    expect(card()?.getAttribute('data-state')).toBe('blocked')
    expect(card()?.querySelector('.iii-cloud-next-title')?.textContent).toBe("main can't deploy to production")
    expect(card()?.querySelector('.iii-cloud-next-text .iii-cloud-desc')?.textContent).toBe(
      'iii cloud checked main at a9f74ad with api/worker-compose-prod.yaml: 2 problems block a deploy. They are in the repository, so they are fixed in your folder and merged into main.',
    )
    const issues = [...el.querySelectorAll('.iii-cloud-planissue')].map((r) => r.textContent)
    expect(issues).toEqual([
      'api/worker-compose-prod.lockManifest not found.fix in the repo',
      "api/worker-compose-prod.yaml:21Container http: the worker directory api/workers/http doesn't exist.fix in the repo",
    ])
    // Only a branch that deploys by pull request has this card, so its press opens one.
    expect(card()?.textContent).toContain(PRESS.production)
    // Check again is the Also card's (canvas Ov4), never the first card's header; the agent's way is the check, run here.
    expect(btn('Check again')).toBeNull()
    await click(btn('Fix with your agent'))
    // No automatic fix: nothing asks the agent but the check's own hand-off, never a bare check.
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(false)
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({ kind: 'ready' })
  })

  it('while the message of "Do it for me" is not sent, the one button leads to it, and nobody is "on it" (D-119)', async () => {
    const b = boards['env-blocked']
    const env = b.status.project!.environment!.id
    await mount(withUnsentAuto(b.status, env), ctx({ at: 'env', env }, 9), cloudAnswers(b.cloud ?? {}))
    await settle()
    const labels = [...(card()?.querySelectorAll('button') ?? [])].map((x) => x.textContent)
    expect(labels).toEqual(['Open chat'])
    expect(card()?.textContent).toContain('The message is in the chat. Send it to start your agent.')
    expect(card()?.textContent).not.toMatch(/is on it|without asking/)
  })

  it('Check again says it reads until iii cloud answers, then when it read: the same answer still shows it ran', async () => {
    const { boards } = await import('../fixtures')
    const plain = cloudAnswers(boards['env-blocked'].cloud ?? {})['iii-cloud::api']
    let slow = false
    let down = false
    let release = () => {}
    const answer = (p: Record<string, unknown>) =>
      down && String(p.path).endsWith('/plan')
        ? { status: 503, body: { code: 'CLOUD_UNREACHABLE', message: 'iii cloud did not answer.' } }
        : slow && String(p.path).endsWith('/plan')
          ? new Promise((ok) => {
              release = () => ok(plain(p))
            })
          : plain(p)
    const b = boards['env-blocked']
    const status = {
      ...b.status,
      secrets: [request('SESSION_SECRET', 'ask', 'waiting', '')],
      check: check(false, false),
    }
    await mount(status as Status, ctx({ at: 'env', env: ENV.id }), { 'iii-cloud::api': answer })
    await settle()
    const checked = /Checked \d\d:\d\d/
    expect(text()).toMatch(checked)
    slow = true
    await click(btn('Check again'))
    expect((btn('Checking…') as HTMLButtonElement).disabled).toBe(true)
    expect(text()).not.toMatch(checked)
    release()
    await settle()
    expect((btn('Check again') as HTMLButtonElement).disabled).toBe(false)
    expect(text()).toMatch(checked)
    // A read that fails says so: the issues shown are the last answer, not a new one.
    down = true
    await click(btn('Check again'))
    await settle()
    expect(text()).toContain("Couldn't check again: Couldn't reach iii cloud from this machine. Check your connection.")
    expect(text()).not.toMatch(checked)
    expect((btn('Check again') as HTMLButtonElement).disabled).toBe(false)
  })

  it('nothing serves it: no health, machines or logs are read; Activity says what happened to it, and to it only', async () => {
    // iii cloud filters by environment (`?environment=`); the page asks and shows what it gets.
    const { boards } = await import('../fixtures')
    const cloud = boards['env-blocked'].cloud ?? {}
    const key = Object.keys(cloud).find((k) => k.endsWith('/activity')) ?? ''
    const all = cloud[key] as { entries: { environment_id: string }[]; next_cursor: null }
    const h = await board(
      'env-blocked',
      {},
      cloudAnswers({
        ...cloud,
        [`${key}?environment=${ENV.id}`]: { ...all, entries: all.entries.filter((e) => e.environment_id === ENV.id) },
      }),
    )
    await settle()
    expect(
      reads(h).some((p) => p.endsWith('/activity')) &&
        h.calls.some((c) => (c.payload?.query as { environment?: string } | undefined)?.environment === ENV.id),
    ).toBe(true)
    expect(reads(h).filter((p) => /\/(health|machines|logs)/.test(p))).toEqual([])
    expect(el.querySelector('[aria-label="Deployment"]')?.textContent).toContain(
      'It deploys when a pull request into main is merged.',
    )
    // iii cloud's own log, who · what (canvas Ov5); this machine's check of production would lead it.
    const rows = [...el.querySelectorAll('[aria-label="Activity"] li')].map((r) => [
      r.querySelector('.cl-ov-title')?.textContent,
      r.querySelector('.cl-ov-when')?.textContent?.split(' · ')[1],
    ])
    expect(rows).toEqual([
      // One entry per deployment, in its state now: #19's expiry stands for its start and its wait.
      ['Deployment #19 expired after 24 hours.', 'iii cloud'],
      ['Changed settings of production.', 'You'],
    ])
    expect(el.querySelector('[aria-label="Workers"]')).toBeNull()
  })

  it('a branch deployed from this machine is checked here: its plan is never read', async () => {
    const h = await board('env-page')
    await settle()
    expect(reads(h).filter((p) => p.endsWith('/plan'))).toEqual([])
  })
})

describe('the plan blocks the branch while something else comes first', () => {
  it('Next keeps what waits for you; what blocks main follows as Also, with Check again and no second action', async () => {
    const { boards } = await import('../fixtures')
    const b = boards['env-blocked']
    const status = {
      ...b.status,
      secrets: [request('SESSION_SECRET', 'ask', 'waiting', '')],
      check: check(false, false),
    }
    await mount(status as Status, ctx({ at: 'env', env: ENV.id }), cloudAnswers(b.cloud ?? {}))
    await settle()
    expect(el.querySelector('section[aria-label=Next]')?.getAttribute('data-state')).not.toBe('blocked')
    const also = el.querySelector('section[aria-label=Also]')
    expect(also?.getAttribute('data-state')).toBe('blocked')
    expect(also?.querySelectorAll('.iii-cloud-planissue')).toHaveLength(2)
    expect([...(also?.querySelectorAll('button') ?? [])].map((x) => x.textContent)).toEqual(['Check again'])
  })
})

describe('Activity (canvas Ov5)', () => {
  const entry = (id: string, min: number, type: string, summary: string, actor: object) => ({
    id,
    at: new Date(Date.now() - min * 60_000).toISOString(),
    type,
    summary,
    environment_id: ENV.id,
    actor,
  })
  const open = async (answer: (p: Record<string, unknown>) => unknown) => {
    const { boards } = await import('../fixtures')
    const b = boards['env-blocked']
    const plain = cloudAnswers(b.cloud ?? {})['iii-cloud::api']
    const h = await mount(b.status, ctx({ at: 'env', env: ENV.id }), {
      'iii-cloud::api': (p: Record<string, unknown>) => (String(p.path).endsWith('/activity') ? answer(p) : plain(p)),
    })
    await settle()
    return { h, b }
  }
  const panel = () => el.querySelector('[aria-label="Activity"]')

  it('asks iii cloud for this environment; names who by kind, keeps "deployment" and mono shas, one row per deployment', async () => {
    const asked: unknown[] = []
    await open((p) => {
      asked.push(p.query)
      return {
        status: 200,
        body: {
          next_cursor: null,
          entries: [
            entry('a1', 1, 'deployment.create', 'Started deployment #30 of a2b244d.', {
              id: null,
              name: 'ci',
              type: 'api_key',
            }),
            entry('a2', 5, 'deployment.ready', 'Deployment #29 is live.', {
              id: null,
              name: 'iii cloud',
              type: 'system',
            }),
            entry('a3', 9, 'deployment.create', 'Started deployment #29 of ddf21c1.', {
              id: null,
              name: 'iii cloud',
              type: 'system',
            }),
            entry('a4', 12, 'deployment.rollback', 'Rolled back to #28.', { id: 'u9', name: 'Dana', type: 'user' }),
          ],
        },
      }
    })
    expect(asked[0]).toEqual({ environment: ENV.id })
    const rows = [...(panel()?.querySelectorAll('li') ?? [])]
    expect(rows.map((r) => r.querySelector('.cl-ov-title')?.textContent)).toEqual([
      'Started deployment #30 of a2b244d.',
      'Deployment #29 is live.',
      'Rolled back to #28.',
    ])
    expect(rows.map((r) => r.querySelector('.cl-ov-when')?.textContent?.split(' · ')[1])).toEqual([
      'An API key',
      'iii cloud',
      'Dana',
    ])
    expect(rows[0].querySelector('.iii-cloud-mono')?.textContent).toBe('a2b244d')
    // The stamp says what it was, and how it went.
    expect(rows.map((r) => r.querySelector('.cl-stamp')?.textContent)).toEqual(['Deploy', 'Deploy', 'Rollback'])
    expect(rows[1].querySelector('.cl-stamp')?.getAttribute('data-tone')).toBe('ok')
  })

  it('loading is three skeleton rows; empty says what comes; a failed read says so, with a retry', async () => {
    await open(() => new Promise(() => undefined))
    expect(panel()?.querySelectorAll('li')).toHaveLength(3)
    expect(btn('All deployments')).toBeNull()
    await open(() => ({ status: 200, body: { entries: [], next_cursor: null } }))
    expect(panel()?.textContent).toContain('Nothing here yet: production has no checks or deployments')
    expect(panel()?.textContent).toContain('The first check of production shows here, then each deployment.')
    expect(btn('All deployments')).toBeNull()
    let down = true
    await open(() =>
      down
        ? { status: 503, body: { code: 'CLOUD_ERROR', message: 'down' } }
        : { status: 200, body: { entries: [], next_cursor: null } },
    )
    expect(panel()?.textContent).toContain('iii cloud had a problem. Try again in a moment.')
    expect(panel()?.textContent).not.toContain('Nothing here yet')
    down = false
    await click(btn('Try again'))
    await settle()
    expect(panel()?.textContent).toContain('Nothing here yet')
  })
})

describe('"Do it for me" on the Next card: every state with something to do, while no agent is at work', () => {
  const page = boards['env-page']
  const here = (s: Status) => mount(s, ctx(page.context), cloudAnswers(page.cloud ?? {}))
  const states = async (s: Status) => {
    await here(s)
    await settle()
    return [card()?.getAttribute('data-state'), !!btn('Do it for me')] as const
  }

  it('beside the deploy action, and not where nothing is new to deploy (D-112)', async () => {
    expect(await states(dev())).toEqual(['deploy', true])
    expect(card()?.querySelector('.iii-cloud-next-actions')?.textContent).toContain('Deploy to dev')
    expect(await states(dev({}, clean))).toEqual(['current', false])
    expect([...(card()?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toEqual(['Go to production'])
  })

  it('the Check number and its tab say one thing: what is live is not "not ready", nor is a plan that passed (D-138)', async () => {
    const kpi = () => el.querySelector('[aria-label="Environment"]')?.textContent
    const tab = () =>
      [...el.querySelectorAll('a, button')].map((b) => b.textContent).find((t) => t?.startsWith('Check'))
    const served = dev({}, clean).deploys.find((d) => d.outcome === 'ready')?.commit.sha ?? ''
    // The local run hasn't started: iii cloud's plan is all that was checked.
    const confirmations = { ...passed.plan.confirmations, overrides: [] }
    const plan = {
      ...passed,
      ready: false,
      deployable: true,
      run: null,
      problems: [],
      plan: { ...passed.plan, confirmations },
    }
    await here(dev({ check: plan }, clean))
    await settle()
    expect(kpi()).toContain(`${NEW_SHA.slice(0, 7)} plan passedthe local run hasn't started`)
    expect(tab()).toBe('Checkplan passed')
    // The build failed here: it says so, not that the run did not finish.
    const error = { stage: 'build', code: 'BUILD_FAILED', message: 'x', owner: 'agent' }
    const failed = { ...plan, run: { ...passed.run!, status: 'failed', error } } as Status['check']
    await mount(
      dev({ check: failed }, clean),
      ctx(page.context),
      cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }),
    )
    await settle()
    expect(kpi()).toContain('plan passedthe build failed here')
    await mount(
      dev({ check: { ...plan, commit: served } }, clean),
      ctx(page.context),
      cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }),
    )
    await settle()
    expect(kpi()).toContain(`${served.slice(0, 7)} liveNothing new to deploy`)
    expect(tab()).toBe('Checklive')
  })

  it('the Check number never says "first deploy" over a live deployment (D-112)', async () => {
    const kpi = () => el.querySelector('[aria-label="Environment"]')?.textContent
    await here({ ...dev({}, clean), check: null })
    await settle()
    expect(kpi()).toContain('Not checkedCheck before the next deploy')
    await mount(
      { ...dev({}, clean), check: null, deploys: [] },
      ctx(page.context),
      cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }),
    )
    await settle()
    expect(kpi()).toContain('Not checkedCheck before the first deploy')
  })

  it('beside the link of a pull request, and on a state with no deployment', async () => {
    const s: Status = { ...base, deploys: [], check: null, pr: { ...pr, number: 170 } }
    await mount(s, ctx({ at: 'env', env: ENV.id }), cloudAnswers({ [apiPath('/deployments')]: { deployments: [] } }))
    await settle()
    expect(card()?.getAttribute('data-state')).toBe('pull-request')
    expect(card()?.querySelector('a')?.textContent).toContain('Open pull request #170')
    expect(btn('Do it for me')).toBeTruthy()
  })

  it('on a blocked branch, but not on the "Also" card of another state', async () => {
    await board('env-blocked')
    await settle()
    expect(card()?.getAttribute('data-state')).toBe('blocked')
    expect(btn('Do it for me')).toBeTruthy()
  })

  it('not while an agent is at work, asks or waits: the card already leads to it', async () => {
    for (const a of ['working', 'waiting_for_you', 'waiting', 'stalled'] as const)
      expect((await states(dev({ agent: agent(a) })))[1]).toBe(false)
  })

  it('while a deploy-fix agent works, the Overview has its pill: the window would cover the page (D-88)', async () => {
    const working = { ...dev(), agent: { ...agent('working'), kind: 'deploy_fix' as const } } as Status
    await mount(working, ctx({ at: 'env', env: working.project?.environment?.id ?? '' }), cloudAnswers({}))
    await settle()
    expect(el.querySelector('section[aria-label="Your agent"].iii-cloud-mini')).toBeNull()
    expect(el.querySelector('.iii-cloud-mini-pill')?.textContent).toContain('Working')
  })

  it('on a failed deployment it is "Fix with your agent" alone: one agent button, not two', async () => {
    await board('env-failed')
    await settle()
    expect(card()?.getAttribute('data-state')).toBe('failed')
    expect(card()?.querySelectorAll('button')).toHaveLength(3)
    expect(btn('Do it for me')).toBeNull()
    expect(btn('Fix with your agent')).toBeTruthy()
  })
})
