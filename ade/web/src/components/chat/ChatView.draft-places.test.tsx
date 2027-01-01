// @vitest-environment jsdom
import { $getRoot, type LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Attachment } from '@/types/chat'

const setDraftText = vi.hoisted(() => vi.fn())
const plan = vi.hoisted(
  (): Attachment => ({
    id: 'plan',
    name: 'plan.txt',
    type: 'text/plain',
    size: 1,
    attachmentId: 'a_plan',
    offset: 8,
  }),
)
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => 'compare  with that',
    setDraftText,
    getDraftAttachments: () => [plan],
    setDraftAttachments: () => {},
    settleUnsentMessage: () => {},
  }),
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret; jsdom has no layout.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const later = () => new Promise((resolve) => setTimeout(resolve, 20))
const noop = () => {}

// Prevents: a draft saved without its files' places.
it('a draft is kept with the places of its files', async () => {
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{
            id: 'chat',
            title: 'Chat',
            model: MODEL,
            started: true,
            hydrated: true,
            status: 'idle',
            messages: [],
            createdAt: 1,
            updatedAt: 2,
          }}
          backend={{ id: 'mock' } as unknown as ChatBackend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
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
    await later()
  })
  const box = document.querySelector('[contenteditable="true"]') as Element & {
    __lexicalEditor: LexicalEditor
  }
  await act(async () => {
    box.__lexicalEditor.update(() => {
      $getRoot().selectEnd().insertText('!')
    })
    await later()
  })
  expect(setDraftText).toHaveBeenLastCalledWith(
    'chat',
    'compare  with that!',
    new Map([['plan', 8]]),
  )
})
