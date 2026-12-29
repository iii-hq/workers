import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'

const chips = vi.hoisted(() => ({ list: [] as unknown[] }))
vi.mock('@/lib/ui-slots', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useExtSessionChips: () => chips.list,
}))

const empty: Conversation = {
  id: 'c1',
  title: 'New chat',
  model: null,
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}
const used: Conversation = {
  ...empty,
  started: true,
  messages: [{ id: 'm1', role: 'user', content: 'Hello', createdAt: 1 }],
}

function page(conversation: Conversation) {
  const mutate = vi.fn()
  return renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={{ id: 'mock' } as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={mutate}
        onUpdateThinkingLevel={mutate}
        onUpdateWorkingDir={mutate}
        onAppendMessage={mutate}
        onPatchMessage={mutate}
        onCompactConversation={mutate}
      />
    </TooltipProvider>,
  )
}

function header(conversation: Conversation) {
  const html = page(conversation)
  return {
    meter: html.includes('context window usage'),
    dot: html.includes('data-chat-status-dot'),
    word: /<span role="status" class="sr-only">([^<]*)</.exec(html)?.[1],
  }
}

describe('what the chat header shows', () => {
  it('has no meter and no dot on an empty chat', () => {
    expect(header({ ...empty, draft: true })).toEqual({
      meter: false,
      dot: false,
      word: 'ready',
    })
  })

  it('counts once the chat has a message, and an idle chat has no dot', () => {
    expect(header(used)).toEqual({ meter: true, dot: false, word: 'ready' })
  })

  it("leaves a worker's own meter out of an empty chat too, and only that", () => {
    chips.list = ['context', 'sandbox'].map((id) => ({
      id,
      render: () => <i>{`chip ${id}`}</i>,
    }))
    const empties = page({ ...empty, draft: true })
    expect(empties).not.toContain('chip context')
    expect(empties).toContain('chip sandbox')
    const started = page(used)
    expect(started).toContain('chip context')
    // The worker's meter stands instead of the built-in one.
    expect(started).not.toContain('context window usage')
    chips.list = []
  })

  it('has a dot when the last turn failed', () => {
    expect(header({ ...used, status: 'error' })).toEqual({
      meter: true,
      dot: true,
      word: 'error',
    })
  })

  it('has a dot while the chat works, in front of what must not move', () => {
    expect(header({ ...used, status: 'working' })).toEqual({
      meter: true,
      dot: true,
      word: 'working',
    })
    const html = page({ ...used, status: 'working' })
    expect(html.indexOf('data-chat-status-dot')).toBeLessThan(
      html.indexOf('context window usage'),
    )
  })
})
