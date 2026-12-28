// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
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
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const show = (messages: Message[], isThinking = false) =>
  act(async () =>
    root.render(
      <MessageList
        messages={messages}
        isThinking={isThinking}
        turnVisualPhase={isThinking ? 'waiting' : 'idle'}
        queue={<p id="queue">waits</p>}
        queuedCount={1}
      />,
    ),
  )
const queue = () => host.querySelector('#queue')

it('comes after the last message and the waiting indicator', async () => {
  await show([{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }], true)
  const place = queue()?.parentElement
  expect(place?.nextElementSibling).toBeNull()
  expect(place?.previousElementSibling?.className).toContain('waiting')
})

it('stays when no transcript could be read', async () => {
  await show([])
  expect(queue()?.textContent).toBe('waits')
})

it('stands at the edge while a reply comes in, else in its place', async () => {
  // More than fits, or there is nowhere to scroll.
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(2000)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(400)
  await show([{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }], true)
  const stuck = () =>
    host.querySelector('[data-queue]')?.classList.contains('sticky')
  expect(stuck()).toBe(true)
  await show([{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }])
  expect(stuck()).toBe(false)
  await show([{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }], true)
  // The reader scrolls up.
  await act(async () => {
    host
      .querySelector('[data-message-list]')
      ?.dispatchEvent(new WheelEvent('wheel', { deltaY: -40, bubbles: true }))
  })
  expect(stuck()).toBe(false)
})
