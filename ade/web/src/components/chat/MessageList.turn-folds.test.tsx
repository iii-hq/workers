// @vitest-environment jsdom

import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { MessageList } from './MessageList'
import { LEAVE_MS } from './use-folds'
import { MOST_PAGES_FOR_A_QUESTION } from './use-older-pages'

const call = (
  id: string,
  over: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id,
  role: 'function-call',
  functionId: 'garden::water',
  input: {},
  output: { ok: true },
  createdAt: 1,
  ...over,
})
const reply = (id: string, over: Record<string, unknown> = {}): Message => ({
  id,
  role: 'assistant',
  content: id,
  stopReason: 'end',
  createdAt: 9000,
  ...over,
})
const question: Message = {
  id: 'ask',
  role: 'user',
  content: 'Water the garden',
  createdAt: 0,
}
const steps = [
  question,
  reply('note', { stopReason: 'function_call', model: 'gpt-a' }),
  call('c1'),
  call('c2'),
]
const chat = [...steps, reply('answer', { model: 'gpt-a' })]

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  // jsdom has no scrolling; a landing scrolls to its row.
  Element.prototype.scrollTo ??= () => {}
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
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
  container.querySelector<HTMLButtonElement>('[data-fold-line] button')
/** Until the rows of a fold that closed are gone. */
const gone = () =>
  act(async () => {
    vi.advanceTimersByTime(LEAVE_MS)
  })
const working = { turnVisualPhase: 'calling' } as const

describe('the way to an answer', () => {
  it('is a line that opens and closes', async () => {
    await render(chat)
    expect(line()?.textContent).toBe('Worked for 9s')
    expect(line()?.getAttribute('aria-expanded')).toBe('false')
    expect(row('note')).toBeNull()
    expect(row('c2')).toBeNull()
    expect(row('answer')).not.toBeNull()
    await act(() => line()?.click())
    expect(line()?.getAttribute('aria-expanded')).toBe('true')
    expect(row('note')).not.toBeNull()
    expect(row('c2')).not.toBeNull()
    await act(() => line()?.click())
    await gone()
    expect(row('note')).toBeNull()
  })

  it('answers to the command that expands the focused message', async () => {
    await render(chat)
    const toggle = '[data-message-action="toggle"]'
    expect(row('turn:ask')?.querySelector(toggle)).toBe(line())
  })

  it('folds when the answer is there', async () => {
    await render(steps, working)
    expect(line()).toBeNull()
    expect(row('c2')).not.toBeNull()
    await render(chat)
    expect(line()?.getAttribute('aria-expanded')).toBe('false')
    // Its steps ride out of the way of the answer, and are gone.
    expect(row('note')?.dataset.leaving).toBe('')
    expect(row('answer')?.dataset.leaving).toBeUndefined()
    // It stands under the line from the start, not once they are gone.
    expect(row('answer')?.dataset.afterFold).toBe('')
    await gone()
    expect(row('answer')?.dataset.afterFold).toBe('')
    expect(row('note')).toBeNull()
    expect(row('c2')).toBeNull()
  })

  it('takes the steps away at once where less motion is asked for', async () => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query.includes('reduce'),
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    await render(steps, working)
    await render(chat)
    expect(line()).not.toBeNull()
    expect(row('note')).toBeNull()
  })

  it('does not fold under somebody who scrolled up to read', async () => {
    // A landing leaves the list up there.
    await render(steps, { ...working, focusMessageId: 'ask' })
    await render(chat)
    expect(line()?.getAttribute('aria-expanded')).toBe('true')
    expect(row('note')).not.toBeNull()
  })

  it('stays open where somebody opened a call', async () => {
    await render(steps, working)
    const toggle = '[data-message-action="toggle"]'
    await act(() => row('c2')?.querySelector<HTMLElement>(toggle)?.click())
    const read = row('c2')
    await render(chat)
    expect(line()?.getAttribute('aria-expanded')).toBe('true')
    // The same row: it was never taken out, not for a moment either.
    expect(row('c2')).toBe(read)
    // Until it is closed, whatever comes after it.
    await act(() => line()?.click())
    await gone()
    expect(row('c2')).toBeNull()
    await render([...chat, { ...question, id: 'next' }], working)
    expect(row('c2')).toBeNull()
  })

  it('opens for a landing on a step, for good', async () => {
    const handled = vi.fn()
    await render(chat, { focusMessageId: 'c1', onFocusMessageHandled: handled })
    expect(handled).toHaveBeenCalledOnce()
    expect(row('c1')?.dataset.flash).toBe('true')
    await render(chat)
    expect(row('c1')).not.toBeNull()
  })

  it('leaves the calls that failed, each as itself', async () => {
    const failed = { output: { error: { kind: 'x', message: 'boom' } } }
    await render([
      question,
      call('c1'),
      call('f1', failed),
      // A command that ran and did not succeed is no error of the call.
      call('f2', {
        functionId: 'shell::exec',
        output: { content: [], details: { exit_code: 1, stderr: 'no' } },
      }),
      call('c2'),
      reply('answer'),
    ])
    expect(line()).not.toBeNull()
    // The batch goes by the name of its first call, so ask for the call itself.
    expect(container.querySelector('[data-message-id="c1"]')).toBeNull()
    const visible = Array.from(
      container.querySelectorAll('.chat-activity-item[data-visible="true"]'),
    ).map((item) =>
      item
        .querySelector('[data-message-row]')
        ?.getAttribute('data-message-row'),
    )
    expect(visible).toEqual(['f1', 'f2'])
    // tool-group.css draws no line that counts them.
    expect(
      container.querySelector('.chat-tool-group[data-kept]'),
    ).not.toBeNull()
  })

  it('names the model on the answer when the note that named it is folded', async () => {
    const named = (id: string) => /gpt.?a/i.test(row(id)?.textContent ?? '')
    await render(chat)
    expect(named('answer')).toBe(true)
    await act(() => line()?.click())
    expect(named('note')).toBe(true)
    expect(named('answer')).toBe(false)
  })

  it('waits for the reader before each older page', async () => {
    // The top of the list is in view all the time, and a browser says so a
    // moment after it was asked.
    vi.stubGlobal(
      'IntersectionObserver',
      class {
        private live = true
        constructor(private readonly told: IntersectionObserverCallback) {}
        observe() {
          void Promise.resolve().then(() => {
            const entry = { isIntersecting: true } as IntersectionObserverEntry
            if (this.live) {
              this.told([entry], this as unknown as IntersectionObserver)
            }
          })
        }
        disconnect() {
          this.live = false
        }
      },
    )
    const onLoadOlder = vi.fn()
    const older = [{ ...question, id: 'first' }, call('c0'), reply('before')]
    const page = (messages: Message[], loadingOlder: boolean) =>
      act(async () =>
        root.render(
          <MessageList
            messages={messages}
            // Lands up in the chat, so the list does not follow its end.
            focusMessageId="answer"
            history={{ hasMore: true, loadingOlder } as never}
            onLoadOlder={onLoadOlder}
          />,
        ),
      )
    await page(chat, false)
    expect(onLoadOlder).toHaveBeenCalledTimes(1)
    await page(chat, true)
    await page([...older, ...chat], false)
    expect(onLoadOlder).toHaveBeenCalledTimes(1)
    const wheel = () =>
      act(async () => {
        container
          .querySelector('[data-message-list]')
          ?.dispatchEvent(
            new WheelEvent('wheel', { deltaY: -10, bubbles: true }),
          )
      })
    await wheel()
    expect(onLoadOlder).toHaveBeenCalledTimes(2)
    // What is left of that flick when the page lands loads no other one.
    const oldest = [{ ...question, id: 'zero' }, call('b0'), reply('long ago')]
    const all = [...oldest, ...older, ...chat]
    await page([...older, ...chat], true)
    await page(all, false)
    await wheel()
    expect(onLoadOlder).toHaveBeenCalledTimes(2)
    await act(async () => {
      vi.advanceTimersByTime(300)
    })
    await wheel()
    expect(onLoadOlder).toHaveBeenCalledTimes(3)
    // Scrolling on without a pause gets the next page too, a moment later.
    const first = [{ ...question, id: 'minus' }, call('a0'), reply('at first')]
    await page(all, true)
    await page([...first, ...all], false)
    const turns: number[] = []
    for (let turn = 0; turn < 10; turn++) {
      await act(async () => {
        vi.advanceTimersByTime(100)
      })
      await wheel()
      turns.push(onLoadOlder.mock.calls.length)
    }
    expect(turns.slice(0, 7)).toEqual(Array(7).fill(3))
    expect(turns.at(-1)).toBe(4)
  })

  it('reads on until the question of its first line is there', async () => {
    const onLoadOlder = vi.fn()
    const page = (messages: Message[], loadingOlder = false) =>
      render(messages, {
        history: { hasMore: true, loadingOlder } as never,
        onLoadOlder,
      })
    const end = [call('e_t2_1_assistant:0'), reply('e_t2_2_assistant:0')]
    const middle = [call('e_t2_0_assistant:0'), ...end]
    await page(end)
    expect(onLoadOlder).toHaveBeenCalledTimes(1)
    await page(end, true)
    await page(middle)
    expect(onLoadOlder).toHaveBeenCalledTimes(2)
    // The page with the question cuts the turn above it: that one can wait.
    const cut = [call('e_t1_4_assistant:0'), reply('e_t1_5_assistant:0')]
    await page([...cut, question, ...middle])
    expect(line()?.textContent).toBe('Worked')
    expect(onLoadOlder).toHaveBeenCalledTimes(2)
    // Nor is it looked for when the reader has asked for another page.
    const older = [call('e_t0_4_assistant:0'), reply('e_t0_5_assistant:0')]
    await page([
      ...older,
      { ...question, id: 'q1' },
      ...cut,
      question,
      ...middle,
    ])
    expect(onLoadOlder).toHaveBeenCalledTimes(2)
  })

  it('reads on for a turn that was at work when the chat opened', async () => {
    const onLoadOlder = vi.fn()
    const history = { hasMore: true } as never
    const work = [call('e_t2_1_assistant:0'), call('e_t2_2_assistant:0')]
    await render(work, { ...working, history, onLoadOlder })
    expect(onLoadOlder).not.toHaveBeenCalled()
    await render([...work, reply('e_t2_3_assistant:0')], {
      history,
      onLoadOlder,
    })
    expect(line()?.textContent).toBe('Worked')
    expect(onLoadOlder).toHaveBeenCalledTimes(1)
  })

  it('gives up on a question that is very far up', async () => {
    const onLoadOlder = vi.fn()
    let messages: Message[] = [call('c'), reply('answer')]
    for (let page = 0; page < MOST_PAGES_FOR_A_QUESTION + 3; page++) {
      await render(messages, { history: { hasMore: true }, onLoadOlder })
      messages = [call(`c${page}`), ...messages]
    }
    expect(onLoadOlder).toHaveBeenCalledTimes(MOST_PAGES_FOR_A_QUESTION)
  })

  it('asks who is at the steps each time a turn ends', async () => {
    await render(steps, working)
    await render(chat)
    expect(line()?.getAttribute('aria-expanded')).toBe('false')
    // It goes on after all, and somebody opens a call.
    const on = [...chat, call('c3')]
    await render(on, working)
    expect(line()).toBeNull()
    const toggle = '[data-message-action="toggle"]'
    await act(() => row('c1')?.querySelector<HTMLElement>(toggle)?.click())
    await render([...on, reply('at last')])
    expect(line()?.getAttribute('aria-expanded')).toBe('true')
  })

  it('stays open where text is marked, and only there', async () => {
    const mark = (id: string) =>
      document.getSelection()?.selectAllChildren(row(id) as HTMLElement)
    const next = [
      { ...question, id: 'ask2' },
      reply('note2', { stopReason: 'function_call' }),
      call('d1'),
    ]
    const both = () =>
      Array.from(container.querySelectorAll('[data-fold-line] button')).map(
        (button) => button.getAttribute('aria-expanded'),
      )
    await render([...chat, ...next], working)
    await act(() => mark('answer'))
    await render([...chat, ...next, reply('answer2')])
    expect(both()).toEqual(['false', 'false'])

    await act(() => root.unmount())
    root = createRoot(container)
    await render([...chat, ...next], working)
    await act(() => mark('note2'))
    await render([...chat, ...next, reply('answer2')])
    expect(both()).toEqual(['false', 'true'])
    document.getSelection()?.removeAllRanges()
  })

  it('can be switched off in the browser', async () => {
    localStorage.setItem('iii-fold-turns', 'off')
    await render(chat)
    localStorage.removeItem('iii-fold-turns')
    expect(line()).toBeNull()
    expect(row('note')).not.toBeNull()
  })

  it('is not folded where the steps are what is shown', async () => {
    await render(chat, { defaultOpenCalls: true })
    expect(line()).toBeNull()
    expect(row('c1')).not.toBeNull()
  })
})
