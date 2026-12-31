import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  sent: undefined as ((sent: object) => void) | undefined,
  remember: vi.fn(),
}))
vi.mock('./Composer', () => ({
  Composer: (props: { onSentByHand?: (sent: object) => void }) => {
    mocks.sent = props.onSentByHand
    return null
  },
}))
vi.mock('@/lib/asked-again', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  rememberAsked: mocks.remember,
}))

import { ChatView } from './ChatView'

function draw(more: Partial<Conversation>) {
  const noop = vi.fn()
  renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={{
          id: 'c1',
          title: 'New chat',
          model: null,
          hydrated: true,
          messages: [],
          createdAt: 1,
          updatedAt: 1,
          ...more,
        }}
        backend={{ id: 'mock' } as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={noop}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={noop}
        onPatchMessage={noop}
        onCompactConversation={noop}
      />
    </TooltipProvider>,
  )
}
beforeEach(() => {
  mocks.sent = undefined
})

it('notes the first message of a new chat, with its project', () => {
  draw({ draft: true, workingDir: '/work/shop' })
  const sent = { text: 'Sum up', typed: true, withFiles: false }
  mocks.sent?.(sent)
  expect(mocks.remember).toHaveBeenCalledWith({ ...sent, folder: '/work/shop' })
})

it('notes nothing in a chat that has begun', () => {
  draw({ started: true })
  expect(mocks.sent).toBeUndefined()
})
