// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConversationSidebar } from './ConversationSidebar'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

it('says which chat was archived, and when it comes back', async () => {
  const onArchived = vi.fn()
  const chat = {
    id: 'c1',
    title: 'Ship it',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
  }
  const view = document.body.appendChild(document.createElement('div'))
  const root = createRoot(view)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[chat]}
          activeId={null}
          onSelect={() => {}}
          onRename={() => {}}
          onRemove={() => {}}
          onArchived={onArchived}
        />
      </TooltipProvider>,
    ),
  )
  const choose = async (entry: string) => {
    await act(async () => {
      const menu = view.querySelector<HTMLElement>(
        '[aria-label="more actions for Ship it"]',
      )
      menu?.dispatchEvent(
        new PointerEvent('pointerdown', { bubbles: true, button: 0 }),
      )
      menu?.click()
    })
    const item = [
      ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ].find((el) => el.textContent === entry)
    expect(item, entry).toBeDefined()
    await act(async () => item?.click())
  }
  await choose('Archive')
  expect(onArchived.mock.calls).toEqual([['c1', true]])
  // Under Archived, which starts folded.
  const archived = [...view.querySelectorAll('button')].find((el) =>
    el.textContent?.includes('Archived'),
  )
  await act(async () => archived?.click())
  await choose('Unarchive')
  expect(onArchived.mock.calls).toEqual([
    ['c1', true],
    ['c1', false],
  ])
  act(() => root.unmount())
})
