// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { requestWorkingDirectoryChange } from '@/lib/working-directory-request'
import type { Conversation, Message } from '@/types/chat'

/** A folder that "Move to project" or its undo asks the open chat for. */

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
// With the shell worker: without it no chat changes its folder.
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
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: () => {},
    setDraftAttachments: () => {},
    shellAvailable: true,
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
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: async (path: string) => ({ status: 'valid', path }),
  fetchDefaultWorkingDir: async () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const opened: Conversation = {
  id: 's-1',
  title: 'Till',
  model: MODEL,
  workingDir: '/work/repo',
  started: true,
  hydrated: true,
  status: 'idle',
  messages: [{ id: 'e1', role: 'user', content: 'Hello', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 1,
}

let root: Root
let current: Conversation
let patch: (change: Partial<Conversation>) => void
let picked: string[]

function Host({ initial }: { initial: Conversation }) {
  const [chat, setChat] = useState(initial)
  patch = (change) => setChat((c) => ({ ...c, ...change }))
  current = chat
  return (
    <TooltipProvider>
      <ChatView
        conversation={chat}
        backend={{ id: 'real' } as unknown as ChatBackend}
        modelOptions={[{ id: MODEL, label: 'Astra' }]}
        catalogLoading={false}
        onUpdateModel={() => {}}
        onUpdateThinkingLevel={() => {}}
        onUpdateWorkingDir={(_id, dir) => {
          if (dir) picked.push(dir)
          setChat((c) => ({ ...c, workingDir: dir }))
        }}
        onAppendMessage={(_id: string, message: Message) =>
          setChat((c) => ({ ...c, messages: [...c.messages, message] }))
        }
        onPatchMessage={() => {}}
        onCompactConversation={() => {}}
      />
    </TooltipProvider>
  )
}

const open = (chat: Conversation) =>
  act(async () => root.render(<Host initial={chat} />))
const change = (to: Partial<Conversation>) => act(async () => patch(to))
const ask = (path: string, from: string) => {
  let taken = false
  act(() => {
    taken = requestWorkingDirectoryChange({ sessionId: 's-1', path, from })
  })
  return taken
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  Element.prototype.scrollIntoView ??= () => {}
  localStorage.clear()
  picked = []
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('is refused while the chat works or waits for an approval', async () => {
  await open({ ...opened, status: 'working' })
  expect(ask('/work/other', '/work/repo')).toBe(false)
  const waits = {
    id: 'e2',
    role: 'function-call',
    functionId: 'shell::exec',
    pendingApproval: true,
    createdAt: 2,
  } as unknown as Message
  await change({ messages: [...current.messages, waits] })
  expect(ask('/work/other', '/work/repo')).toBe(false)
  expect(picked).toEqual([])
  // Only the turn was in the way.
  await change({ status: 'idle' })
  expect(ask('/work/other', '/work/repo')).toBe(true)
})

it('is refused once a turn has started, and so is its undo, until it is over', async () => {
  await open(opened)
  expect(ask('/work/other', '/work/repo')).toBe(true)
  await change({ status: 'working' })
  expect(ask('/work/repo', '/work/other')).toBe(false)
  expect(picked).toEqual(['/work/other'])
  await change({ status: 'idle' })
  expect(ask('/work/repo', '/work/other')).toBe(true)
  expect(current.workingDir).toBe('/work/repo')
})
