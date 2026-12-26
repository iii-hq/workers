import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 'orchard',
  title: 'Orchard',
  model: null,
  hydrated: true,
  workingDir: '/work/orchard',
  messages: [{ id: 'm', role: 'user', content: 'hi', createdAt: 2 }],
  createdAt: 1,
  updatedAt: 1,
}

function render(conversation: Conversation) {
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

describe('the chat header', () => {
  const button = 'aria-label="Open in VS Code"'

  it('opens the chat’s folder in an editor', () => {
    expect(render(chat)).toContain(button)
    expect(render({ ...chat, workingDir: undefined })).not.toContain(button)
  })

  it('does so in a chat that only reads, too', () => {
    const html = render({ ...chat, sessionMetadata: { read_only: true } })
    expect(html).toContain(button)
  })
})
