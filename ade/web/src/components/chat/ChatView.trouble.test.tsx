import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { realBackend } from '@/lib/backend/real'
import type { Conversation, SystemMessage } from '@/types/chat'
import { ChatView } from './ChatView'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: vi.fn() }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => null,
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))

const failure = (at: number): SystemMessage => ({
  id: `e_t${at}_error`,
  role: 'system',
  kind: 'turn-failure',
  content: 'It failed.',
  technicalDetails: {
    code: 'router/provider_unavailable',
    provider: 'openai',
  },
  createdAt: at,
})

it('lists two failures in a row as one', () => {
  const conversation: Conversation = {
    id: 'c1',
    title: 'Down',
    model: 'openai::gpt-6-sol',
    hydrated: true,
    started: true,
    messages: [failure(1), failure(2)],
    createdAt: 1,
    updatedAt: 2,
  }
  const html = renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={realBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={vi.fn()}
        onUpdateThinkingLevel={vi.fn()}
        onUpdateWorkingDir={vi.fn()}
        onAppendMessage={vi.fn()}
        onPatchMessage={vi.fn()}
        onCompactConversation={vi.fn()}
      />
    </TooltipProvider>,
  )
  expect(html.match(/data-message-role="model-trouble"/g)).toHaveLength(1)
  expect(html).not.toContain('data-message-role="turn-failure"')
})
