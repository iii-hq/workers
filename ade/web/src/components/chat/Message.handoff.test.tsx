// @vitest-environment jsdom

import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  bindComposerHandoff,
  resetComposerHandoff,
  stageComposerHandoff,
} from './composer-handoff'
import { Message } from './Message'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let root: Root
let host: HTMLElement
const frames: FrameRequestCallback[] = []

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('requestAnimationFrame', (run: FrameRequestCallback) =>
    frames.push(run),
  )
  vi.stubGlobal('cancelAnimationFrame', (id: number) => {
    frames[id - 1] = () => {}
  })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  frames.length = 0
  resetComposerHandoff()
  vi.useRealTimers()
})

const message = (id: string) => (
  <Message message={{ id, role: 'user', content: 'Hello', createdAt: 0 }} />
)
const bubble = () => host.querySelector<HTMLElement>('.chat-user-bubble')
/** A message is sent from a composer at this place. */
const sent = (id: string) => {
  stageComposerHandoff({ left: 40, top: 300, width: 200, height: 20 })
  bindComposerHandoff(id)
}

it('fills the bubble in once it has left the composer', () => {
  sent('sent')
  act(() => root.render(message('sent')))
  expect(bubble()?.dataset).toHaveProperty('forming')
  act(() => {
    for (const run of frames.splice(0)) run(0)
  })
  expect(bubble()?.dataset).not.toHaveProperty('forming')
  expect(bubble()?.dataset).toHaveProperty('landing')
  act(() => vi.advanceTimersByTime(700))
  expect(bubble()?.dataset).not.toHaveProperty('landing')
})

// `data-forming` makes the bubble transparent.
it.each([
  [
    'another id for the message',
    () => {
      act(() => root.render(message('sent')))
      act(() => root.render(message('stored')))
    },
  ],
  [
    'effects that run twice',
    () => act(() => root.render(<StrictMode>{message('sent')}</StrictMode>)),
  ],
])('keeps the bubble when it is cut short by %s', (_, cutShort) => {
  sent('sent')
  cutShort()
  act(() => {
    for (const run of frames.splice(0)) run(0)
    vi.advanceTimersByTime(700)
  })
  expect(bubble()?.dataset).not.toHaveProperty('forming')
  expect(bubble()?.getAttribute('style') ?? '').not.toContain('--chat-handoff')
})
