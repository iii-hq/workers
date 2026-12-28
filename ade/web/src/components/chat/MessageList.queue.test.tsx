// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'

/** What waits for the agent stands at the end of the transcript. */

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Element.prototype.scrollTo ??= () => {}
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const show = (messages: Message[], isThinking = false) =>
  act(async () =>
    root.render(
      <MessageList
        messages={messages}
        isThinking={isThinking}
        queue={<p id="queue">waits</p>}
        queuedCount={1}
      />,
    ),
  )
const queue = () => host.querySelector('#queue')

it('comes after the last message and the waiting indicator', async () => {
  await show([{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }], true)
  expect(queue()?.nextElementSibling).toBeNull()
  expect(queue()?.previousElementSibling?.className).toContain('waiting')
})

it('stays when no transcript could be read', async () => {
  await show([])
  expect(queue()?.textContent).toBe('waits')
})

describe('while a reply streams', () => {
  let height = 1000
  let resized: (() => void)[] = []
  const list = () => host.querySelector<HTMLElement>('[data-message-list]')
  const end = () => height - 400
  /** The reply gets one line longer. */
  const grow = () =>
    act(async () => {
      height += 28
      for (const tell of resized) tell()
    })
  const pass = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms)
    })
  const pointer = (type: 'pointerover' | 'pointerout') =>
    act(async () => {
      queue()?.dispatchEvent(new Event(type, { bubbles: true }))
    })

  beforeEach(async () => {
    vi.useFakeTimers()
    height = 1000
    resized = []
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(tell: () => void) {
          resized.push(tell)
        }
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    )
    let top = 0
    for (const [name, get] of [
      ['scrollHeight', () => height],
      ['clientHeight', () => 400],
    ] as const) {
      vi.spyOn(HTMLElement.prototype, name, 'get').mockImplementation(get)
    }
    Object.defineProperty(HTMLElement.prototype, 'scrollTop', {
      configurable: true,
      get: () => top,
      set: (next: number) => {
        top = next
      },
    })
    await show([{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }], true)
    // The veil over a chat that opens lifts once its layout is quiet.
    await pass(5_000)
    await grow()
    await pass(2_000)
    expect(list()?.scrollTop).toBe(end())
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
    Reflect.deleteProperty(HTMLElement.prototype, 'scrollTop')
  })

  it('glides, but holds the queue still under the pointer', async () => {
    await grow()
    expect(list()?.scrollTop).toBeLessThan(end())
    await pass(2_000)
    expect(list()?.scrollTop).toBe(end())

    await pointer('pointerover')
    await grow()
    expect(list()?.scrollTop).toBe(end())

    await pointer('pointerout')
    await grow()
    expect(list()?.scrollTop).toBeLessThan(end())
  })
})
