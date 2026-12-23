// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { Conversation } from '@/types/chat'

/** A question card's answer that waits because the chat cannot send yet. */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  askAgent: (_text: string, _send: boolean) => {},
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: (props: { onAskAgent: typeof mocks.askAgent }) => {
    mocks.askAgent = props.onAskAgent
    return null
  },
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

afterEach(() => {
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

it('survives a new composer, and stays in the draft when the chat closes', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  let draft = 'half a thought'
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => draft,
    setDraftText: (_id: string, text: string) => {
      draft = text
    },
    getDraftAttachments: () => undefined,
    setDraftAttachments: vi.fn(),
  }
  const chat: Conversation = {
    id: 's-1',
    title: 'Chat',
    model: null,
    hydrated: true,
    started: true,
    status: 'idle',
    messages: [],
    createdAt: 1,
    updatedAt: 2,
  }
  const noop = vi.fn()
  const root = createRoot(
    document.body.appendChild(document.createElement('div')),
  )
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={chat}
          backend={{ id: 'real' } as unknown as ChatBackend}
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
    ),
  )
  const editor = () => document.querySelector('[contenteditable="true"]')
  const first = editor()
  await act(async () => insertIntoComposer('Tree: Pear', { submit: true }))
  // The side panel writes into the draft, which replaces the composer.
  await act(async () => mocks.askAgent('Update the summary', false))
  expect(editor()).not.toBe(first)
  expect(draft).toBe('half a thought\n\nUpdate the summary')
  await act(async () => root.unmount())
  expect(draft).toBe('half a thought\n\nUpdate the summary\n\nTree: Pear')
})
