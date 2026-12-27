// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import type { Conversation } from '@/types/chat'
import type { WaitingList } from './waiting/waiting-list'

const { child } = vi.hoisted(() => ({
  child: {
    id: 'child',
    parentId: 'chat',
    title: 'Read the docs',
    status: 'working',
    messages: [],
    createdAt: 1,
    updatedAt: 2,
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [child],
    connectionState: 'connected',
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
  MessageList: ({ now }: { now?: React.ReactNode }) => (
    <div data-end="">{now}</div>
  ),
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 'chat',
  title: 'Fix the parser',
  model: 'anthropic::claude-opus-4-5',
  status: 'done',
  hydrated: true,
  started: true,
  messages: [{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

const list: WaitingList = {
  entries: [
    {
      id: 'command:b1',
      kind: 'command',
      state: 'waiting',
      title: 'Run the tests',
      canStop: true,
      askFirst: false,
      needsPerson: false,
    },
  ],
  unknown: [],
  skewMs: 0,
}

async function open(waiting: boolean, more: Partial<Conversation> = {}) {
  setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, waiting })
  const backend = {
    id: 'real',
    stream: vi.fn(),
    waitingList: vi.fn(async () => list),
    onWaitingChanged: () => () => {},
  }
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{ ...chat, ...more }}
          backend={backend as unknown as ChatBackend}
          modelOptions={[
            { id: 'anthropic::claude-opus-4-5', label: 'Claude Opus 4.5' },
          ]}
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
  return backend
}
const end = () => host.querySelector('[data-end]')?.textContent ?? ''
const chips = () => host.querySelector('[data-active-subagent-chips]')

it('the row takes the place of the chips once the turn is over', async () => {
  await open(true)
  expect(end()).toContain('Waiting · Run the tests')
  expect(chips()).toBeNull()
  await open(true, { status: 'working' })
  expect(chips()).not.toBeNull()
})

it('a harness without the list keeps the chips, and is not asked', async () => {
  const backend = await open(false)
  expect(end()).toBe('')
  expect(chips()).not.toBeNull()
  expect(backend.waitingList).not.toHaveBeenCalled()
})

it('a draft has no row', async () => {
  const backend = await open(true, { draft: true })
  expect(end()).toBe('')
  expect(backend.waitingList).not.toHaveBeenCalled()
})
