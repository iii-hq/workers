// @vitest-environment jsdom

import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  bindComposerHandoff,
  resetComposerHandoff,
  stageComposerHandoff,
} from './composer-handoff'
import { MessageList } from './MessageList'

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  Element.prototype.scrollTo ??= () => {}
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  // In jsdom every box is at 0, 0: the words come from somewhere else.
  stageComposerHandoff({ left: 40, top: 300, width: 200, height: 20 })
  bindComposerHandoff('sent')
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  resetComposerHandoff()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const list = (
  <MessageList
    messages={[{ id: 'sent', role: 'user', content: 'Hello', createdAt: 1 }]}
  />
)
const bubble = () => container.querySelector<HTMLElement>('.chat-user-bubble')
const marks = () =>
  ['data-forming', 'data-landing'].filter((name) =>
    bubble()?.hasAttribute(name),
  )

describe('a sent message forms out of the composer', () => {
  it('travels to its place and is a bubble like any other then', async () => {
    await act(() => root.render(list))
    expect(marks()).toEqual(['data-forming'])
    await act(() => vi.advanceTimersByTime(50))
    expect(marks()).toEqual(['data-landing'])
    await act(() => vi.advanceTimersByTime(700))
    expect(marks()).toEqual([])
    expect(bubble()?.getAttribute('style') ?? '').toBe('')
  })

  it('keeps its fill when the effect ends before the first frame', async () => {
    // Strict mode ends every effect once and starts it again; the spot is
    // taken by then.
    await act(() => root.render(<StrictMode>{list}</StrictMode>))
    expect(bubble()).not.toBeNull()
    expect(marks()).toEqual([])
    await act(() => vi.advanceTimersByTime(1000))
    expect(marks()).toEqual([])
  })
})
