// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import { chatOrder } from '@/lib/chat-order'
import { HELD_MS } from '@/lib/keybindings/held-keys'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

const conversation = (
  id: string,
  updatedAt: number,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt,
  ...extra,
})
const project: ChatProject = {
  id: 'prj',
  name: 'web',
  color: 'teal',
  folders: ['/work/web'],
  created_at_ms: 0,
  updated_at_ms: 0,
}
const mine = { projectId: 'prj' }

let root: Root
let host: HTMLElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
  window.localStorage.clear()
})
const show = (conversations: Conversation[]) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          chatProjects={[project]}
          onNewProject={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )

it('hands out the chats as they stand there, and none that is folded away', async () => {
  const list = [
    conversation('loose', 90),
    conversation('first', 80, mine),
    conversation('agent of first', 79, { ...mine, parentId: 'first' }),
    conversation('agent of one not loaded', 75, { parentId: 'gone' }),
    conversation('second', 70, mine),
    conversation('third', 60, mine),
    conversation('behind "1 more"', 50, mine),
  ]
  await show(list)
  expect(chatOrder()).toEqual(['first', 'second', 'third', 'loose'])
  // What moves up in the list is asked for in its new place.
  await show(list.map((c) => (c.id === 'third' ? { ...c, updatedAt: 99 } : c)))
  expect(chatOrder()).toEqual(['third', 'first', 'second', 'loose'])
  await act(async () => root.render(null))
  expect(chatOrder()).toBeNull()
})

it('numbers the first nine of them while the keys are held', async () => {
  vi.useFakeTimers()
  try {
    await show(
      Array.from({ length: 11 }, (_, i) => conversation(`c${i}`, 90 - i)),
    )
    const numbers = () =>
      [...host.querySelectorAll('[data-chat-number]')].map((n) => n.textContent)
    const keys = (altKey: boolean, shiftKey: boolean) =>
      act(async () => {
        window.dispatchEvent(new KeyboardEvent('keydown', { altKey, shiftKey }))
        vi.advanceTimersByTime(HELD_MS)
      })
    await keys(true, false)
    expect(numbers()).toEqual([])
    await keys(true, true)
    expect(numbers()).toEqual(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
    await act(async () => void window.dispatchEvent(new KeyboardEvent('keyup')))
    expect(numbers()).toEqual([])
  } finally {
    vi.useRealTimers()
  }
})
