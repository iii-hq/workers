// A failed deployment's one row of actions (Next card and failure page), the restart card without a window, its Fix
// guard, its one press, a hand-off draft this tab lost, and the two sentences of the Next card that told a half-truth.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { nextAction } from '../EnvOverview'
import { apiPath, base, ENV } from '../fixtures/base'
import { found } from '../fixtures/check'
import { DEV } from '../fixtures/deploys'
import { diagnosis as view } from '../fixtures/diagnosis'
import { boards } from '../fixtures/index'
import { WATCHING_AT } from '../fixtures/overview'
import { chatOf } from '../handoff'
import type { Health, Status } from '../types'
import { board, btn, click, cloudAnswers, ctx, el, flush, mount, text, usePage } from './util'

usePage()
afterEach(() => vi.useRealTimers())

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const dialog = () => el.querySelector('[role=dialog]')
const card = () => el.querySelector('section[aria-label=Next]')
const row = (root: Element | null) => [...(root?.querySelectorAll('button') ?? [])].map((b) => b.textContent)
const diag = boards['next-diagnosis']
const names = (...n: string[]) => ({
  [apiPath('/variables', DEV.id)]: { variables: n.map((name) => ({ name, type: 'variable', status: 'set' })) },
})
const withCloud = (extra: Record<string, unknown>) => cloudAnswers({ ...diag.cloud, ...extra })
const other = () => {
  const o = structuredClone(view)
  const r = o.diagnosis?.diagnosis.result
  if (r?.kind === 'likely_cause') r.cause.text = 'search runs out of memory while it indexes.'
  return { [apiPath('/deployments/dep-8/diagnoses', DEV.id)]: o }
}

describe('one row of actions for a failed deployment', () => {
  it('a missing variable: "Set X" leads, the retry is beside it, on the failure page and on the Next card', async () => {
    await board('next-diagnosis', { ...ctx(diag.context) })
    await settle()
    const head = el.querySelector('.cl-pagehead-actions')
    expect(row(head)).toEqual(['Set REDIS_URL in dev', 'Retry #8', 'Do it for me'])
    expect(btn('Set REDIS_URL in dev')?.getAttribute('data-variant')).toBe('primary')
    expect(btn('Retry #8')?.getAttribute('data-variant')).toBe('secondary')
    await mount(diag.status, ctx({ at: 'env', env: DEV.id }, 2), withCloud({}))
    await settle()
    expect(row(card())).toEqual(['Set REDIS_URL in dev', 'Retry #8', 'Do it for me'])
  })

  it('once the variable is set the retry leads and the agent is secondary; its Retry opens the dialog', async () => {
    await board('next-diagnosis', {}, withCloud(names('REDIS_URL')))
    await settle()
    const head = el.querySelector('.cl-pagehead-actions')
    expect(row(head)).toEqual(['Retry #8', 'Fix with your agent'])
    expect(btn('Retry #8')?.getAttribute('data-variant')).toBe('primary')
    expect(btn('Fix with your agent')?.getAttribute('data-variant')).toBe('secondary')
    expect(dialog()).toBeNull()
    await click(btn('Retry #8'))
    await settle()
    expect(dialog()?.textContent).toContain('Retry')
  })

  it('another cause: the agent, the logs and the retry, as the Next card has them', async () => {
    await board('next-diagnosis', { ...ctx(diag.context) }, withCloud(other()))
    await settle()
    expect(row(el.querySelector('.cl-pagehead-actions'))).toEqual(['Fix with your agent', "Read #8's logs", 'Retry #8'])
    expect(btn('Fix with your agent')?.getAttribute('data-variant')).toBe('primary')
    await click(btn('Retry #8'))
    await settle()
    expect(dialog()).not.toBeNull()
  })
})

describe('a deployment that is the one serving', () => {
  it('leaves out "still serves" when the serving number is the failed one', async () => {
    const list = diag.cloud?.[apiPath('/deployments', DEV.id)] as { deployments: { id: string }[] }
    const self = {
      ...list,
      deployments: list.deployments.map((d) => ({ ...d, current: d.id === 'dep-8' })),
    }
    await board('next-diagnosis', {}, withCloud({ [apiPath('/deployments', DEV.id)]: self }))
    await settle()
    expect(text()).not.toContain('still serves')
    expect(text()).not.toContain('Nothing changed for your users')
  })
})

describe('the restart card has no window', () => {
  it('shows after the 10 minutes when iii cloud says a crash loop; the strip stays out', async () => {
    const watching = boards['next-watching']
    const path = apiPath('/health', DEV.id)
    const health = structuredClone(watching.cloud?.[path]) as Health
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(WATCHING_AT + 30 * 60_000)
    await board('next-watching', {}, cloudAnswers({ ...watching.cloud, [path]: health }))
    await settle()
    expect(card()?.textContent).not.toContain('keeps restarting')
    const loop = { ...health, workers: health.workers.map((w) => ({ ...w, crashloop: w.worker === 'search' })) }
    await mount(
      watching.status,
      { ...ctx({ at: 'env', env: DEV.id }, 3) },
      cloudAnswers({ ...watching.cloud, [path]: loop }),
    )
    await settle()
    expect(card()?.textContent).toContain('search keeps restarting since #6 went live')
    expect(btn('Fix with your agent')).not.toBeNull()
    expect(btn('Roll back to #5')).not.toBeNull()
    expect(el.querySelector('section[aria-label^="Watching"]')).toBeNull()
  })

  it('its Fix is the chat while the agent is already on it, and sends nothing again', async () => {
    const watching = boards['next-watching']
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(WATCHING_AT)
    const st: Status = {
      ...watching.status,
      agent: { ...base.agent!, handoff_id: 'ho-r', session_id: 's-r', state: 'working', kind: 'live_fix' },
      handoff_brief: { handoff_id: 'ho-r', kind: 'live_fix' } as Status['handoff_brief'],
    }
    const h = await mount(st, ctx({ at: 'env', env: DEV.id }, 4), cloudAnswers(watching.cloud ?? {}))
    await settle()
    expect(btn('Fix with your agent')).toBeNull()
    await click(btn('Your agent is on it'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
  })
})

describe('its Fix once the agent is done', () => {
  it('is the next action, not "Fix with your agent" again', async () => {
    const watching = boards['next-watching']
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(WATCHING_AT)
    const st: Status = {
      ...watching.status,
      agent: { ...base.agent!, handoff_id: 'ho-r', session_id: 's-r', state: 'done', kind: 'live_fix' },
      handoff_brief: { handoff_id: 'ho-r', kind: 'live_fix' } as Status['handoff_brief'],
    }
    await mount(st, ctx({ at: 'env', env: DEV.id }, 5), cloudAnswers(watching.cloud ?? {}))
    await settle()
    expect(btn('Fix with your agent')).toBeNull()
    expect(btn('Open the check')).not.toBeNull()
  })
})

describe('"Fix with your agent" is one press (D-90)', () => {
  const p = diag.status.project
  const target = { path: p?.path, cloud_project_id: p?.cloud_project?.id, environment_id: DEV.id }
  const started = { id: 'ho-5', marker: '[m]', delivered: true, session_id: 's-5', reused: false, asks: false }
  /** The console's chat, with what a draft would use: none of it may be touched. */
  const press = async (answer: unknown, status = diag.status, more = {}) => {
    const h = await mount(status, ctx({ at: 'env', env: DEV.id }, 6), {
      ...cloudAnswers({ ...diag.cloud, ...other(), ...more }),
      'iii-cloud::handoff': answer,
    })
    const chat = { openDraft: vi.fn(), openConversation: vi.fn() }
    Object.assign(h.host.chat as object, chat)
    await settle()
    await click(btn('Fix with your agent'))
    await settle()
    return { h, chat, sent: h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload) }
  }

  it('a failed deployment: the worker starts the chat on the project, and it opens; nothing waits to be sent', async () => {
    const { h, chat, sent } = await press(started)
    expect(sent).toEqual([
      { kind: 'deploy_fix', deployment_id: 'dep-8', text: expect.stringMatching(/failed at .+\. Fix it\.$/), target },
    ])
    expect(chat.openConversation).toHaveBeenCalledWith('s-5')
    expect(chat.openDraft).not.toHaveBeenCalled()
    expect(h.compose).not.toHaveBeenCalled()
  })

  it('the page says the agent is on it as soon as it is sent: the state is read again, not only waited for', async () => {
    const agentOnIt = {
      ...base.agent!,
      handoff_id: 'ho-5',
      session_id: 's-5',
      state: 'working' as const,
      kind: 'deploy_fix' as const,
    }
    let st: Status = diag.status
    const h = await mount(() => st, ctx({ at: 'env', env: DEV.id }, 6), {
      ...cloudAnswers({ ...diag.cloud, ...other() }),
      'iii-cloud::handoff': () => {
        st = {
          ...st,
          agent: agentOnIt,
          handoff_brief: {
            handoff_id: 'ho-5',
            kind: 'deploy_fix',
            agent_problems: [],
            person_problems: [],
            deploy: { id: 'dep-8', stage: null, worker: null, code: null, hint: null, log_tail: [] },
          },
        } as unknown as Status
        return started
      },
    })
    await settle()
    await click(btn('Fix with your agent'))
    await settle()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::handoff')).toHaveLength(1)
    expect(btn('Fix with your agent')).toBeNull()
    expect(btn('Your agent is on it')).toBeTruthy()
  })

  it('what is live and keeps restarting: a fix of the live app, with that worker first', async () => {
    const watching = boards['next-watching']
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(WATCHING_AT)
    const { sent } = await press(started, watching.status, watching.cloud)
    expect(sent).toEqual([
      {
        kind: 'live_fix',
        text: expect.stringContaining('search keeps restarting since #6 went live on dev.'),
        worker: 'search',
        target: {
          ...target,
          path: watching.status.project?.path,
          cloud_project_id: watching.status.project?.cloud_project?.id,
        },
      },
    ])
  })

  it('no default model: says to set one up, and Ask again sends the same fix', async () => {
    let model = false
    const answer = () => {
      if (model) return started
      throw Object.assign(new Error('This machine has no default model.'), { code: 'NO_DEFAULT_MODEL' })
    }
    const { h, chat } = await press(answer)
    expect(text()).toContain('Set up a model for your agent')
    expect(chat.openConversation).not.toHaveBeenCalled()
    model = true
    await click(btn('Ask again'))
    await settle()
    const sent = h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => c.payload)
    expect(sent).toHaveLength(2)
    expect(sent[1]).toEqual(sent[0])
    expect(chat.openConversation).toHaveBeenCalledWith('s-5')
  })

  it("a refusal is said in the worker's words, and no chat opens", async () => {
    const { chat } = await press(() => {
      throw Object.assign(new Error('#9 is live on dev, after #8.'), { code: 'ALREADY_FIXED' })
    })
    expect(text()).toContain('#9 is live on dev, after #8.')
    expect(chat.openConversation).not.toHaveBeenCalled()
  })

  it('its first turn reads: "on it", with no "Continue the fix" and no word of a question', async () => {
    const st: Status = {
      ...diag.status,
      agent: {
        ...base.agent!,
        handoff_id: 'ho-5',
        session_id: 's-5',
        state: 'working',
        kind: 'deploy_fix',
        intent: 'investigate',
        studying: true,
      },
      handoff_brief: { handoff_id: 'ho-5', kind: 'deploy_fix', deploy: { id: 'dep-8' } } as Status['handoff_brief'],
    }
    await mount(st, ctx({ at: 'env', env: DEV.id }, 7), {
      ...withCloud(other()),
      'iii-cloud::agent::feed': { lines: [], asks: [] },
    })
    await settle()
    expect(el.querySelector('.iii-cloud-mini-pill')?.textContent).toBe('Reading the failure')
    await click(btn('Your agent is on it'))
    await settle()
    expect(text()).toContain('It reads the failure first and changes nothing.')
    expect(text()).not.toContain('waits while you ask')
    expect(btn('Continue the fix')).toBeNull()
  })
})

describe('a hand-off draft this tab lost', () => {
  const lost: Status = {
    ...diag.status,
    agent: {
      handoff_id: 'ho-lost',
      session_id: null,
      state: 'starting',
      draft: true,
      kind: 'deploy_fix',
      started_at: new Date().toISOString(),
      last_activity_at: new Date().toISOString(),
      steps: 0,
      current: null,
      working_on: [],
      note: null,
      question: null,
    },
    handoff_brief: { handoff_id: 'ho-lost', kind: 'deploy_fix', deploy: { id: 'dep-8' } } as Status['handoff_brief'],
  }

  it('the bar\'s "Open it again" starts the fix itself: no second draft', async () => {
    expect(chatOf(lost.agent)).toBeNull()
    const h = await mount(lost, ctx(diag.context), {
      ...withCloud({}),
      'iii-cloud::handoff': { id: 'ho-9', marker: '[m]', delivered: true, session_id: 's-9' },
    })
    await settle()
    const bar = el.querySelector('section[aria-label="Your agent"]')
    expect(bar?.textContent).toContain('waits in a chat this tab lost')
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
    await click(btn('Open it again'))
    await settle()
    const call = h.calls.find((c) => c.id === 'iii-cloud::handoff')
    expect(call?.payload).toMatchObject({
      kind: 'deploy_fix',
      deployment_id: 'dep-8',
      target: { environment_id: DEV.id },
    })
    expect(call?.payload).not.toHaveProperty('draft')
    expect(h.compose).not.toHaveBeenCalled()
  })
})

describe('the Next card says only what is true', () => {
  const passed = { ...found, environment_id: ENV.id, ready: true }
  const st = (extra: Partial<Status>): Status => ({
    ...base,
    deploys: [],
    check: passed,
    ...extra,
  })

  it('a stale check is not offered for deploy; a fresh one is, with a date when it is not today', () => {
    expect(nextAction(st({}), ENV.id, { live: null }).state).toBe('passed')
    expect(nextAction(st({ check_stale: true }), ENV.id, { live: null }).state).not.toBe('passed')
    const old = { ...passed, checked_at: '2026-01-03T10:02:00Z' }
    expect(nextAction(st({ check: old }), ENV.id, { live: null }).title).toMatch(/ passed the check at 3 Jan$/)
    const now = { ...passed, checked_at: new Date().toISOString() }
    expect(nextAction(st({ check: now }), ENV.id, { live: null }).title).toMatch(/ passed the check at \d\d:\d\d$/)
  })
})
