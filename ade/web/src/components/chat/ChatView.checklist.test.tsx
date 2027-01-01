// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { saveScreenReaderLevel } from '@/lib/screen-reader-level'
import type { Conversation } from '@/types/chat'
import type { ChecklistState } from './checklist/checklist'

const mocks = vi.hoisted(() => ({
  connectionState: 'connected' as string,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: vi.fn().mockResolvedValue(null) }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: mocks.connectionState,
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: vi.fn(),
    setDraftAttachments: vi.fn(),
    saveDetails: vi.fn(),
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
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
  id: 'chat-1',
  title: 'Ship the parser',
  model: null,
  status: 'done',
  hydrated: true,
  started: true,
  messages: [{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

const open: ChecklistState = {
  list: {
    items: [
      { label: 'Read the grammar', status: 'completed' },
      { label: 'Fix the lexer', status: 'in_progress' },
    ],
  },
  finished: [],
}

let root: Root
let host: HTMLDivElement
const read = vi.fn<(sessionId: string) => Promise<ChecklistState>>()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  mocks.connectionState = 'connected'
  read.mockReset().mockResolvedValue(open)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function show(conversation: Conversation) {
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={
            {
              id: 'real',
              stream: vi.fn(),
              checklist: read,
            } as unknown as ChatBackend
          }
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
  })
}

it('reads the checklist again when the connection comes back', async () => {
  await show(chat)
  expect(read).toHaveBeenCalledTimes(1)
  mocks.connectionState = 'reconnecting'
  await show({ ...chat })
  mocks.connectionState = 'connected'
  await show({ ...chat })
  expect(read).toHaveBeenCalledTimes(3)
  expect(read).toHaveBeenLastCalledWith('chat-1')
})

it('reads the checklist again when the chat changes harness', async () => {
  await show(chat)
  await show({ ...chat, harness: 'acp-opencode' })
  expect(read).toHaveBeenCalledTimes(2)
})

it('does not read again for a render that changes neither', async () => {
  await show(chat)
  await show({ ...chat, title: 'Ship the lexer' })
  expect(read).toHaveBeenCalledTimes(1)
})

it('tells a screen reader that hears each step where the list stands', async () => {
  saveScreenReaderLevel('everything')
  await show(chat)
  localStorage.removeItem('iii-screen-reader-level')
  const said = [...host.querySelectorAll('[role="status"]')].map(
    (s) => s.textContent,
  )
  expect(said).toContain('Checklist: 1 of 2 completed. Fix the lexer')
})
