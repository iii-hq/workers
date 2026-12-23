// What the press of a fix allows is said beside the button that sends it, and only that button says it was pressed: the
// worker lets the fix change its copy and send it without asking on the strength of these words.
import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { base } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/index'
import { WATCHING_AT } from '../fixtures/overview'
import { handOff } from '../handoff'
import { PRESS_ALLOWS } from '../model'
import { PressNote } from '../parts'
import { fakeHost } from './host'
import { btn, click, cloudAnswers, ctx, flush, mount, root, text, usePage } from './util'

usePage()
afterEach(() => vi.useRealTimers())

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const answer = { id: 'ho-5', marker: '[m]', delivered: true, session_id: 's-5', reused: false, asks: false }
const sentBy = (h: { calls: { id: string; payload: unknown }[] }) =>
  h.calls.filter((c) => c.id === 'iii-cloud::handoff').map((c) => (c.payload as { pressed?: boolean }).pressed)

describe('what the press of a fix allows', () => {
  it('is said in plain words', () => {
    for (const said of [
      'copy of your code',
      'runs it on this machine',
      'branch of its own',
      'pull request',
      'without asking',
      'Your CI runs on that push',
      'Nothing goes live',
    ])
      expect(PRESS_ALLOWS).toContain(said)
  })

  const places = [
    ['next-failed', 'env', 'Fix with your agent'],
    ['next-failed', 'deployments', 'Ask your agent to fix it'],
    ['next-watching', 'env', 'Fix with your agent'],
  ] as const
  for (const [board, at, label] of places)
    it(`is beside the button of ${board} (${at}), whose press says so`, async () => {
      vi.useFakeTimers({ toFake: ['Date'] })
      vi.setSystemTime(WATCHING_AT)
      const b = boards[board]
      const h = await mount(b.status, ctx({ at, env: DEV.id }, 9), {
        ...cloudAnswers(b.cloud ?? {}),
        'iii-cloud::handoff': answer,
      })
      Object.assign(h.host.chat as object, { openDraft: vi.fn(), openConversation: vi.fn() })
      await settle()
      const button = btn(label)
      expect(button?.parentElement?.textContent).toContain(PRESS_ALLOWS)
      await click(button)
      await settle()
      expect(sentBy(h)).toEqual([true])
    })

  it('is not said where this console has no chat to start the agent in', async () => {
    await act(async () => root.render(<PressNote host={{} as Host} />))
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
