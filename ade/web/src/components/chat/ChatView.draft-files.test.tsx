// @vitest-environment jsdom
import { act, StrictMode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { refillComposers } from '@/lib/composer-refill'
import type { Attachment, Conversation } from '@/types/chat'

/** A chip that came with the session gets its bytes, or it could not be sent whole. */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  answers: [] as (() => void)[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: (id: string) =>
      id === 'session::get-attachment'
        ? new Promise((resolve) => {
            mocks.answers.push(() => resolve({ data: btoa('a,b') }))
          })
        : Promise.resolve(null),
  }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: null,
  started: true,
  hydrated: true,
  status: 'idle',
  messages: [],
  createdAt: 1,
  updatedAt: 2,
}
let files: Attachment[]
let root: Root
let again: () => void

function Page() {
  const [, setTurn] = useState(0)
  again = () => setTurn((turn) => turn + 1)
  const noop = vi.fn()
  return (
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
    </TooltipProvider>
  )
}
const answer = () =>
  act(async () => {
    for (const each of mocks.answers.splice(0)) each()
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.answers.length = 0
  files = [
    {
      id: 'a_1',
      attachmentId: 'a_1',
      name: 'numbers.csv',
      size: 3,
      type: 'text/csv',
    },
  ]
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    setDraftText: () => {},
    getDraftAttachments: () => files,
    setDraftAttachments: (_id: string, next: Attachment[]) => {
      files = next
    },
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

it('has them after the page was drawn', async () => {
  await act(async () => root.render(<Page />))
  await answer()
  expect(await files[0].file?.text()).toBe('a,b')
})

it.each([
  [
    'the page is drawn twice at first, as in development',
    async () => {
      await act(async () =>
        root.render(
          <StrictMode>
            <Page />
          </StrictMode>,
        ),
      )
    },
  ],
  [
    'the store changes while they are on their way',
    async () => {
      await act(async () => root.render(<Page />))
      const { setDraftAttachments } = mocks.ctx as {
        setDraftAttachments: (id: string, next: Attachment[]) => void
      }
      mocks.ctx = {
        ...mocks.ctx,
        setDraftAttachments: (id: string, next: Attachment[]) =>
          setDraftAttachments(id, next),
      }
      await act(async () => again())
    },
  ],
])('also when %s', async (_what, draw) => {
  await draw()
  await answer()
  await answer()
  expect(await files[0].file?.text()).toBe('a,b')
})

it('also when another window added the file', async () => {
  const [added] = files
  files = []
  await act(async () => root.render(<Page />))
  await answer()
  files = [added]
  await act(async () => refillComposers(chat.id))
  await answer()
  expect(await files[0].file?.text()).toBe('a,b')
})
