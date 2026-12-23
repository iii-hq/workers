// hello-api on the Check, with simulated data: the finding is explained and investigated without a mutation, the fix
// is the agent's separate hand-off, and "fixed" becomes "Verified" only on a passed run of the checked commit.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { CheckStage } from '../CheckStage'
import { ChatPick } from '../chatContext'
import { boards } from '../fixtures'
import { passed } from '../fixtures/check'
import type { ChatContext, Check, Problem, Status } from '../types'
import { fakeHost } from './host'
import { btn, click, el, flush, root, text, usePage } from './util'

usePage()

const OLD = passed.commit
const NEW = '5b1c9d2e7f3a4b6c8d0e1f2a3b4c5d6e7f8a9b0c'
const health: Problem = {
  id: 'hello-health',
  source: 'check_here',
  code: 'HEALTHCHECK_MISSING',
  cloud_code: null,
  severity: 'block',
  owner: 'agent',
  title: 'No healthcheck',
  detail: 'Without one, a deploy is Ready even when nothing answers.',
  file: null,
  line: null,
  excerpt: null,
  fix: null,
}
const hello = (check: Partial<Check>, over: Partial<Status> = {}): Status => {
  const s = boards['deploy-passed'].status
  return {
    ...s,
    project: { ...s.project!, cloud_project: { ...s.project!.cloud_project!, name: 'hello-api' } },
    agent: null,
    handoff_brief: null,
    check: { ...passed, id: 'chk-h1', ready: false, deployable: false, problems: [health], run: null, ...check },
    ...over,
  }
}
const okRun = (commit: string, status: 200 | null) => ({
  ...passed.run!,
  id: `run-${commit}`,
  commit,
  status: 'passed' as const,
  healthcheck: status ? { path: '/hello', status } : null,
})
const answers = {
  'iii-cloud::handoff': { id: 'ho-1', marker: '[iii-cloud handoff ho-1]', session_id: 'sess-1', delivered: true },
}
const handoffs = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)

async function show(s: Status, host = fakeHost(s, answers), picks: (ChatContext | null)[] = []) {
  await act(async () =>
    root.render(
      <ChatPick.Provider value={(c) => void picks.push(c)}>
        <CheckStage host={host.host} status={s} go={() => undefined} narrow={false} />
      </ChatPick.Provider>,
    ),
  )
  await flush()
  return { ...host, picks, again: (n: Status) => show(n, host, picks) }
}
const briefOf = (s: Status) => ({
  handoff_id: 'ho-1',
  kind: 'ready' as const,
  repository: null,
  project: 'hello-api',
  worktree: null,
  checkout_path: null,
  check_id: 'chk-h1',
  commit: OLD,
  agent_problems: [
    {
      code: health.code,
      owner: 'agent' as const,
      title: health.title,
      file: null,
      line: null,
      detail: health.detail,
      fix: null,
    },
  ],
  person_problems: [],
  deploy: null,
  next_step: '',
  ...s.handoff_brief,
})

describe('hello-api: the Check, its chat and the fix', () => {
  it('lists the finding under Locks Deploy and publishes it as the chat scope', async () => {
    const h = await show(hello({}))
    expect(el.querySelector('.iii-cloud-cs-fgroup h3')?.textContent).toContain('Locks Deploy')
    expect(h.picks.at(-1)).toEqual({ place: 'check', check_id: 'chk-h1', problem_id: 'hello-health' })
  })

  it('Explain and Investigate only ask: no check, no fix hand-off', async () => {
    const h = await show(hello({}))
    const ctx = { place: 'check', check_id: 'chk-h1', problem_id: 'hello-health' }
    await click(btn('Explain'))
    await click(btn('Investigate'))
    expect(handoffs(h)).toEqual([
      expect.objectContaining({ kind: 'ask', intent: 'ask', context: ctx }),
      expect.objectContaining({ kind: 'ask', intent: 'investigate', context: ctx }),
    ])
    expect(h.calls.some((c) => c.id === 'iii-cloud::check')).toBe(false)
  })

  it('the fix button is the separate hand-off for this problem, sent in one click with where the person is', async () => {
    // With a model to take, the worker starts the fix's chat under the fix's policy: the page only opens it.
    const host = fakeHost(hello({}), {
      'iii-cloud::handoff': { id: 'ho-1', marker: 'm', delivered: true, session_id: 'sess-fix' },
    })
    const openScreen = vi.fn()
    const openDraft = vi.fn(() => 'd1')
    Object.assign(host.host.chat as object, { openDraft })
    ;(host.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    const h = await show(hello({}), host)
    await click(btn('Ask your agent to fix it'))
    await flush()
    const [made] = handoffs(h)
    expect(made).toMatchObject({
      kind: 'ready',
      problem_ids: ['hello-health'],
      context: { place: 'check', check_id: 'chk-h1', problem_id: 'hello-health' },
    })
    expect(made).not.toHaveProperty('draft')
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:sess-fix', relativeTo: 'ext:iii-cloud', reuseBeside: true })
    expect(openDraft).not.toHaveBeenCalled()
    expect(h.compose).not.toHaveBeenCalled()
  })

  it('after the fix it waits for a verified run of the new commit; an old 200 proves nothing', async () => {
    const before = hello({})
    const fixed = hello(
      { id: 'chk-h2', commit: NEW, problems: [], run: null },
      {
        handoff_brief: { ...briefOf(before), agent_problems: [] } as Status['handoff_brief'],
        check_baseline: [health],
      },
    )
    const h = await show(fixed)
    expect(text()).toContain('No healthcheck')
    expect(text()).toContain('Awaiting verification')
    expect(text()).not.toContain('Verified')

    await h.again({ ...fixed, check: { ...fixed.check!, run: okRun(OLD, 200) } })
    expect(text()).toContain('Awaiting verification')
    expect(text()).not.toContain('Verified')

    const verified = { ...fixed.check!, ready: true, deployable: true, run: okRun(NEW, 200) }
    await h.again({ ...fixed, check: verified })
    expect(text()).toContain('Verified')
    expect(text()).not.toContain('Awaiting verification')
    expect(el.querySelector('.iii-cloud-cs-found-panel')?.textContent).toContain('Verified')

    const next = { ...fixed, check: { ...fixed.check!, id: 'chk-h3', problems: [health] } }
    await h.again({
      ...next,
      checks: [{ ...verified, manifest: verified.manifest ?? null, problems: 0, handoff_id: 'ho-1' }],
    })
    expect(text()).toContain('Reopened')
    expect(text()).not.toContain('Verified')
    await h.again({
      ...next,
      checks: [{ ...verified, manifest: verified.manifest ?? null, problems: 0, handoff_id: 'unrelated' }],
    })
    expect(text()).not.toContain('Reopened')
  })
})
