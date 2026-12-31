import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

function conversation(id: string, title: string): Conversation {
  return {
    id,
    title,
    model: null,
    messages: [],
    hydrated: true,
    createdAt: 1,
    updatedAt: 1,
  }
}

describe('ConversationSidebar kind filter', () => {
  const list: Conversation[] = [
    conversation('chat', 'Frontend'),
    { ...conversation('suite', 'Shell coder sandbox'), kind: 'e2e' },
    { ...conversation('suite-worker', 'Probe runner'), parentId: 'suite' },
  ]

  it('lists only user chats by default and hides an e2e subtree whole', () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={list}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).toContain('aria-label="open Frontend"')
    expect(html).not.toContain('Shell coder sandbox')
    expect(html).not.toContain('Probe runner')
    /* Nothing differs from the defaults yet, so the trigger stays quiet. */
    expect(html).not.toContain('data-filtering')
  })

  it('names the cause when the filter hides every chat', () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[{ ...conversation('suite', 'Suite'), kind: 'e2e' }]}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).toContain('No chats match these filters.')
    expect(html).toContain('Clear filters')
  })
})

describe('ConversationSidebar counts', () => {
  it('counts chats, not their sub-agents', () => {
    const now = Date.now()
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={['one', 'two', 'three', 'four', 'five'].map(
            (id, i) => ({
              ...conversation(id, id),
              updatedAt: now,
              ...(i > 1 ? { parentId: 'one' } : {}),
            }),
          )}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).toMatch(/>2<\/span>/)
    expect(html).not.toMatch(/>5<\/span>/)
  })
})

describe('ConversationSidebar drafts', () => {
  it('leaves an unsent new chat off the list until its first send', () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[
            { ...conversation('draft', 'new chat'), draft: true },
          ]}
          activeId="draft"
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).not.toContain('open new chat')
    expect(html).toContain('No chats yet.')
  })
})

describe('ConversationSidebar side chats', () => {
  it('hides a side chat and what it spawned until it is kept', () => {
    const list: Conversation[] = [
      conversation('main', 'Main chat'),
      {
        ...conversation('side', 'Side chat · Main chat'),
        sessionMetadata: { side_chat_of: 'main' },
      },
      { ...conversation('helper', 'Helper inside side'), parentId: 'side' },
    ]
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={list}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).toContain('aria-label="open Main chat"')
    expect(html).not.toContain('Side chat · Main chat')
    expect(html).not.toContain('Helper inside side')
  })
})

describe('ConversationSidebar export', () => {
  const button = (list: Conversation[], exporting = false) => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={list}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          onExportAll={vi.fn()}
          exporting={exporting}
        />
      </TooltipProvider>,
    )
    return html.match(/<button[^>]*aria-label="Export all chats"[^>]*>/)?.[0]
  }
  const isDisabled = (tag?: string) => /\sdisabled(=|\s|>)/.test(tag ?? '')

  it('offers every chat beside Import, unless an export runs', () => {
    const list = [conversation('a', 'A chat')]
    expect(button(list)).toBeDefined()
    expect(isDisabled(button(list))).toBe(false)
    expect(isDisabled(button(list, true))).toBe(true)
    // The list leaves archived chats out; the export has them.
    expect(button([])).toBeDefined()
    expect(isDisabled(button([]))).toBe(false)
  })
})

describe('ConversationSidebar drafts', () => {
  it('leaves an unsent new chat off the list until its first send', () => {
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[
            { ...conversation('draft', 'new chat'), draft: true },
          ]}
          activeId="draft"
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).not.toContain('open new chat')
    expect(html).toContain('No chats yet.')
  })
})

describe('ConversationSidebar side chats', () => {
  it('hides a side chat and what it spawned until it is kept', () => {
    const list: Conversation[] = [
      conversation('main', 'Main chat'),
      {
        ...conversation('side', 'Side chat · Main chat'),
        sessionMetadata: { side_chat_of: 'main' },
      },
      { ...conversation('helper', 'Helper inside side'), parentId: 'side' },
    ]
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <ConversationSidebar
          conversations={list}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    )
    expect(html).toContain('aria-label="open Main chat"')
    expect(html).not.toContain('Side chat · Main chat')
    expect(html).not.toContain('Helper inside side')
  })
})
