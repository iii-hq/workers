// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'
import { STOP_FOLLOWING } from './tail-scroll'

const messages: Message[] = [
  { id: 'm1', role: 'user', content: 'How is the garden?', createdAt: 1 },
  { id: 'm2', role: 'assistant', content: 'It grows.', createdAt: 2 },
]

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Element.prototype.scrollTo ??= () => {}
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

it.each([
  ['at once', false, 5_000],
  ['after it was empty', true, 5_000],
  ['while the transcript still fits', false, 500],
])(
  'stops following its end when a worker asks for it, and says that it heard: %s',
  async (_, empty, height) => {
    if (empty) await act(() => root.render(<MessageList messages={[]} />))
    await act(() => root.render(<MessageList messages={messages} />))
    const list = container.querySelector<HTMLElement>('[data-message-list]')
    if (!list) throw new Error('no list')
    // jsdom lays nothing out: supply both measurements.
    Object.defineProperty(list, 'scrollHeight', { value: height })
    Object.defineProperty(list, 'clientHeight', { value: 500 })
    const ask = new CustomEvent(STOP_FOLLOWING, { cancelable: true })
    await act(() => list.dispatchEvent(ask))
    expect(ask.defaultPrevented).toBe(true)
    expect(list.dataset.tailScroll).toBe('paused')
  },
)
