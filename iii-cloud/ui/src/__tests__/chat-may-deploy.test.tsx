// The card of a check in the chat: the person lets that chat's own agent deploy to an environment that is not production.
import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { createCloudRenderer } from '../cards'
import { boards } from '../fixtures/index'
import type { AgentRun, Check, Status } from '../types'
import { fakeHost } from './host'
import { btn, click, el, flush, root, usePage } from './util'

usePage()

const from = boards['env-failed'].status
const env = { ...from.project!.environment!, name: 'dev', production: false }
const anyCheck = Object.values(boards).find((b) => b.status.check)!.status.check as Check
const check: Check = { ...anyCheck, id: 'chk-1', environment_id: env.id, ready: true }
const at = (over: Partial<Status> = {}, production = false): Status => ({
  ...from,
  project: { ...from.project!, environment: { ...env, production } },
  agent: null,
  check,
  ...over,
})
const agent = (over: Partial<AgentRun>): AgentRun => ({
  handoff_id: 'h-1',
  session_id: 's-1',
  state: 'working',
  kind: 'auto',
  started_at: '2026-12-29T20:00:00Z',
  last_activity_at: null,
  steps: 0,
  current: null,
  question: null,
  ...over,
})

async function draw(
  status: Status | (() => Status),
  { of = check, chat = true, answers = {} }: { of?: Check; chat?: boolean; answers?: Record<string, unknown> } = {},
) {
  const h = fakeHost(status, answers)
  const message: FunctionCallMessage = {
    id: 'm1',
    role: 'function-call',
    functionId: 'iii-cloud::check',
    input: {},
    output: { content: [], details: of },
    ...(chat ? { sessionId: 's-1' } : {}),
    createdAt: 0,
  }
  await act(async () => root.render(createCloudRenderer(h.host).tryRenderDisplay?.(message)))
  await flush()
  return h
}
const text = () => el.textContent ?? ''
const ALLOW = 'Let this chat deploy to dev'

describe('a chat that may deploy', () => {
  it('one press gives it to this chat, for this check, and the card then says so', async () => {
    let now = at()
    const h = await draw(() => now, {
      answers: {
        'iii-cloud::handoff': () => {
          now = at({ agent: agent({}) })
          return { id: 'h-1', marker: 'm', session_id: 's-1' }
        },
      },
    })
    expect(text()).toContain('Production stays yours.')
    await click(btn(ALLOW))
    await flush()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)).toEqual([
      { kind: 'auto', mode: 'production', check_id: 'chk-1', environment_id: env.id, session_id: 's-1' },
    ])
    expect(text()).toContain('This chat may deploy to dev until this work is done')
    expect(btn(ALLOW)).toBeFalsy()
    expect(btn('Stop')).toBeTruthy()
  })

  it('a refusal says why, and the button stays', async () => {
    const no = Object.assign(new Error('An agent is fixing something else in dev.'), { code: 'AGENT_BUSY' })
    await draw(at(), { answers: { 'iii-cloud::handoff': no } })
    await click(btn(ALLOW))
    await flush()
    expect(el.querySelector('[role=alert]')?.textContent).toBe('An agent is fixing something else in dev.')
    expect((btn(ALLOW) as HTMLButtonElement).disabled).toBe(false)
  })

  it('is not offered in production, on an old or a failed check, or where the chat is not known', async () => {
    const failed = { ...check, ready: false }
    const cases: [Status, Parameters<typeof draw>[1]][] = [
      [at({}, true), {}],
      [at({ check: { ...check, id: 'chk-2' } }), {}],
      [at({ check: failed }), { of: failed }],
      [at(), { chat: false }],
    ]
    for (const [status, more] of cases) {
      await draw(status, more)
      expect(btn(ALLOW)).toBeFalsy()
      expect(text()).not.toContain('may deploy')
    }
  })

  it('while the agent of another chat is at work there, it says so and offers nothing', async () => {
    await draw(at({ agent: agent({ session_id: 's-2' }) }))
    expect(text()).toContain('An agent in another chat is at work on dev.')
    expect(btn(ALLOW)).toBeFalsy()
  })

  it('a question in another chat holds nobody back', async () => {
    await draw(at({ agent: agent({ session_id: 's-2', kind: 'ask' }) }))
    expect(text()).not.toContain('An agent in another chat')
    expect(btn(ALLOW)).toBeTruthy()
  })

  it('when the work is done, or was stopped, it is offered again', async () => {
    for (const state of ['done', 'stopped'] as const) {
      await draw(at({ agent: agent({ state }) }))
      expect(btn(ALLOW)).toBeTruthy()
    }
    // The chat goes on with something else: what it had ended with the work.
    await draw(at({ agent: agent({ state: 'working', power_over: true }) }))
    expect(text()).not.toContain('This chat may deploy')
    expect(btn('Stop')).toBeFalsy()
    expect(btn(ALLOW)).toBeTruthy()
  })

  it("Stop stays when the newest check is the page's, and moves on with the agent's own", async () => {
    const page = { ...check, id: 'chk-2', handoff_id: null }
    await draw(at({ check: page, agent: agent({}) }))
    expect(text()).toContain('This chat may deploy to dev')
    expect(btn('Stop')).toBeTruthy()
    // The agent's own check has a card of its own in this chat.
    await draw(at({ check: { ...page, handoff_id: 'h-1' }, agent: agent({}) }))
    expect(btn('Stop')).toBeFalsy()
  })

  it('while its work is paused it does not say that it may deploy, and Stop stays', async () => {
    for (const intent of ['investigate', 'ask'] as const) {
      await draw(at({ agent: agent({ intent }) }))
      expect(text()).toContain("This chat can't deploy to dev while its work is paused.")
      expect(text()).not.toContain('may deploy')
      expect(btn('Stop')).toBeTruthy()
    }
    await draw(at({ agent: agent({ intent: 'fix' }) }))
    expect(text()).toContain('This chat may deploy to dev until this work is done')
  })
})
