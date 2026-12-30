// @vitest-environment jsdom

import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const messages: Message[] = [
  { id: 'question', role: 'user', content: 'Go on', createdAt: 0 },
  {
    id: 'answer',
    role: 'assistant',
    content: 'A long answer',
    stopReason: 'end',
    createdAt: 0,
  },
]

const jumpToEnd = createRef<() => void>()
let root: Root
let list: HTMLElement
const pill = () =>
  [...document.querySelectorAll('button')].find(
    (button) => button.textContent === 'Scroll to end',
  )

beforeEach(() => {
  const host = document.body.appendChild(document.createElement('div'))
  const writing = document.body.appendChild(document.createElement('textarea'))
  writing.id = 'writing'
  root = createRoot(host)
  act(() =>
    root.render(
      <TooltipProvider>
        <MessageList messages={messages} jumpToEndRef={jumpToEnd} />
      </TooltipProvider>,
    ),
  )
  list = host.querySelector('[data-message-list]') as HTMLElement
  Object.defineProperty(list, 'scrollHeight', { value: 1000 })
  Object.defineProperty(list, 'clientHeight', { value: 300 })
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
})

const scrollUp = () =>
  act(() => {
    list.dispatchEvent(new WheelEvent('wheel', { deltaY: -100, bubbles: true }))
  })

it('shows once the reader scrolls up, and goes when it is pressed', () => {
  expect(pill()).toBeUndefined()
  scrollUp()
  expect(pill()).toBeDefined()
  act(() => pill()?.click())
  expect(pill()).toBeUndefined()
  expect(list.scrollTop).toBe(700)
})

it('leaves the caret in the message box', () => {
  scrollUp()
  const writing = document.getElementById('writing')
  writing?.focus()
  const down = new Event('pointerdown', { bubbles: true, cancelable: true })
  act(() => {
    pill()?.dispatchEvent(down)
  })
  expect(down.defaultPrevented).toBe(true)
  act(() => pill()?.click())
  expect(document.activeElement).toBe(writing)
})

it('hands the focus to the transcript when the key press was on it', () => {
  scrollUp()
  pill()?.focus()
  act(() => pill()?.click())
  expect(document.activeElement).toBe(list)
})

it("does the same for the chat's command", () => {
  scrollUp()
  act(() => jumpToEnd.current?.())
  expect(pill()).toBeUndefined()
  expect(list.scrollTop).toBe(700)
})
