// The page keeps working when one panel throws, and an automatic hand-off never takes the person's place.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { useLaunch } from '../asked'
import { CloudPage } from '../CloudPage'
import { agent, base } from '../fixtures/base'
import { askAgent, chatOf, handOff } from '../handoff'
import { plainMessage } from '../model'
import { WorkersTable } from '../OverviewPanels'
import { Guard } from '../parts'
import type { Health, Status } from '../types'
import { fakeHost } from './host'
import { ctx, el, flush, onClose, root, text, usePage } from './util'

usePage()

const Boom = () => {
  throw new Error('boom')
}

describe('Guard', () => {
  it('a panel that throws says so in plain words and its sibling still renders', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    await act(async () =>
      root.render(
        <>
          <Guard what="Workers">
            <Boom />
          </Guard>
          <p>sibling</p>
        </>,
      ),
    )
    quiet.mockRestore()
    expect(text()).toContain("Workers can't be shown")
    expect(text()).not.toContain('boom')
    expect(text()).toContain('sibling')
  })

  it('a /health answer without workers renders nothing and does not throw', async () => {
    const health = { status: 'healthy', checked_at: '2026-12-01T08:00:00Z' } as unknown as Health
    await act(async () => root.render(<WorkersTable health={health} machines={null} />))
    expect(el.textContent).toBe('')
  })
})

describe('automatic hand-off', () => {
  const answer = { 'iii-cloud::handoff': { id: 'h', marker: '[m]', delivered: true, session_id: 's1' } }
  const hostWith = () => {
    const h = fakeHost(base, answer)
    const openConversation = vi.fn()
    const selectConversation = vi.fn()
    const startChat = vi.fn()
    Object.assign(h.host.chat as object, { openConversation, selectConversation, startChat })
    return { h, openConversation, selectConversation, startChat }
  }

  it('opens, selects and starts no chat by itself', async () => {
    const { h, openConversation, selectConversation, startChat } = hostWith()
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    await flush()
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(true)
    expect(openConversation).not.toHaveBeenCalled()
    expect(selectConversation).not.toHaveBeenCalled()
    expect(startChat).not.toHaveBeenCalled()
  })

  it("a person's click opens the chat", async () => {
    const { h, openConversation } = hostWith()
    await handOff(h.host, base, 'ready')
    await flush()
    expect(openConversation).toHaveBeenCalledWith('s1')
  })
})

describe('the hand-off chat', () => {
  const draftHost = (compose: (r: unknown) => string) => {
    const h = fakeHost(base, { 'iii-cloud::handoff': { id: 'h', marker: '[m]' } })
    const chat = h.host.chat as unknown as Record<string, unknown>
    const calls = { compose: [] as unknown[] }
    Object.assign(chat, {
      compose: vi.fn((r: unknown) => {
        calls.compose.push(r)
        return compose(r)
      }),
      openDraft: vi.fn(() => 'd1'),
      requestWorkingDirectoryChange: vi.fn(() => true),
      startChat: vi.fn(),
      openConversation: vi.fn(),
    })
    const openScreen = vi.fn()
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = openScreen
    return { h, chat, calls, openScreen }
  }

  it('a click leaves the message in the draft, unsent, and the chat button brings that draft back', async () => {
    const { h, chat, calls } = draftHost(() => 'composed')
    await handOff(h.host, base, 'ready')
    // The person may change the model first: nothing is composed or sent, the text is the draft's own.
    expect(chat.openDraft).toHaveBeenCalledWith(expect.objectContaining({ text: expect.stringContaining('[m]') }), {
      show: true,
    })
    expect(calls.compose).toHaveLength(0)
    expect(h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload).toMatchObject({ draft: true })
    // Until a chat carries the marker the hand-off has no session: "Open chat" is the draft.
    expect(chatOf({ handoff_id: 'h', session_id: null })).toBe('d1')
  })

  it('an answer lost while the console was away starts no second chat and says to look first', async () => {
    const { h, chat, calls } = draftHost(() => 'composed')
    const iii = h.host.iii as unknown as { call: (id: string, payload: unknown) => Promise<unknown> }
    const answer = iii.call
    iii.call = (id, payload) =>
      id === 'iii-cloud::handoff'
        ? Promise.reject(
            Object.assign(new Error('The connection was lost before the answer came.'), {
              code: 'TIMEOUT',
              connectionLost: true,
            }),
          )
        : answer(id, payload)
    expect(await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })).toBe(false)
    expect(chat.openDraft).not.toHaveBeenCalled()
    expect(calls.compose).toHaveLength(0)
    // Read again: the worker knows whether it arrived.
    expect(h.calls.filter((c) => c.id === 'iii-cloud::status')).toHaveLength(1)
    // The console opens the page anew after the break: it still says so, until the person goes elsewhere.
    const Said = () => {
      const launch = useLaunch()
      return <output>{launch?.kind === 'refused' ? plainMessage(launch.error) : 'nothing'}</output>
    }
    const show = async (page: ReturnType<typeof ctx> | null) => {
      const cloud = page && <CloudPage host={h.host} panelSide="right" tabId="t" onRequestClose={onClose} {...page} />
      await act(async () =>
        root.render(
          <>
            {cloud}
            <Said />
          </>,
        ),
      )
      await flush()
      return el.querySelector('output')?.textContent
    }
    const here = ctx({ at: 'start' })
    expect(await show(here)).toContain('look before you try again')
    expect(await show(null)).toContain('look before you try again')
    expect(await show(here)).toContain('look before you try again')
    expect(await show(ctx({ at: 'setup', step: 'confirm' }, 2))).toBe('nothing')
    // The next one can start.
    iii.call = answer
    expect(await handOff(h.host, base, 'ready')).toBe(true)
  })

  it("an answer lost while the person's own words went says to look first, too", async () => {
    const { h } = draftHost(() => 'composed')
    const lost = Object.assign(new Error('The connection was lost before the answer came.'), {
      code: 'TIMEOUT',
      connectionLost: true,
    })
    const iii = h.host.iii as unknown as { call: (id: string, payload: unknown) => Promise<unknown> }
    const answer = iii.call
    iii.call = (id, payload) => (id === 'iii-cloud::handoff' ? Promise.reject(lost) : answer(id, payload))
    expect(await askAgent(h.host, base, 'why?', 'ask', { place: 'check' })).toBe(false)
    const Said = () => {
      const launch = useLaunch()
      return <>{launch?.kind === 'refused' && plainMessage(launch.error)}</>
    }
    await act(async () => root.render(<Said />))
    expect(text()).toContain('look before you try again')
  })

  it('automatic: a draft whose composer is not mounted yet gets the message once it is (retried, not dropped)', async () => {
    let n = 0
    const { h, calls } = draftHost(() => (++n < 3 ? 'unavailable' : 'composed'))
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    expect(calls.compose).toHaveLength(3)
    expect(calls.compose[2]).toMatchObject({ sessionId: 'd1', submit: true })
  })

  it('automatic: the folder move is asked again until the new chat takes it, before the message goes (the agent starts in its copy)', async () => {
    const order: string[] = []
    let moves = 0
    const { h, chat } = draftHost(() => {
      order.push('compose')
      return 'composed'
    })
    chat.requestWorkingDirectoryChange = vi.fn(() => {
      order.push('move')
      return ++moves >= 3
    })
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    expect(chat.requestWorkingDirectoryChange).toHaveBeenCalledTimes(3)
    expect(order).toEqual(['move', 'move', 'move', 'compose'])
  })

  it('automatic: the draft is not shown, the chat goes beside the page, startChat is not used', async () => {
    const { h, chat, openScreen } = draftHost(() => 'composed')
    chat.startChatWorkingDir = true
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    expect(chat.openDraft).toHaveBeenCalledWith(expect.anything(), { show: false })
    expect(openScreen).toHaveBeenCalledWith({ screen: 'chat:d1', relativeTo: 'ext:iii-cloud' })
    expect(chat.startChat).not.toHaveBeenCalled()
  })

  // Prevents: a page that says an agent is starting while its message waits unsent, or one sent into whatever chat was
  // used last.
  it('automatic: without a chat of its own the message waits, and the worker knows it', async () => {
    const asked = (h: { calls: { id: string; payload?: unknown }[] }) =>
      h.calls.find((c) => c.id === 'iii-cloud::handoff')?.payload
    for (const missing of ['openDraft', 'requestWorkingDirectoryChange']) {
      const { h, chat, calls } = draftHost(() => 'composed')
      delete chat[missing]
      await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
      expect(calls.compose).toEqual([{ text: expect.stringContaining('[m]'), beside: 'ext:iii-cloud' }])
      expect(asked(h)).toMatchObject({ draft: true })
    }
    const { h, calls } = draftHost(() => 'composed')
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    expect(calls.compose).toEqual([expect.objectContaining({ sessionId: 'd1', submit: true })])
    expect(asked(h)).not.toHaveProperty('draft')
  })

  it('a click shows the draft and places nothing beside the page', async () => {
    const { h, chat, openScreen } = draftHost(() => 'composed')
    await handOff(h.host, base, 'ready')
    expect(chat.openDraft).toHaveBeenCalledWith(expect.anything(), { show: true })
    expect(openScreen).not.toHaveBeenCalled()
  })

  const agentOn = { ...base, agent: { ...agent('working'), kind: 'ready' as const } }
  const cases: [string, Status, Record<string, unknown>][] = [
    ['one the agent is already on', agentOn, {}],
    [
      'a question the agent has open',
      base,
      { 'iii-cloud::handoff': { id: 'h', marker: 'm', asks: true, session_id: 's1' } },
    ],
    [
      'one the worker reused',
      base,
      { 'iii-cloud::handoff': { id: 'h', marker: 'm', reused: true, sent: true, session_id: 's1' } },
    ],
  ]
  for (const [name, status, answers] of cases) {
    it(`${name}: only a click opens its chat`, async () => {
      for (const auto of [true, false]) {
        const h = fakeHost(status, answers)
        const open = vi.fn()
        Object.assign(h.host.chat as object, { openConversation: open })
        await handOff(h.host, status, 'ready', undefined, undefined, undefined, { auto })
        await flush()
        expect(open).toHaveBeenCalledTimes(auto ? 0 : 1)
      }
    })
  }
})

describe('the items the person picks', () => {
  it('sends problem_ids and names a single item in the sentence', async () => {
    const st = {
      ...base,
      check: { ...base.check!, problems: [{ id: 'p1', title: 'No healthcheck' }] },
    } as unknown as Status
    const h = fakeHost(st, { 'iii-cloud::handoff': { id: 'h', marker: '[m]', delivered: true, session_id: 's1' } })
    await handOff(h.host, st, 'ready', undefined, undefined, undefined, { problems: ['p1'] })
    await flush()
    const call = h.calls.find((c) => c.id === 'iii-cloud::handoff')!
    const input = call.payload as { problem_ids?: string[]; text?: string }
    expect(input.problem_ids).toEqual(['p1'])
    expect(input.text).toContain('Fix No healthcheck for iii cloud')
    // Several: the count.
    const h2 = fakeHost(st, { 'iii-cloud::handoff': { id: 'h', marker: '[m]', delivered: true, session_id: 's1' } })
    await handOff(h2.host, st, 'ready', undefined, undefined, undefined, { problems: ['p1', 'p2', 'local_run'] })
    await flush()
    const two = h2.calls.find((c) => c.id === 'iii-cloud::handoff')!.payload as { text?: string }
    expect(two.text).toContain('Fix 3 problems for iii cloud')
    // Without items nothing is scoped.
    const h3 = fakeHost(st, { 'iii-cloud::handoff': { id: 'h', marker: '[m]', delivered: true, session_id: 's1' } })
    await handOff(h3.host, st, 'ready')
    await flush()
    expect('problem_ids' in (h3.calls.find((c) => c.id === 'iii-cloud::handoff')!.payload as object)).toBe(false)
  })

  it('reaches the worker even when a hand-off is already open', async () => {
    const on = { ...base, agent: { ...agent('working'), kind: 'ready' as const } }
    const h = fakeHost(on, {
      'iii-cloud::handoff': { id: 'h', marker: '[m]', reused: true, delivered: true, session_id: 's1' },
    })
    await handOff(h.host, on, 'ready', undefined, undefined, undefined, { problems: ['p1'] })
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(true)
  })
})

describe('automatic hand-off keeps the focus', () => {
  it('puts the focus back where the person was typing after the composer took it', async () => {
    const h = fakeHost(base, { 'iii-cloud::handoff': { id: 'h', marker: '[m]' } })
    const input = document.createElement('input')
    const composer = document.createElement('textarea')
    document.body.append(input, composer)
    input.focus()
    Object.assign(h.host.chat as object, {
      compose: vi.fn(() => {
        composer.focus()
        return 'composed'
      }),
      openDraft: vi.fn(() => 'd1'),
      requestWorkingDirectoryChange: vi.fn(() => true),
    })
    ;(h.host.panels as unknown as Record<string, unknown>).openScreen = vi.fn()
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    expect(document.activeElement).toBe(input)
    input.remove()
    composer.remove()
  })
})

describe('Try again inside the first 90 s', () => {
  it('a reused answer with no chat and nothing sent starts the chat, and its retry is not automatic', async () => {
    const h = fakeHost(base, {
      'iii-cloud::handoff': { id: 'h', marker: '[m]', reused: true, sent: false, delivered: false, session_id: null },
    })
    const compose = vi.fn(() => 'composed')
    Object.assign(h.host.chat as object, {
      compose,
      openDraft: vi.fn(() => 'd1'),
      requestWorkingDirectoryChange: vi.fn(() => true),
    })
    await handOff(h.host, base, 'ready', undefined, undefined, undefined, { auto: true })
    await flush()
    expect(compose).toHaveBeenCalledWith(
      expect.objectContaining({ text: expect.stringContaining('[m]'), submit: true }),
    )
  })
})
