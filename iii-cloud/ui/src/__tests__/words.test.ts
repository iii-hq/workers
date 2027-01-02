import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { routeFromContext } from '../route'
import { cloudRowSummary } from '../words'

const ok = (details: unknown) => ({ content: [], details })
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }

function words(name: string, input: unknown = {}, extra: Partial<FunctionCallMessage> = {}) {
  return cloudRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `iii-cloud::${name}`,
    input,
    output: ok({}),
    createdAt: 0,
    ...extra,
  })
}
const answer = (name: string, details: unknown, input: unknown = {}) => words(name, input, { output: ok(details) })

const deploy = (over: Record<string, unknown> = {}) => ({
  id: 'd12',
  number: 12,
  environment_id: 'e1',
  commit: { sha: 'abcdef1234', message: null },
  status: 'ready',
  outcome: 'ready',
  stages: [],
  error: null,
  ...over,
})
const check = (over: Record<string, unknown> = {}) => ({
  id: 'c1',
  commit: 'abcdef1234',
  environment_id: 'e1',
  ready: true,
  plan: { status: 'clean', blocking: 0 },
  problems: [],
  run: null,
  ...over,
})

describe('a deployment', () => {
  it.each([
    ['ready', {}, 'Deployment #12 is ready', undefined],
    [
      'failed',
      { status: 'failed', outcome: 'failed', failure: { title: 'The build of web failed' } },
      'Deployment #12 failed',
      true,
    ],
    ['without a route', { status: 'ready', outcome: 'no_route' }, 'Deployment #12 failed', true],
    ['held', { status: 'needs_action', outcome: 'running' }, 'Deployment #12 was held for your approval', undefined],
    [
      'blocked by its plan',
      { status: 'needs_action', outcome: 'running', error: { stage: 'validation' } },
      'Deployment #12 is blocked',
      true,
    ],
    ['on its way', { status: 'in_progress', outcome: 'running' }, 'Started deployment #12', undefined],
  ])('%s', (_, over, title, failed) => {
    const summary = answer('auto::deploy', deploy(over))
    expect(summary).toMatchObject({ title, link: { text: '#12', to: { page: 'iii-cloud' } } })
    expect(summary?.failed).toBe(failed)
  })

  it('opens as the page reads it', () => {
    const to = answer('watch', deploy())?.link?.to as { context: unknown }
    expect(routeFromContext(to.context)).toMatchObject({ at: 'env', env: 'e1', deploy: 'd12' })
  })

  it('says why it failed, and that a look is no start', () => {
    const failure = { title: 'The build of web failed' }
    expect(answer('watch', deploy({ status: 'failed', outcome: 'failed', failure }))?.subtitle).toBe(failure.title)
    expect(answer('watch', deploy({ status: 'queued', outcome: 'running' }))?.title).toBe('Checked deployment #12')
  })

  it('has the tense of the call before there is an answer, and claims none it cannot read', () => {
    const none = { output: undefined }
    expect(words('auto::deploy', {}, { ...none, running: true })).toEqual({
      title: 'Deploying to iii cloud, which in production merges its pull request',
    })
    expect(words('auto::rollback', {}, { ...none, pendingApproval: true })).toEqual({
      title: 'Roll back to an older deployment',
    })
    expect(words('deploy', { pr: 7 }, { output: denied })?.title).toBe(
      'Declined to merge pull request #7 and deploy it to iii cloud',
    )
    expect(words('deploy', {}, { output: { error: 'no' } })?.title).toBe('Failed to deploy to iii cloud')
    expect(answer('deploy', { odd: 1 })).toBeNull()
  })
})

describe('a check', () => {
  it.each([
    ['ready', {}, 'Ready to deploy', undefined],
    [
      'with problems',
      { ready: false, problems: [{ owner: 'agent' }, { owner: 'none' }] },
      'Not ready: 1 problem to solve',
      true,
    ],
    [
      'not pushed',
      { ready: false, plan: { status: 'not_pushed' } },
      "Not ready · iii cloud's plan: commit not pushed",
      true,
    ],
    [
      'still running',
      { ready: false, run: { status: 'running' } },
      'The run on this machine is still going',
      undefined,
    ],
  ])('%s', (_, over, subtitle, failed) => {
    const summary = answer('check', check(over))
    expect(summary).toMatchObject({
      title: 'Checked abcdef1 for iii cloud',
      subtitle,
      link: { text: 'abcdef1', to: { context: { at: 'deploy', env: 'e1' } } },
    })
    expect(summary?.failed).toBe(failed)
  })

  it('names the push it asks for', () => {
    expect(words('check', { push: true }, { output: undefined, pendingApproval: true })?.title).toBe(
      'Push and check the project for iii cloud',
    )
  })
})

describe('sign-in and secrets', () => {
  it('a sign-in that waits is not done, and its code stays off the row', () => {
    const summary = answer('connect', { status: 'waiting', device: { user_code: 'ABCD-1234' } })
    expect(summary?.title).toBe('Asked you to sign in to iii cloud')
    expect(JSON.stringify(summary)).not.toContain('ABCD')
    expect(answer('connect', { status: 'connected' })).toEqual({ title: 'Signed in to iii cloud' })
    expect(answer('connect', { status: 'expired' })).toMatchObject({ failed: true, subtitle: 'The sign-in ran out' })
  })

  it.each([
    ['waiting', 'Asked you for STRIPE_KEY', undefined],
    ['set', 'Asked you for STRIPE_KEY', undefined],
    ['noted', 'Marked STRIPE_KEY as not needed', undefined],
    ['failed', 'Failed to save STRIPE_KEY', true],
  ])('a secret that is %s', (state, title, failed) => {
    const summary = answer('secret', { id: 's', name: 'STRIPE_KEY', environment_id: 'e1', state })
    expect(summary?.title).toBe(title)
    expect(summary?.failed).toBe(failed)
  })

  it('shows names, never a value', () => {
    expect(words('secret', { name: 'sk_live_abc' })?.title).toBe('Asked you for a secret')
    const input = { name: 'POOL_SIZE', value: '40' }
    const act = { outcome: 'done', target: 'POOL_SIZE', value: '40', was: '20' }
    expect(answer('auto::set', { environment: 'dev', act }, input)).toEqual({
      title: 'Changed the variable POOL_SIZE on dev',
    })
    expect(answer('auto::fill', { environment: 'dev', filled: [{ name: 'A_KEY', how: 'placeholder' }] })).toEqual({
      title: 'Filled in A_KEY on dev',
      subtitle: 'A placeholder, not a real value',
    })
  })
})

describe('what an agent did or proposed', () => {
  it('a proposal is not the deed', () => {
    const deployment = { id: 'd16', number: 16 }
    const summary = answer('propose', { action: 'rollback', environment: 'dev', environment_id: 'e1', deployment })
    expect(summary).toMatchObject({
      title: 'Proposed a rollback of dev to #16',
      subtitle: 'Nothing changes until you confirm it',
      link: { text: '#16', to: { context: { at: 'env', env: 'e1', propose: { action: 'rollback', deploy: 'd16' } } } },
    })
  })

  it.each([
    ['done', 'Asked iii cloud to restart the group web on dev', undefined],
    ['not_sent', 'Failed to restart the group web on dev', true],
    ['sent', 'Restart the group web on dev', undefined],
    ['unknown', 'Restart the group web on dev', undefined],
  ])('a restart that is %s', (outcome, title, failed) => {
    const summary = answer('auto::restart', { environment: 'dev', act: { outcome } }, { group: 'web' })
    expect(summary?.title).toBe(title)
    expect(summary?.failed).toBe(failed)
  })
})

it('names and opens the environment and the logs', () => {
  expect(answer('project::use', { environment: { id: 'e1', name: 'dev' }, cloud_project: { name: 'shop' } })).toEqual({
    title: 'Switched to shop · dev',
    link: { text: 'shop · dev', to: { page: 'iii-cloud', context: { at: 'env', env: 'e1' } } },
  })
  expect(words('logs::said', { environment_id: 'e1', worker: 'web' })).toEqual({
    title: 'Read the logs of web',
    link: { text: 'the logs', to: { page: 'iii-cloud', context: { at: 'logs', env: 'e1', worker: 'web' } } },
  })
})

it('stays quiet without input and for calls it does not know', () => {
  for (const name of ['propose', 'auto::restart', 'auto::fill', 'version::file', 'handoff::progress', 'folders'])
    expect(words(name, undefined)).toBeNull()
})
