// @vitest-environment jsdom

import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

const conversation = (id: string, title: string): Conversation => ({
  id,
  title,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
})

describe("ConversationSidebar with the last visit's list", () => {
  const sidebar = (savedAt?: number) =>
    renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[
            { ...conversation('a', 'Beans'), workingDir: '/work/garden' },
            { ...conversation('b', 'Peas'), workingDir: '/work/garden' },
            { ...conversation('c', 'Pans'), workingDir: '/work/kitchen' },
          ]}
          activeId={null}
          savedAt={savedAt}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          onCreate={vi.fn()}
          onCreateInProject={vi.fn()}
        />
      </TooltipProvider>,
    )
  // Everything a row or a folder offers besides opening and folding.
  const acts = /aria-label="(more actions for|pin|unpin|new chat in)[^"]*"/gi

  it('says what it is, and opens chats but changes none', () => {
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['user'], grouping: 'project', sort: 'updated' }),
    )
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    const live = sidebar()
    expect(live.match(acts)?.some((label) => /new chat in/i.test(label))).toBe(
      true,
    )
    expect(live.match(acts)?.some((label) => /more actions/i.test(label))).toBe(
      true,
    )

    expect(live).toContain('draggable="true"')

    const saved = sidebar(Date.now() - 5 * 60_000)
    expect(saved).toContain('>saved 5m<')
    expect(sidebar(Date.now())).toContain('>saved<')
    expect(live).not.toContain('>saved')
    expect(saved).toContain('aria-label="open Beans"')
    expect(saved.match(acts)).toBeNull()
    expect(saved).not.toContain('draggable="true"')
    expect(saved).toContain('inert')
  })

  it('offers no other view while the chosen one may not be known yet', () => {
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['e2e'], grouping: 'recent', sort: 'updated' }),
    )
    expect(sidebar()).toContain('Clear filters')
    expect(sidebar(Date.now())).toContain('No chats match these filters.')
    expect(sidebar(Date.now())).not.toContain('Clear filters')
  })
})
