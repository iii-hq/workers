// The fix of a conversation, above the box where the person writes (D-229): the button of Needs you, and the way up.
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import setup from '../../page'
import { fixInChat } from '../FixInChat'
import type { FixStatus } from '../fixLine'
import { base, failedDeploy, ready } from '../fixtures/base'
import { EVENTS_FN } from '../model'
import type { Deploy, Status } from '../types'
import { fakeHost } from './host'
import { btn, click, el, flush, root, text, usePage } from './util'

usePage()

const LIST = 'control-plane::attention::list'
const RESPOND = 'control-plane::attention::respond'
const ENV = base.project!.environment!.id
const CHAT = 'chat-41'
const fix = (over: Partial<FixStatus> = {}): FixStatus => ({
  handoff_id: 'h41',
  session_id: CHAT,
  environment_id: ENV,
  deployment_id: 'd41',
  deployment_number: 41,
  state: 'ready',
  why: null,
  files: 2,
  commit: ready.commit,
  check_id: 'chk-41',
  checked_at: '2026-12-24T20:00:00Z',
  ...over,
})
const item = (over: Record<string, unknown> = {}, commit = ready.commit) => ({
  id: 'control-plane:fix:1',
  title: 'Fix ready · 2 files',
  description: 'Checked on this machine. Deploy it to get your change live in production.',
  subject: { type: 'fix', value: JSON.stringify({ environment: ENV, about: 'd41', commit }) },
  actions: [
    { id: 'deploy', label: 'Deploy the fix', style: 'primary' },
    { id: 'dismiss', label: 'Dismiss' },
  ],
  created_at: 1,
  ...over,
})
const stage = (name: string, status: string) => ({ name, status, detail: null, started_at: null, finished_at: null })
/** The deployment that took it: the merge made a commit of its own, and its check says whose it is. */
const deploy = (over: Partial<Deploy> = {}): Deploy => ({
  ...failedDeploy,
  id: 'd42',
  number: 42,
  environment_id: ENV,
  commit: { sha: 'f'.repeat(40), message: null },
  check_id: 'chk-41',
  status: 'in_progress',
  outcome: 'running',
  error: null,
  failure: null,
  stages: [stage('validation', 'passed'), stage('build', 'running'), stage('workers', 'pending')],
  ...over,
})
const quiet: Status = { ...base, agent: null, deploys: [], running_deploys: [] }

async function show(
  fixes: FixStatus[],
  answers: Record<string, unknown> = {},
  status: Status | (() => Status) = quiet,
) {
  const h = fakeHost(status, {
    'iii-cloud::project::status': { fixes },
    [LIST]: { items: [] },
    ...answers,
  })
  const { render: Bar } = fixInChat(h.host)
  await act(async () => root.render(<Bar sessionId={CHAT} isStreaming={false} />))
  await settle()
  return h
}
const settle = async () => {
  for (let i = 0; i < 6; i++) await flush()
}
const steps = () => [...el.querySelectorAll('.iii-cloud-fixbar-steps > i')].map((i) => i.getAttribute('data-tone'))

describe('the fix of a conversation', () => {
  it('is ready: the button of Needs you is here, one press, and its way up is followed to the end', async () => {
    let items = [item()]
    let now = quiet
    const h = await show([fix()], { [LIST]: () => ({ items }), [RESPOND]: () => ({ status: 'completed' }) }, () => now)
    expect(text()).toContain('Fix #41 ready · 2 files')
    expect(text()).toContain('Deploy it to get your change live in production.')
    items = []
    now = { ...quiet, deploys: [deploy()] }
    await click(btn('Deploy the fix'))
    await settle()
    expect(h.calls.filter((c) => c.id === RESPOND).map((c) => c.payload)).toEqual([
      { item_id: 'control-plane:fix:1', action_id: 'deploy' },
    ])
    expect(el.querySelector('[role=dialog]')).toBeNull()
    expect(btn('Deploy the fix')).toBeNull()
    expect(text()).toContain('Deploying #42')
    expect(text()).toContain('Build')
    expect(steps()).toEqual(['ok', 'live', 'edge'])
    const tell = (record: Deploy) =>
      act(async () =>
        h.handlers.get(`${EVENTS_FN}::console-test`)?.({ kind: 'deploy', id: record.id, record, rev: record.number }),
      )
    now = { ...quiet, deploys: [deploy({ status: 'ready', outcome: 'ready' })] }
    await tell(now.deploys[0])
    await settle()
    expect(text()).toContain('Fix #41 is live')
    expect(text()).toContain('In #42')
  })

  it('pressed: until the deployment is there it is on its way, and is not offered again', async () => {
    let answered = (_: unknown) => {}
    await show([fix()], { [LIST]: { items: [item()] }, [RESPOND]: () => new Promise((r) => (answered = r)) })
    await click(btn('Deploy the fix'))
    expect(btn('Deploying…')?.hasAttribute('disabled')).toBe(true)
    await act(async () => answered({ status: 'refused', message: 'main changed since the check.' }))
    await settle()
    expect(text()).toContain('main changed since the check.')
  })

  it('stopped on its way: which step, and the way to it', async () => {
    const error = { stage: 'build', worker: 'api', code: 'BUILD_FAILED', hint: '', action: null }
    const h = await show([fix()], {}, { ...quiet, deploys: [deploy({ status: 'failed', outcome: 'failed', error })] })
    expect(text()).toContain('#42 failed at Build')
    await click(btn('Open'))
    expect(h.open.mock.lastCall?.[0]).toMatchObject({
      pageId: 'iii-cloud',
      context: { at: 'env', env: ENV, deploy: 'd42' },
    })
  })

  it('goes live with another one: its button is here too', async () => {
    const other = fix({ handoff_id: 'h43', session_id: 'chat-43', deployment_number: 43, commit: 'c'.repeat(40) })
    const both = item({ actions: [{ id: 'deploy', label: 'Deploy both fixes' }] }, 'c'.repeat(40))
    await show([fix({ goes_with: 'h43' }), other], { [LIST]: { items: [both] } })
    expect(text()).toContain('Fix #43 ready')
    expect(text()).toContain('With Fix #41.')
    expect(btn('Deploy both fixes')).toBeTruthy()
  })

  it('"Do it for me": its button goes to the review, as in Needs you, and answers nothing', async () => {
    const review = item({
      title: 'Ready to deploy',
      actions: [
        {
          id: 'review',
          label: 'Review and deploy',
          open: { page_id: 'iii-cloud', context: { at: 'deploy', env: ENV } },
        },
      ],
    })
    const h = await show([fix({ deployment_id: null, deployment_number: null })], { [LIST]: { items: [review] } })
    await click(btn('Review and deploy'))
    expect(h.open.mock.lastCall?.[0]).toEqual({ pageId: 'iii-cloud', context: { at: 'deploy', env: ENV } })
    expect(h.calls.some((c) => c.id === RESPOND)).toBe(false)
  })

  it('is there wherever the console has the slot, and an older console goes without it', async () => {
    const { host } = fakeHost(quiet)
    const slot = vi.fn()
    setup({ ...host, chat: { ...host.chat, registerTurnSummary: slot } } as unknown as Host)
    expect(slot.mock.lastCall?.[0].id).toBe('iii-cloud-fix')
    expect(() => setup(host)).not.toThrow()
  })

  it('says nothing in a conversation without a fix, nor while it is at work, nor of another one', async () => {
    const h = await show([fix({ session_id: 'other' })], { [LIST]: { items: [item()] } })
    expect(el.textContent).toBe('')
    // Nor does it read what it has no use for.
    expect(new Set(h.calls.map((c) => c.id))).toEqual(new Set(['iii-cloud::project::status']))
    await show([fix({ state: 'working', commit: null })], { [LIST]: { items: [item()] } })
    expect(el.textContent).toBe('')
  })
})
