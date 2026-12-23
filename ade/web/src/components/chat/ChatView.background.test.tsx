import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'

// Where the tray and the view its chips open are mounted, not what they draw.
vi.mock('./background/ConversationBackground', () => ({
  ConversationBackground: () => <div data-conversation-background="" />,
}))

const conversation: Conversation = {
  id: 's_child',
  parentId: 's_root',
  title: 'Explore the repo',
  model: null,
  hydrated: true,
  messages: [{ id: 'm1', role: 'user', content: 'Look around', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

function render(session: Conversation) {
  const mutate = vi.fn()
  return renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={session}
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

it("mounts the background tray and view in a read-only sub-agent's transcript, whose chips open it", () => {
  const html = render({ ...conversation, sessionMetadata: { read_only: true } })
  expect(html).toContain('This conversation is read-only.')
  expect(html).toContain('data-conversation-background')
})

it('mounts them above a writable composer too', () => {
  const html = render(conversation)
  expect(html).toContain('contentEditable="true"')
  expect(html).toContain('data-conversation-background')
})
