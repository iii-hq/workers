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
import { pressAllows } from '../model'
import { PressNote } from '../parts'
import type { Status } from '../types'
import { fakeHost } from './host'
import { btn, click, cloudAnswers, ctx, flush, mount, PRESS, root, text, usePage, withProduction } from './util'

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
    expect(pressAllows(withProduction(base, ENV.id, true), ENV.id)).toBe(PRESS.production)
    expect(pressAllows(withProduction(base, ENV.id, false), ENV.id)).toBe(PRESS.other)
  })

  it('takes an environment it does not know for production, as the worker does', () => {
    const dev = withProduction(base, ENV.id, false)
    expect(pressAllows(dev, 'gone')).toBe(PRESS.production)
    expect(pressAllows({ ...base, project: null })).toBe(PRESS.production)
    const unsaid = { ...dev.project!, environment: null, environments: [{ id: ENV.id, name: 'dev' }] }
    expect(pressAllows({ ...base, project: unsaid } as unknown as Status, ENV.id)).toBe(PRESS.production)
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
    await act(async () => root.render(<PressNote host={{} as Host} status={base} envId={ENV.id} />))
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
