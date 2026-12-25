// Next5: a failed deployment's page, from what iii cloud answers of it.
import { describe, expect, it } from 'vitest'
import { clock } from '../asked'
import { agent, ready } from '../fixtures/base'
import { boards } from '../fixtures/failed'
import type { Deploy, Status } from '../types'
import { board, btn, byText, click, cloudAnswers, ctx, el, flush, mount, text, usePage, where } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

describe('a failed deployment (Next5)', () => {
  it('of a merge that takes another environment here says that, and not that nobody checked it (D-225)', async () => {
    const b = boards['next-failed']
    const p = b.status.project as NonNullable<Status['project']>
    const failed = b.status.deploys.find((d) => d.commit.sha.startsWith('5d0e3aa')) as Deploy
    const merge = {
      ...failed,
      commit: { ...failed.commit, message: 'Merge pull request #7 from ada/iii-cloud/test\n\nAll' },
    }
    const test = { ...p.environments[0], id: 'env-test', name: 'test', branch: 'iii-cloud/test', production: false }
    const status = {
      ...b.status,
      project: { ...p, environments: [...p.environments, test] },
      deploys: b.status.deploys.map((d) => (d === failed ? merge : d)),
    }
    await mount(status, ctx(b.context), cloudAnswers(b.cloud ?? {}))
    await settle()
    expect(text()).toMatch(/5d0e3aa · started .*16:10 · the merge of #7 by bruno, which takes test to dev/)
    expect(text()).not.toContain('without a check')
  })

  it('says the cause with Failed, what it was, and where it stopped as lines with the log', async () => {
    await board('next-failed')
    await settle()
    expect(el.querySelector('.iii-cloud-cs-verdict > span')?.textContent).toBe('The workers did not become ready')
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('Failed')
    const t = text()
    expect(t).toContain('dev still serves #7. Nothing changed for your users.')
    expect(t).toMatch(/5d0e3aa · started .*16:10 · a push to GitHub by bruno · deployed without a check/)
    // Where it stopped: the same lines as a plain failure, the failed one open with its log.
    const lines = [...el.querySelectorAll('.iii-cloud-cs-cline')].map((l) => l.textContent)
    expect(lines).toEqual([
      'Plan3 s',
      'Build2 min 1 s',
      'Database and secrets5 s',
      'Workers10 of 11 upfailed · 1 min 5 s',
      "AddressDidn't runnot run",
    ])
    expect(el.querySelector('pre.iii-cloud-log')?.textContent).toContain('REDIS_URL is not set')
    expect(btn('Fix with your agent')).not.toBeNull()
    expect(byText('a', 'Full log in iii cloud')).not.toBeUndefined()
  })

  it('asks iii cloud only for what it answers, and warns of nothing when nothing is missing (D-101)', async () => {
    const h = await board('next-failed')
    await settle()
    // iii cloud took this route away: it answers 404 to whoever still asks.
    expect(h.calls.filter((c) => String(c.payload?.path).includes('/diagnoses'))).toEqual([])
    expect(text()).not.toContain("iii cloud can't find that")
    expect(btn('Try again')).toBeNull()
  })
})

describe('a failed deployment and what came after it (D-130)', () => {
  const { status, context, cloud } = boards['next-failed']
  const [failed, serving] = status.deploys
  const T9 = new Date(Date.parse(failed.created_at) + 600_000).toISOString()
  const dep9: Deploy = { ...serving, id: 'dep-9', number: 9, created_at: T9, finished_at: T9, check_id: 'chk-fix' }
  /** The page of #8, with `after` in the environment and the agent of its fix done with it. */
  const open = async (after: Deploy[], over: Partial<Status> = {}) => {
    const check = { ...ready, id: 'chk-fix', environment_id: failed.environment_id, commit: 'f1x', checked_at: T9 }
    const done = { ...agent('done'), kind: 'deploy_fix' as const, environment_id: failed.environment_id }
    const s = { ...status, check, agent: done, deploys: [...after, ...status.deploys], ...over }
    await mount(s, ctx(context), cloudAnswers(cloud ?? {}))
    await settle()
  }
  const buttons = () => [...el.querySelectorAll('.iii-cloud-fail-actions button')].map((b) => b.textContent)

  it('fixed: says by which deployment and leads there, with no fix to ask for and no check to open', async () => {
    const check = { ...ready, environment_id: failed.environment_id, checked_at: T9, went_up: true }
    await open([{ ...dep9, fixes: [failed.id] }], { check, agent: { ...agent('done'), went_up: true } })
    expect(text()).toContain(`Fixed by #9. Live since ${clock(T9)}.`)
    expect(text()).not.toContain('still serves')
    expect(text()).not.toContain('Your agent gets these log lines')
    expect(buttons()).toEqual(["Read #8's logs", 'Retry #8'])
    expect(btn('Open the check')).toBeNull()
    await click(btn('#9'))
    expect(where()).toContain('#9')
  })

  it('live again, with no word that the fix did it: says since when, and offers no fix', async () => {
    await open([dep9], { agent: null, check: null })
    expect(text()).toContain('Live again since #9.')
    expect(text()).not.toContain('Fixed by')
    expect(buttons()).toEqual(["Read #8's logs", 'Retry #8'])
  })

  it('while its fix is deploying: the way to that deployment, and nothing to ask of the agent', async () => {
    const running = { ...dep9, status: 'in_progress' as const, outcome: 'running' as const, finished_at: null }
    await open([{ ...running, fixes: [failed.id] }], { agent: { ...agent('done'), went_up: true } })
    expect(text()).toContain('Its fix is deploying. Watch deployment #9')
    expect(btn('Fix with your agent')).toBeNull()
  })

  it('a new failure after a fix that is live offers the fix, not the check of the last one', async () => {
    const check = { ...ready, environment_id: failed.environment_id, commit: 'f1x', checked_at: T9, went_up: true }
    const went = { ...agent('done'), kind: 'deploy_fix' as const, went_up: true }
    await open([], { check, agent: went, handoff_brief: null })
    expect(buttons()).toEqual(['Fix with your agent', "Read #8's logs", 'Retry #8'])
    expect(btn('Open the check')).toBeNull()
  })

  it('a rollback fixes nothing, and neither does a fix that failed', async () => {
    const failedToo = { ...dep9, outcome: 'failed' as const, status: 'failed' as const, fixes: [failed.id] }
    await open([failedToo, { ...dep9, id: 'dep-10', number: 10, type: 'rollback' }], { agent: null, check: null })
    expect(btn('Fix with your agent')).not.toBeNull()
    expect(text()).toContain('dev still serves #7.')
  })
})

describe('the failed step where the agent fix is offered', () => {
  it('drops the "fix and push" sentence for the place of the cause, and keeps other hints', async () => {
    const { agentHint } = await import('../FailureCard')
    const hand =
      'Fix the build in your repository and push; the build log of this deployment (Logs, source Build) shows why.'
    expect(agentHint(hand, ['error: x'])).toBe('The cause is in the lines below.')
    expect(agentHint(hand, [])).toBeNull()
    expect(agentHint('The base image timed out. Fix it and push.', [])).toBe('The base image timed out.')
    // Kept words, then where the cause is: iii cloud's "Building api failed. Fix the build … and push; …".
    expect(
      agentHint('Building api failed. Fix the build in your repository and push; the log shows why.', ['error: x']),
    ).toBe('Building api failed. The cause is in the lines below.')
    expect(agentHint('The base image timed out.', [])).toBe('The base image timed out.')
  })
})
