// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { savePinnedConversationIds } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

let host: HTMLElement
let root: Root
const read = vi.fn()
const readUnread = vi.fn()
const chat = (id: string): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: false,
  createdAt: 1,
  updatedAt: 1,
})

function render(
  hasMore: boolean,
  unread: string[] = [],
  readingUnread = false,
) {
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
            unread,
            readingUnread,
            readUnread,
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
  host = document.createElement('div')
  root = createRoot(host)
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

it('says that a pinned chat could not be loaded, and asks again when pressed', () => {
  render(true)
  expect(host.textContent).not.toContain('Couldn’t load')
  // One that is no pin any more, or that a page brought meanwhile, is not missed.
  render(true, ['unpinned', 'listed', 'old'])
  const retry = [...host.querySelectorAll('button')].find((button) =>
    button.textContent?.includes('Couldn’t load a pinned chat. Try again'),
  )
  act(() => retry?.click())
  expect(readUnread).toHaveBeenCalledTimes(1)
  // The same button says so, so the keyboard doesn't lose its place.
  render(true, ['old'], true)
  expect([...host.querySelectorAll('button')]).toContain(retry)
  expect(retry?.textContent).toBe('Loading pinned chats…')
  expect(retry?.getAttribute('aria-disabled')).toBe('true')
})
