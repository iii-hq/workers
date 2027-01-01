// @vitest-environment jsdom

import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { saveChatDetail } from '@/lib/chat-detail'
import { saveFoldUpdates } from '@/lib/fold-updates'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'
import { LEAVE_MS } from './use-folds'

const reply = (
  id: string,
  content = id,
  extra: Record<string, unknown> = {},
): Message => ({
  id,
  role: 'assistant',
  content,
  stopReason: 'end',
  agent: 'iii',
  createdAt: 1,
  ...extra,
})
const wake = (n: number): Message => ({
  id: `e_fire_sub_${n}`,
  role: 'user',
  content: '[notification] CI: {}',
  notification: true,
  createdAt: 1,
})
const chat: Message[] = [
  { id: 'person', role: 'user', content: 'Watch the CI', createdAt: 1 },
  reply('answer'),
  wake(1),
  reply('u1'),
  wake(2),
  reply('u2'),
  wake(3),
  reply('final'),
]

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  // jsdom has no scrolling; a landing scrolls to its row.
  Element.prototype.scrollTo ??= () => {}
  localStorage.clear()
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  localStorage.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const render = (
  messages: Message[],
  props: Partial<ComponentProps<typeof MessageList>> = {},
) => act(() => root.render(<MessageList messages={messages} {...props} />))
const row = (id: string) =>
  container.querySelector<HTMLElement>(`[data-message-row~="${id}"]`)
const line = () =>
  Array.from(
    container.querySelectorAll<HTMLButtonElement>('[data-fold-line] button'),
  ).find((button) => button.textContent?.includes('earlier update')) ?? null
/** Until the rows of a line that closed are gone. */
const gone = () =>
  act(async () => {
    vi.advanceTimersByTime(LEAVE_MS)
  })

describe('earlier updates in the list', () => {
  it('leaves the chat as it is until the setting is on', async () => {
    await render(chat)
    expect(line()).toBeNull()
    expect(row('u1')).not.toBeNull()
    await act(() => saveFoldUpdates(true))
    await gone()
    expect(line()?.textContent).toBe('2 earlier updates')
    expect(row('u1')).toBeNull()
    expect(row('e_fire_sub_1')).toBeNull()
    expect(row('answer')).not.toBeNull()
    expect(row('final')).not.toBeNull()
  })

  it('folds for a new observer of the same thing', async () => {
    saveFoldUpdates(true)
    const observe = (id: string, pull: number): Message => ({
      id: `call-${id}`,
      role: 'function-call',
      functionId: 'harness::observe',
      input: { function_id: 'github::on-checks', args: { pull } },
      output: { observer_id: id, once: true },
      createdAt: 1,
    })
    const wakeOf = (id: string): Message =>
      ({ ...wake(1), id: `e_fire_${id}_1` }) as Message
    const waits = (pull: number) => [
      chat[0],
      observe('sub_a', 12),
      reply('answer'),
      wakeOf('sub_a'),
      observe('sub_b', pull),
      reply('u1'),
      wakeOf('sub_b'),
      reply('final'),
    ]
    await render(waits(13))
    expect(row('u1')).not.toBeNull()
    await render(waits(12))
    await gone()
    expect(row('u1')).toBeNull()
    expect(line()?.textContent).toBe('1 earlier update')
  })

  it('opens and closes on its button, and stays open for the next one', async () => {
    saveFoldUpdates(true)
    await render(chat)
    expect(line()?.getAttribute('aria-expanded')).toBe('false')
    await act(() => line()?.click())
    expect(line()?.getAttribute('aria-expanded')).toBe('true')
    const mounted = row('u1')
    expect(mounted).not.toBeNull()

    await render([...chat, wake(4), reply('newer')])
    expect(line()?.textContent).toBe('3 earlier updates')
    expect(row('u1')).toBe(mounted)
    expect(row('final')).not.toBeNull()

    await act(() => line()?.click())
    await gone()
    expect(row('u1')).toBeNull()
    expect(row('final')).toBeNull()
  })

  it('opens for a landing on a call behind it and behind the line of its turn', async () => {
    saveFoldUpdates(true)
    const call: Message = {
      id: 'c1',
      role: 'function-call',
      functionId: 'garden::water',
      input: {},
      output: { ok: true },
      createdAt: 1,
    }
    const handled = vi.fn()
    await render([...chat.slice(0, 3), call, ...chat.slice(3)], {
      focusMessageId: 'c1',
      onFocusMessageHandled: handled,
    })
    expect(handled).toHaveBeenCalledOnce()
    expect(row('c1')?.dataset.flash).toBe('true')
  })

  it('takes in one more update without bringing the others back', async () => {
    saveFoldUpdates(true)
    await render(chat)
    const button = line()
    const newest = row('final')
    await render([...chat, wake(4), reply('newer')])
    expect(line()).toBe(button)
    expect(line()?.textContent).toBe('3 earlier updates')
    // It rides out where it stands, and it is the same row.
    expect(row('final')).toBe(newest)
    expect(newest?.dataset.leaving).toBe('')
    expect(row('u2')).toBeNull()
    await gone()
    expect(row('final')).toBeNull()
  })

  it('is one line in Zen too, and opens there', async () => {
    saveChatDetail('zen')
    saveFoldUpdates(true)
    await render(chat)
    await gone()
    expect(line()?.textContent).toBe('2 earlier updates')
    // Only the wake of the newest one is a hidden step.
    expect(container.textContent?.match(/hidden step/g)).toHaveLength(1)
    expect(row('final')).not.toBeNull()
    await act(() => line()?.click())
    expect(row('u1')).not.toBeNull()
    expect(row('u2')).not.toBeNull()
  })

  it('waits for the result of a command that a page left out', async () => {
    saveFoldUpdates(true)
    const command: Message = {
      id: 'c1',
      role: 'function-call',
      functionId: 'shell::exec',
      input: { command: 'make' },
      unloaded: true,
      createdAt: 1,
    }
    const read = vi.fn(async () => true)
    await render([...chat.slice(0, 3), command, ...chat.slice(3)], {
      onLoadActivityEntries: read,
    })
    await gone()
    expect(row('u1')).not.toBeNull()
    expect(read).toHaveBeenCalled()

    // The call succeeded, but the command it ran did not.
    const loaded = { ...command, unloaded: false, output: { exit_code: 1 } }
    await render([...chat.slice(0, 3), loaded, ...chat.slice(3)])
    await gone()
    expect(row('u1')).not.toBeNull()
    expect(line()?.textContent).toBe('1 earlier update')
  })

  it('keeps an update whose call failed', async () => {
    saveFoldUpdates(true)
    const failed: Message = {
      id: 'failed',
      role: 'function-call',
      functionId: 'garden::water',
      input: {},
      output: { error: { kind: 'x', message: 'boom' } },
      createdAt: 1,
    }
    await render([...chat.slice(0, 3), failed, ...chat.slice(3)])
    expect(row('u1')).not.toBeNull()
    expect(line()?.textContent).toBe('1 earlier update')
  })

  it('answers to the command that expands the focused message', async () => {
    saveFoldUpdates(true)
    await render(chat)
    const toggle = '[data-message-action="toggle"]'
    const target = row('updates:e_fire_sub_1')
    expect(target?.querySelector(toggle)).toBe(line())
  })

  it('opens for a landing on a folded reply, and on its wake', async () => {
    saveFoldUpdates(true)
    for (const id of ['u1', 'e_fire_sub_2']) {
      const handled = vi.fn()
      await render(chat, {
        focusMessageId: id,
        onFocusMessageHandled: handled,
      })
      expect(handled).toHaveBeenCalledOnce()
      expect(row(id)?.dataset.flash).toBe('true')
      // The request is handed back: the line stays open all the same.
      await render(chat)
      expect(row(id)).not.toBeNull()
      await act(() => line()?.click())
      await gone()
    }
  })

  it('folds an update when the reply after it is there, without remounting the rest', async () => {
    saveFoldUpdates(true)
    const before = chat.slice(0, 4)
    await render(before)
    const answer = row('answer')
    expect(row('u1')).not.toBeNull()
    await render([...before, wake(2)], { turnVisualPhase: 'waiting' })
    expect(row('u1')).not.toBeNull()
    await render([...before, wake(2), reply('u2')])
    await gone()
    expect(row('u1')).toBeNull()
    expect(line()?.textContent).toBe('1 earlier update')
    expect(row('answer')).toBe(answer)
  })

  it('never folds a row the reader is in', async () => {
    saveFoldUpdates(true)
    const before = chat.slice(0, 4)
    await render(before)
    await act(() => row('u1')?.click())
    await render(chat)
    expect(row('u1')).not.toBeNull()
    expect(row('u2')).toBeNull()
  })

  it('takes no row from somebody who scrolled up to read', async () => {
    saveFoldUpdates(true)
    // A landing leaves the list up there.
    await render(chat, { focusMessageId: 'final' })
    const read = row('final')
    await render([...chat, wake(4), reply('newer')])
    await gone()
    expect(row('final')).toBe(read)
    expect(row('e_fire_sub_3')).not.toBeNull()
    expect(line()?.textContent).toBe('2 earlier updates')
    // Nor does what is in view get a line of its own.
    await act(() => root.unmount())
    root = createRoot(container)
    await render(chat.slice(0, 4), { focusMessageId: 'u1' })
    await render(chat.slice(0, 6))
    await gone()
    expect(row('u1')).not.toBeNull()
    expect(row('e_fire_sub_1')).not.toBeNull()
    expect(line()).toBeNull()
  })

  it('stays open when the line above it joins it', async () => {
    saveFoldUpdates(true)
    await render(chat.slice(0, 6))
    // Marked text keeps an update where it is, between two lines.
    const marked = document.getSelection()
    marked?.selectAllChildren(row('u2') as HTMLElement)
    const more = [...chat, wake(4), reply('newer')]
    await render(more)
    await gone()
    const lines = () =>
      Array.from(
        container.querySelectorAll<HTMLElement>('[data-fold-line] button'),
      )
    expect(lines()).toHaveLength(2)
    await act(() => lines()[1].click())
    const opened = row('final')
    expect(opened).not.toBeNull()

    marked?.removeAllRanges()
    await render([...more, wake(5), reply('newest')])
    await gone()
    expect(lines()).toHaveLength(1)
    expect(line()?.textContent).toBe('4 earlier updates')
    expect(line()?.getAttribute('aria-expanded')).toBe('true')
    expect(row('final')).toBe(opened)
    expect(row('u2')).not.toBeNull()
  })

  it('keeps its line and the rows below when an older page loads', async () => {
    saveFoldUpdates(true)
    await render([chat[1], ...chat.slice(4)])
    const [button, final] = [line(), row('final')]
    expect(button?.textContent).toBe('1 earlier update')
    await render(chat)
    expect(line()).toBe(button)
    expect(button?.textContent).toBe('2 earlier updates')
    expect(row('final')).toBe(final)
  })

  it('names the model again when the reply that named it is folded', async () => {
    saveFoldUpdates(true)
    const model = (id: string, name: string) => reply(id, id, { model: name })
    await render([
      chat[0],
      model('answer', 'gpt-a'),
      wake(1),
      model('u1', 'gpt-b'),
      wake(2),
      model('final', 'gpt-b'),
    ])
    const named = (id: string) => /gpt.?b/i.test(row(id)?.textContent ?? '')
    expect(row('u1')).toBeNull()
    expect(named('final')).toBe(true)
    await act(() => line()?.click())
    expect(named('u1')).toBe(true)
    expect(named('final')).toBe(false)
  })
})
