// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'

/* A chat that came along from another engine: stored already, not sent yet.
   It gets what a new chat starts with here where it has nothing that fits. */

const mocks = vi.hoisted(() => ({
  arrivedId: 'came' as string | null,
  startArrived: vi.fn(),
  assignProject: vi.fn(async () => ({ updated: 1 })),
  ensureSession: vi.fn(async () => undefined),
  submit: undefined as
    | undefined
    | ((payload: { text: string; attachments: [] }) => Promise<void>),
}))
vi.mock('@/lib/backend/projects', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  assignProject: mocks.assignProject,
}))
vi.mock('@/lib/chat-capabilities', async (importOriginal) => {
  const real = await importOriginal<typeof import('@/lib/chat-capabilities')>()
  return {
    ...real,
    useChatCapabilities: () => ({
      ...real.getChatCapabilities(),
      loaded: true,
      projects: true,
    }),
  }
})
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
    arrivedId: mocks.arrivedId,
    startArrived: mocks.startArrived,
    ensureSession: mocks.ensureSession,
    newChatModel: () => 'anthropic::usual',
    prefillWorkingDir: () => {},
    getDraftText: () => 'words',
    getDraftAttachments: () => undefined,
    setDraftText: () => {},
    setDraftAttachments: () => {},
    shellAvailable: true,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: async (path: string) => ({ status: 'active', path }),
  fetchNewChatWorkingDir: async () => '/work/here',
}))
vi.mock('./Composer', () => ({
  Composer: (props: { onSubmit?: typeof mocks.submit }) => {
    mocks.submit = props.onSubmit
    return <textarea />
  },
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => <div />,
}))

import { saveNewChatNoProject } from '@/lib/storage'
import { ChatView } from './ChatView'

let root: Root
let host: HTMLDivElement

let chats = 0
async function open(patch: Partial<Conversation>) {
  const noop = vi.fn()
  const session: Conversation = {
    id: mocks.arrivedId ?? 'other',
    title: 'words',
    model: 'anthropic::claude',
    hydrated: true,
    sessionMetadata: { surface: 'console' },
    started: false,
    messages: [],
    createdAt: 1,
    updatedAt: 2,
    ...patch,
  }
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={session}
          backend={
            {
              id: 'real',
              async *stream() {},
            } as unknown as ChatBackend
          }
          modelOptions={[
            { id: 'anthropic::usual', label: 'Usual' },
            { id: 'anthropic::claude', label: 'Claude' },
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
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  mocks.arrivedId = `came-${++chats}`
  localStorage.clear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

it.each([
  ['no model', null],
  ['a model this engine lacks', 'xai::away'],
])('with %s, it gets the one a new chat starts on', async (_what, model) => {
  await open({ model })
  expect(mocks.startArrived).toHaveBeenCalledWith(mocks.arrivedId, {
    model: 'anthropic::usual',
  })
})

const started = (key: string) =>
  mocks.startArrived.mock.calls.filter(([, start]) => key in start)

it('keeps a model this engine has, and gets the folder of a new chat', async () => {
  await open({})
  expect(started('model')).toEqual([])
  expect(started('workingDir')).toContainEqual([
    mocks.arrivedId,
    { workingDir: '/work/here' },
  ])
})

it('gets no folder when the last new chat here had none', async () => {
  saveNewChatNoProject(true)
  await open({})
  expect(started('workingDir')).toEqual([])
})

it('is in no project when it is sent without a folder', async () => {
  saveNewChatNoProject(true)
  await open({})
  await act(async () => mocks.submit?.({ text: 'words', attachments: [] }))
  expect(mocks.assignProject).toHaveBeenCalledWith([mocks.arrivedId], 'none')
})

it('is still in no project after a reload and a send that failed', async () => {
  saveNewChatNoProject(true)
  const id = mocks.arrivedId ?? ''
  mocks.arrivedId = null
  const notice = { id: 'n', role: 'system', content: 'no', createdAt: 1 }
  await open({ id, messages: [notice as Conversation['messages'][number]] })
  mocks.assignProject.mockRejectedValueOnce(new Error('closed'))
  await act(async () => mocks.submit?.({ text: 'words', attachments: [] }))
  await act(async () => mocks.submit?.({ text: 'words', attachments: [] }))
  expect(mocks.assignProject).toHaveBeenCalledTimes(2)
})

it('leaves the project to its folder when it has one', async () => {
  await open({ workingDir: '/work/here' })
  await act(async () => mocks.submit?.({ text: 'words', attachments: [] }))
  expect(mocks.ensureSession).toHaveBeenCalled()
  expect(mocks.assignProject).not.toHaveBeenCalled()
})

it('leaves the model an agent brings', async () => {
  await open({
    model: 'plain-id',
    agentProfile: { id: 'a', name: 'A', model: 'plain-id' },
  })
  expect(started('model')).toEqual([])
})

it('leaves every other stored chat, and one that was sent, as it is', async () => {
  mocks.arrivedId = null
  await open({ model: 'xai::away' })
  mocks.arrivedId = 'came'
  await open({ model: 'xai::away', started: true })
  expect(mocks.startArrived).not.toHaveBeenCalled()
})
