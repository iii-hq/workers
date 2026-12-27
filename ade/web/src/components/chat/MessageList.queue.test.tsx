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
