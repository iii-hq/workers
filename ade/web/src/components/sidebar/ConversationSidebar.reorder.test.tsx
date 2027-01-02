// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { CHAT_DRAG_MIME } from '@/lib/chat-drag'
import {
  loadPinnedConversationIds,
  savePinnedConversationIds,
} from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

// It asks the engine for accounts; the list is all that is looked at here.
vi.mock('@/components/chat/UsageFooter', () => ({ UsageFooter: () => null }))

const conversation = (id: string): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
})

let root: Root

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('prefers-reduced-motion'),
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  savePinnedConversationIds(['first', 'second'])
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={['first', 'second', 'loose'].map(conversation)}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  window.localStorage.clear()
  vi.unstubAllGlobals()
})

const row = (id: string) =>
  document.querySelector(`[data-conversation-id="${id}"]`) as HTMLElement

/** One drag: every event of it shares the transfer. */
function drag() {
  const data = new Map<string, string>()
  const dataTransfer = {
    effectAllowed: 'uninitialized',
    dropEffect: 'none',
    setData: (type: string, value: string) => data.set(type, value),
    getData: (type: string) => data.get(type) ?? '',
    get types() {
      return [...data.keys()]
    },
  }
  const fire = (type: string, on: HTMLElement) =>
    act(async () => {
      const event = new MouseEvent(type, { bubbles: true, cancelable: true })
      Object.defineProperty(event, 'dataTransfer', { value: dataTransfer })
      on.dispatchEvent(event)
      // The list marks the dragged row a frame after the drag starts.
      await new Promise((resolve) => setTimeout(resolve, 40))
    })
  return { data, dataTransfer, fire }
}

it('a pinned chat is moved in the list, and can be copied into a chat', async () => {
  const { data, dataTransfer, fire } = drag()
  await fire('dragstart', row('first'))
  expect(dataTransfer.effectAllowed).toBe('copyMove')
  expect(data.get(CHAT_DRAG_MIME)).toBe('first')
  await fire('dragover', row('second'))
  expect(dataTransfer.dropEffect).toBe('move')
  await fire('drop', row('second'))
  await fire('dragend', row('first'))
  expect(loadPinnedConversationIds()).toEqual(['second', 'first'])
})

it('a chat that is not pinned moves nothing in the list', async () => {
  const { data, dataTransfer, fire } = drag()
  await fire('dragstart', row('loose'))
  expect(dataTransfer.effectAllowed).toBe('copy')
  expect(data.get(CHAT_DRAG_MIME)).toBe('loose')
  await fire('dragover', row('second'))
  expect(dataTransfer.dropEffect).toBe('none')
  await fire('drop', row('second'))
  await fire('dragend', row('loose'))
  expect(loadPinnedConversationIds()).toEqual(['first', 'second'])
})
