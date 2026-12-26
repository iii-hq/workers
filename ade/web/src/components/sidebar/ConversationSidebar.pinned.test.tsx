// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { savePinnedConversationIds } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

let root: Root
const read = vi.fn()
const chat = (id: string): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: false,
  createdAt: 1,
  updatedAt: 1,
})

function render(hasMore: boolean) {
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[chat('listed')]}
          older={{
            hasMore,
            loading: false,
            failed: false,
            load: vi.fn(),
            read,
          }}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  savePinnedConversationIds(['listed', 'old'])
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  localStorage.clear()
  read.mockReset()
  vi.unstubAllGlobals()
})

it('asks for a pinned chat past the end of the list', () => {
  render(true)
  expect(read).toHaveBeenCalledWith(['old'])
})

it('asks for nothing once every chat is listed', () => {
  render(false)
  expect(read).not.toHaveBeenCalled()
})
