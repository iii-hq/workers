// @vitest-environment jsdom

import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'
import { saveReadingPlace } from './reading-place'

const messages = [
  { id: 'u1', role: 'user', content: 'Hello', createdAt: 1 },
] as Message[]

let shown: boolean
let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  // jsdom has none.
  Object.assign(Element.prototype, { checkVisibility: () => shown })
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
})
afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  Reflect.deleteProperty(Element.prototype, 'checkVisibility')
  vi.restoreAllMocks()
  vi.useRealTimers()
  sessionStorage.clear()
  vi.unstubAllGlobals()
})

const draw = () =>
  act(() =>
    root.render(
      <StrictMode>
        <MessageList messages={messages} sessionId="hidden" />
      </StrictMode>,
    ),
  )
const pass = (ms: number) => act(() => vi.advanceTimersByTime(ms))
const opening = () =>
  container.querySelector('[data-transcript-opening]') !== null

it('a chat opens once its layout is quiet', async () => {
  shown = true
  await draw()
  expect(opening()).toBe(true)
  await pass(200)
  expect(opening()).toBe(false)
})

it('and says so at once, not with the next draw', async () => {
  shown = true
  await draw()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', false)
  const list = container.querySelector('[data-message-list]')
  expect(list?.hasAttribute('data-transcript-opening')).toBe(true)
  // The timer that ends the opening, and nothing React does after it.
  vi.advanceTimersByTime(200)
  expect(list?.className).toContain('opacity-0')
  expect(list?.hasAttribute('data-transcript-opening')).toBe(false)
  await act(async () => {})
})

it('in a pane that is not shown it waits, and has its time once it is', async () => {
  shown = false
  await draw()
  await pass(3_150)
  expect(opening()).toBe(true)
  // Shown just before the limit would have ended the opening.
  shown = true
  await pass(100)
  expect(opening()).toBe(true)
  await pass(800)
  expect(opening()).toBe(false)
})

it('with a remembered place it asks for no frames meanwhile', async () => {
  saveReadingPlace('hidden', { entry: 'u1', at: 1, offset: 10 })
  const frame = vi.spyOn(window, 'requestAnimationFrame')
  shown = false
  await draw()
  await pass(1_000)
  frame.mockClear()
  await pass(5_000)
  expect(frame).not.toHaveBeenCalled()
  expect(opening()).toBe(true)
})
