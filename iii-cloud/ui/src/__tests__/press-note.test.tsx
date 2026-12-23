// What the press of a fix allows is said beside the button that sends it, and only that button says it was pressed: the
// worker lets the fix change its copy and send it without asking on the strength of these words.
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { FixButton } from '../FailureCard'
import { base, ENV } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/index'
import { WATCHING_AT } from '../fixtures/overview'
import { handOff } from '../handoff'
import { hubOf } from '../hub'
import { pressAllows, sendLabel } from '../model'
import { PressNote } from '../parts'
import type { Status } from '../types'
import { fakeHost } from './host'
import {
  btn,
  click,
  cloudAnswers,
  ctx,
  flush,
  mount,
  PRESS,
  root,
  TO_AUTO,
  text,
  usePage,
  withAuto,
  withProduction,
  withUnsentAuto,
} from './util'

usePage()
afterEach(() => vi.useRealTimers())

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const answer = { id: 'ho-5', marker: '[m]', delivered: true, session_id: 's-5', reused: false, asks: false }
const sentBy = (h: { calls: { id: string; payload: unknown }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => (c.payload as { pressed?: boolean }).pressed)

describe('what the press of a fix allows', () => {
  it('names the pull request only for production, where one is opened', () => {
    expect(pressAllows(withProduction(base, ENV.id, true), 'ready', ENV.id)).toBe(PRESS.production)
    expect(pressAllows(withProduction(base, ENV.id, false), 'ready', ENV.id)).toBe(PRESS.other)
  })

  it('takes an environment it does not know for production, as the worker does', () => {
    const dev = withProduction(base, ENV.id, false)
    expect(pressAllows(dev, 'ready', 'gone')).toBe(PRESS.production)
    expect(pressAllows({ ...base, project: null }, 'ready')).toBe(PRESS.production)
    const unsaid = { ...dev.project!, environment: null, environments: [{ id: ENV.id, name: 'dev' }] }
    expect(pressAllows({ ...base, project: unsaid } as unknown as Status, 'ready', ENV.id)).toBe(PRESS.production)
  })

  it('is of the agent that is there when "Do it for me" takes the request', () => {
    for (const production of [true, false]) {
      const s = withProduction(base, ENV.id, production)
      const [taken, own] = production
        ? [TO_AUTO.production(ENV.name), PRESS.production]
        : [TO_AUTO.other(ENV.name), PRESS.other]
      // The worker puts a request of the check into the one that starts, works or waits (`handoff::create`).
      for (const state of ['starting', 'working', 'waiting'] as const)
        expect(pressAllows(withAuto(s, ENV.id, state), 'ready', ENV.id)).toBe(taken)
      // Any other state, kind of agent or environment: a fix of its own begins.
      for (const state of ['waiting_for_you', 'stalled', 'done', 'stopped'] as const)
        expect(pressAllows(withAuto(s, ENV.id, state), 'ready', ENV.id)).toBe(own)
      expect(pressAllows(withAuto(s, DEV.id), 'ready', ENV.id)).toBe(own)
      const ready = withAuto(s, ENV.id)
      expect(pressAllows({ ...ready, agent: { ...ready.agent!, kind: 'ready' } }, 'ready', ENV.id)).toBe(own)
      // And a fix of a deployment, or of what is live, waits for that agent and is its own (`fix::join`).
      for (const kind of ['deploy_fix', 'live_fix'] as const)
        expect(pressAllows(withAuto(s, ENV.id), kind, ENV.id)).toBe(own)
    }
  })

  it('is only to send the message, while the one of "Do it for me" waits in its chat', () => {
    for (const production of [true, false]) {
      const s = withUnsentAuto(withProduction(base, ENV.id, production), ENV.id)
      const own = production ? PRESS.production : PRESS.other
      for (const kind of ['ready', 'pull_request'] as const) {
        expect(pressAllows(s, kind, ENV.id)).toBe('The message is in the chat. Send it to start your agent.')
        expect(sendLabel(s, kind, 'Fix it')).toBe('Open chat')
      }
      // A fix of a deployment, or of what is live, begins in its place (`fix::join`).
      for (const kind of ['deploy_fix', 'live_fix'] as const) {
        expect(pressAllows(s, kind, ENV.id)).toBe(own)
        expect(sendLabel(s, kind, 'Fix it')).toBe('Fix it')
      }
      expect(pressAllows(withUnsentAuto(s, DEV.id), 'ready', ENV.id)).toBe(own)
    }
  })

  const places = [
    ['next-failed', 'env', 'Fix with your agent'],
    ['next-failed', 'deployments', 'Ask your agent to fix it'],
    ['next-watching', 'env', 'Fix with your agent'],
  ] as const
  const each = places.flatMap((place) => [true, false].map((production) => [...place, production] as const))
  for (const [board, at, label, production] of each)
    it(`is beside the button of ${board} (${at}, ${production ? '' : 'not '}production), whose press says so`, async () => {
      vi.useFakeTimers({ toFake: ['Date'] })
      vi.setSystemTime(WATCHING_AT)
      const b = boards[board]
      const h = await mount(withProduction(b.status, DEV.id, production), ctx({ at, env: DEV.id }, 9), {
        ...cloudAnswers(b.cloud ?? {}),
        'iii-cloud::handoff': answer,
      })
      Object.assign(h.host.chat as object, { openDraft: vi.fn(), openConversation: vi.fn() })
      await settle()
      const button = btn(label)
      expect(button?.parentElement?.textContent).toContain(production ? PRESS.production : PRESS.other)
      await click(button)
      await settle()
      expect(sentBy(h)).toEqual([true])
    })

  for (const [board, at, label] of places.slice(1))
    for (const [what, waits, says] of [
      [
        'another fix is kept, and starts after the answer',
        true,
        'Answer it in the chat first. This fix starts by itself when your agent ends what it is on.',
      ],
      ['the same fix goes on from the answer', false, 'Answer it in the chat: this fix goes on from there.'],
    ] as const)
      it(`while the agent waits for the person, says so (${board}): ${what}`, async () => {
        vi.useFakeTimers({ toFake: ['Date'] })
        vi.setSystemTime(WATCHING_AT)
        const b = boards[board]
        const asks = withAuto(b.status, DEV.id, 'waiting_for_you')
        let now: Status = { ...asks, agent: { ...asks.agent!, question: 'Which one?', question_source: 'agent' } }
        const h = await mount(() => now, ctx({ at, env: DEV.id }, 9), {
          ...cloudAnswers(b.cloud ?? {}),
          'iii-cloud::handoff': { id: 'ho-5', marker: '[m]', reused: true, asks: true, waits, session_id: 's-1' },
        })
        const openConversation = vi.fn()
        Object.assign(h.host.chat as object, { openConversation })
        await settle()
        await click(btn(label))
        await settle()
        expect(openConversation).toHaveBeenCalledWith('s-1')
        expect(text()).toContain('Your agent waits for your answer')
        expect(text()).toContain(says)
        expect(text()).not.toContain('press this again')
        // Answered, there is nothing left to say of it.
        now = withAuto(now, DEV.id, 'working')
        await act(async () => void (await hubOf(h.host).refresh(false)))
        expect(text()).not.toContain(says)
      })

  it("is of the button's environment, not of the selected one", async () => {
    // `production` is selected; the failed deployment is of `dev`, and what restarts too.
    const s = { ...base, project: { ...base.project!, environments: [ENV, DEV] } }
    expect(s.project.environment?.id).toBe(ENV.id)
    const failed = boards['next-failed'].status.deploys.find((d) => d.outcome === 'failed')!
    expect(failed.environment_id).toBe(DEV.id)
    const h = fakeHost(s)
    for (const of of [{ deploy: failed }, { live: { env: DEV.id } }]) {
      await act(async () => root.render(<FixButton host={h.host} status={s} {...of} />))
      expect(text()).toContain(PRESS.other)
    }
    await act(async () => root.render(<FixButton host={h.host} status={s} live={{ env: ENV.id }} />))
    expect(text()).toContain(PRESS.production)
  })

  it('is not said where this console has no chat to start the agent in', async () => {
    await act(async () => root.render(<PressNote host={{} as Host} status={base} kind="ready" envId={ENV.id} />))
    expect(text()).toBe('')
  })
})

describe('a hand-off nobody pressed for', () => {
  it('never says it was pressed: the page started it, or the button says something else', async () => {
    for (const more of [{ auto: true }, { auto: true, pressed: true }, {}, { problems: ['p1'] }]) {
      const h = fakeHost(base, { 'iii-cloud::handoff': answer })
      await handOff(h.host, base, 'ready', undefined, undefined, undefined, more)
      expect(sentBy(h)).toEqual([undefined])
    }
  })
})
