import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

/* The chat list over an archive the engine keeps, for the tests of both parts. */

export const chat = (
  id: string,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

let root: Root
export let host: HTMLElement
/** What the engine keeps; a test spreads it and changes what it is about. */
export let archive: ArchivedConversations

/** What the list told of chats on their way into the archive. */
export const onArchiving = vi.fn()

export function render(conversations: Conversation[], now = archive) {
  archive = now
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          archive={archive}
          onArchiving={onArchiving}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
}

export const row = (title: string) =>
  host.querySelector<HTMLElement>(`[aria-label="open ${title}"]`)
export const header = () =>
  [...host.querySelectorAll<HTMLElement>('.conversation-group-header')].find(
    (h) => h.textContent?.startsWith('Archived'),
  )
export const click = (el: Element | null | undefined) =>
  act(async () => void (el as HTMLElement | null)?.click())
export const button = (name: string, within: ParentNode = document) =>
  [...within.querySelectorAll('button')].find(
    (b) => b.getAttribute('aria-label') === name || b.textContent === name,
  )
/** The entry in a row's menu, opened by a right-click. */
export async function menuEntry(title: string, name = 'Archive') {
  await act(async () => {
    row(title)?.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
  })
  return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
    (item) => item.textContent?.startsWith(name),
  )
}

/** The list goes, as when its panel is closed; the next `render` opens a new one. */
export function closeList() {
  act(() => root.unmount())
  root = createRoot(host)
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  onArchiving.mockClear()
  archive = {
    available: true,
    chats: [],
    below: [],
    hasMore: false,
    loading: false,
    failed: false,
    load: vi.fn(),
    set: vi.fn(async (_id: string, archived: boolean) => ({ archived })),
    bringBack: vi.fn(async () => []),
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => {
    root.unmount()
    tellListFailure(null)
  })
  host.remove()
  localStorage.clear()
  vi.unstubAllGlobals()
})
