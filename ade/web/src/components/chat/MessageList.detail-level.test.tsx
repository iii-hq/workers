// @vitest-environment jsdom

import { act, type ComponentProps, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type ChatDetail, saveChatDetail } from '@/lib/chat-detail'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { MessageList } from './MessageList'

const call = (
  id: string,
  over: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionCallId: `fc-${id}`,
  functionId: 'garden::water',
  description: `Water ${id}`,
  input: {},
  output: { content: [], details: {} },
  createdAt: 0,
  ...over,
})
const exits = (id: string, code: number) =>
  call(id, {
    functionId: 'shell::exec',
    output: { content: [], details: { exit_code: code } },
  })
const ask: Message = { id: 'ask', role: 'user', content: 'Go', createdAt: 0 }
const reply: Message = {
  id: 'reply',
  role: 'assistant',
  content: 'All watered.',
  stopReason: 'end',
  createdAt: 0,
}

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // jsdom scrolls nothing.
  Element.prototype.scrollTo ??= () => {}
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  localStorage.clear()
  vi.unstubAllGlobals()
})

const render = (
  messages: Message[],
  detail: ChatDetail,
  props: Partial<ComponentProps<typeof MessageList>> = {},
) =>
  act(async () => {
    saveChatDetail(detail)
    root.render(
      <StrictMode>
        <MessageList messages={messages} foldTurns={false} {...props} />
      </StrictMode>,
    )
  })
/** The calls on screen, a folded batch's hidden rows left out. */
const calls = () =>
  [...container.querySelectorAll<HTMLElement>('[data-message-id]')]
    .filter((node) => !node.closest('[aria-hidden="true"]'))
    .map((node) => node.dataset.messageId)
const lines = () => [
  ...container.querySelectorAll<HTMLButtonElement>('[data-fold-line] button'),
]
const marker = () => lines()[0] ?? null

describe('the detail level in the message list', () => {
  const batch = [ask, call('a'), exits('b', 3), call('c'), call('d'), reply]

  it('folds as before at "all", and counts a command that exited nonzero', async () => {
    await render(batch, 'all')
    expect(calls()).toEqual(['d'])
    expect(marker()).toBeNull()
    expect(container.textContent).toContain('1 failed')
  })

  it('shows every failure of a batch, unfolded', async () => {
    await render([ask, exits('a', 1), exits('b', 2), call('c'), reply], 'zen')
    expect(calls()).toEqual(['a', 'b'])
    expect(container.textContent).toContain('2 failed')
  })

  it('leaves no batch when all of it is hidden, and opens it again', async () => {
    await render([ask, call('a'), call('b'), reply], 'hide-all')
    expect(container.querySelector('[data-function-call-group]')).toBeNull()
    expect(marker()?.textContent).toBe('Show 2 hidden steps')
    await act(async () => marker()?.click())
    expect(calls()).toEqual(['a', 'b'])
    expect(marker()?.textContent).toBe('Hide 2 steps')
    await act(async () => marker()?.click())
    expect(calls()).toEqual([])
  })

  it('stops following the tail while a turn it opened runs past it', async () => {
    await render([ask, call('a'), call('b'), reply], 'zen')
    const list = container.querySelector<HTMLElement>('[data-message-list]')
    const frame = () =>
      act(
        () => new Promise<void>((done) => requestAnimationFrame(() => done())),
      )
    // Taller than its pane, and not at the end.
    Object.defineProperty(list, 'scrollHeight', {
      configurable: true,
      value: 900,
    })
    await act(async () => marker()?.click())
    await frame()
    expect(list?.dataset.tailScroll).toBe('paused')
    // Closed again, all of it fits.
    Object.defineProperty(list, 'scrollHeight', {
      configurable: true,
      value: 0,
    })
    await act(async () => marker()?.click())
    await frame()
    expect(list?.dataset.tailScroll).toBe('following')
  })

  it('follows a change of the setting at once', async () => {
    await render(batch, 'all')
    await act(async () => saveChatDetail('zen'))
    expect(calls()).toEqual(['b'])
  })

  it('opens the turn of a message a jump lands on', async () => {
    const handled = vi.fn()
    await render(batch, 'zen', {
      focusMessageId: 'c',
      onFocusMessageHandled: handled,
    })
    expect(calls()).toEqual(['a', 'b', 'c', 'd'])
    expect(handled).toHaveBeenCalled()
  })

  it('says the agent works while its call is hidden', async () => {
    const running = [ask, call('a', { running: true, output: undefined })]
    const waiting = () =>
      container
        .querySelector('[data-model-waiting][data-active="true"]')
        ?.getAttribute('aria-label')
    await render(running, 'zen', { turnVisualPhase: 'calling' })
    expect(waiting()).toBe('calling a function')
    await render(running, 'all', { turnVisualPhase: 'calling' })
    expect(waiting()).toBeUndefined()
  })

  it('keeps an approval mounted when the call before it hides', async () => {
    const held = call('b', { pendingApproval: true, output: undefined })
    const approve = () =>
      container.querySelector('[data-approval-actions] button')
    await render(
      [ask, call('a', { running: true, output: undefined }), held],
      'hide-successful',
      { turnVisualPhase: 'calling', onResolveApproval: vi.fn() },
    )
    const before = approve()
    expect(before).not.toBeNull()
    await render([ask, call('a'), held], 'hide-successful', {
      turnVisualPhase: 'calling',
      onResolveApproval: vi.fn(),
    })
    expect(calls()).toContain('b')
    expect(approve()).toBe(before)
  })

  it('reads the results a page left out, and shows one it cannot read', async () => {
    const paged = {
      ...exits('e_1:0', 0),
      unloaded: true,
      output: undefined,
      resultEntryId: 'e_2',
    }
    const load = vi.fn(async () => false)
    await render([ask, paged, reply], 'all', { onLoadActivityEntries: load })
    expect(load).not.toHaveBeenCalled()
    await render([ask, paged, reply], 'zen', { onLoadActivityEntries: load })
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_1', 'e_2'])
    expect(calls()).toEqual(['e_1:0'])
    await render([ask, exits('e_1:0', 0), reply], 'zen')
    expect(calls()).toEqual([])

    // A result whose call is on an older page keeps its mark when it was read.
    const once = vi.fn(async () => true)
    const orphan = { ...paged, id: 'e_9:0', functionCallId: 'fc-9' }
    const props = { onLoadActivityEntries: once }
    await render([ask, orphan, reply], 'zen', props)
    for (let read = 0; read < 3; read++) {
      const output = { content: [], details: { exit_code: 0 } }
      await render([ask, { ...orphan, output }, reply], 'zen', props)
    }
    expect(once).toHaveBeenCalledOnce()

    // A later read of the page leaves it out again: a new ask, not a failure.
    const again = vi.fn(async () => true)
    await render([ask, { ...paged }, reply], 'zen', {
      onLoadActivityEntries: again,
    })
    expect(again).toHaveBeenCalledOnce()
  })
})

describe('a level and the line of a finished turn', () => {
  const note: Message = {
    ...reply,
    id: 'note',
    content: 'Looking.',
    stopReason: 'function_call',
  }
  const working = [ask, note, call('a'), call('b')]
  const turn = [...working, { ...reply, createdAt: 9000 }]
  const folds = { foldTurns: true }
  const row = (id: string) =>
    container.querySelector(`[data-message-row~="${id}"]`)

  it('are one line, which opens all of it', async () => {
    await render(turn, 'zen', folds)
    expect(lines().map((line) => line.textContent)).toEqual(['Worked for 9s'])
    expect(calls()).toEqual([])
    await act(async () => marker()?.click())
    expect(calls()).toEqual(['a', 'b'])
    expect(row('note')).not.toBeNull()
    await act(async () => marker()?.click())
    expect(calls()).toEqual([])
    expect(row('note')).toBeNull()
  })

  it('never bring back a hidden call for the moment the turn ends', async () => {
    const seen = new Set<string | undefined>()
    const watch = new MutationObserver(() => {
      for (const id of calls()) seen.add(id)
    })
    watch.observe(container, { childList: true, subtree: true })
    await render(working, 'hide-successful', {
      ...folds,
      turnVisualPhase: 'calling',
    })
    expect(marker()?.textContent).toBe('Show 2 hidden steps')
    await render(turn, 'hide-successful', folds)
    expect(marker()?.textContent).toBe('Worked for 9s')
    expect(row('note')).toBeNull()
    expect(calls()).toEqual([])
    watch.disconnect()
    expect([...seen]).toEqual([])
  })

  it('keep it open when the turn goes on after all', async () => {
    await render(turn, 'zen', folds)
    await act(async () => marker()?.click())
    expect(calls()).toEqual(['a', 'b'])
    const on = [...turn, call('c', { running: true, output: undefined })]
    await render(on, 'zen', { ...folds, turnVisualPhase: 'calling' })
    expect(calls()).toEqual(expect.arrayContaining(['a', 'b']))
  })

  it('bring nothing in while somebody reads further up', async () => {
    await render(working, 'hide-successful', {
      ...folds,
      turnVisualPhase: 'calling',
    })
    const list = container.querySelector<HTMLElement>('[data-message-list]')
    Object.defineProperty(list, 'scrollHeight', {
      configurable: true,
      value: 900,
    })
    await act(async () => {
      list?.dispatchEvent(
        new WheelEvent('wheel', { deltaY: -50, bubbles: true }),
      )
    })
    expect(list?.dataset.tailScroll).toBe('paused')
    await render(turn, 'hide-successful', folds)
    expect(marker()?.textContent).toBe('Show 2 hidden steps')
    expect(calls()).toEqual([])
    expect(row('note')).not.toBeNull()
  })

  it('leave open what was opened while the turn ran', async () => {
    await render(working, 'zen', { ...folds, turnVisualPhase: 'calling' })
    await act(async () => marker()?.click())
    expect(calls()).toEqual(['a', 'b'])
    await render(turn, 'zen', folds)
    expect(marker()?.textContent).toBe('Worked for 9s')
    expect(marker()?.getAttribute('aria-expanded')).toBe('true')
    expect(calls()).toEqual(['a', 'b'])
  })
})
