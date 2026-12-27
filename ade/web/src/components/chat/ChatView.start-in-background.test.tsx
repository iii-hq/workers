// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import {
  backgroundNotices,
  dismissBackgroundNotice,
} from '@/lib/background-notices'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { startInBackground } from '@/lib/start-in-background'
import type { Conversation } from '@/types/chat'
import type { ComposerSubmitPayload } from './composer/host'

const mocks = vi.hoisted(() => ({
  models: [{ id: 'openai::one', label: 'one' }],
  keys: ['openai::one'],
  none: [] as never[],
  order: [] as string[],
  start: vi.fn<typeof startInBackground>(),
  loading: false,
  session: vi.fn(),
  setDraftText: vi.fn(),
  setDraftAttachments: vi.fn(),
  append: vi.fn(),
  updateDir: vi.fn(),
  stream: vi.fn<ChatBackend['stream']>(async function* () {}),
  queue: vi.fn(async () => {}),
  arrived: vi.fn<() => Promise<boolean | undefined>>(async () => false),
  next: vi.fn(),
  composer: null as null | {
    onSubmit?: (payload: ComposerSubmitPayload) => void
    onSubmitInBackground?: (payload: ComposerSubmitPayload) => void
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => Promise.reject(new Error('no engine in tests')),
  }),
}))
vi.mock('@/lib/start-in-background', () => ({
  startInBackground: mocks.start,
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: async (path: string) => ({ status: 'valid', path }),
  fetchDefaultWorkingDir: async () => null,
  fetchNewChatWorkingDir: async () => null,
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
    ensureSession: async (...args: unknown[]) => {
      mocks.order.push('session')
      mocks.session(...args)
    },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: mocks.setDraftText,
    setDraftAttachments: mocks.setDraftAttachments,
    settleUnsentMessage: vi.fn(),
    hasConversation: () => true,
    saveDetails: vi.fn(),
    setHarness: vi.fn(),
    shellAvailable: true,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
vi.mock('@/hooks/use-model-picker-source', () => ({
  useModelPickerSource: () => ({
    modelOptions: mocks.models,
    catalogKeys: mocks.keys,
    catalogLoading: mocks.loading,
    presentProviders: mocks.none,
    listHarness: null,
    refresh: async () => {},
  }),
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof mocks.composer>) => {
    mocks.composer = props
    return <textarea />
  },
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const backend = {
  id: 'real',
  stream: mocks.stream,
  queueMessage: mocks.queue,
  hasMessage: mocks.arrived,
  contextUsage: async () => null,
} as unknown as ChatBackend
const draft: Conversation = {
  id: 'c-new',
  title: 'New chat',
  model: 'openai::one',
  status: 'idle',
  draft: true,
  hydrated: true,
  workingDir: '/w/acme',
  messages: [],
  createdAt: 1,
  updatedAt: 1,
} as Conversation

let root: Root
let host: HTMLDivElement
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  setChatCapabilitiesForTests({ chatSettings: true, projects: true })
  localStorage.clear()
  vi.clearAllMocks()
  mocks.order = []
  mocks.loading = false
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  sessionStorage.clear()
  await show(draft)
})

/** A mount of its own each time: what leaving the chat and coming back does. */
let mounts = 0
async function show(conversation: Conversation) {
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          key={++mounts}
          conversation={conversation}
          backend={backend}
          modelOptions={mocks.models as never}
          catalogLoading={mocks.loading}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={mocks.updateDir}
          onOpenNextChat={mocks.next}
          onAppendMessage={mocks.append}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
}
afterEach(async () => {
  for (const { chatId } of backgroundNotices()) dismissBackgroundNotice(chatId)
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})
const go: ComposerSubmitPayload = { text: 'Go', attachments: [] }
const background = () =>
  act(async () => mocks.composer?.onSubmitInBackground?.(go))

it('starts the chat with what the person sees, and opens the next one', async () => {
  mocks.start.mockResolvedValue([
    { chatId: 'c-new', state: 'started', notices: [] },
  ])
  await background()
  const [message, [chat], deps] = mocks.start.mock.calls[0]
  expect(message).toEqual(go)
  expect(chat).toMatchObject({ id: 'c-new', model: 'openai::one' })
  expect(await deps.modelOf(chat)).toMatchObject({ id: 'openai::one' })
  expect(deps.permissionMode).toBeNull()
  expect(deps.send).toBe(mocks.queue)
  expect(deps.hasMessage).toBe(mocks.arrived)
  expect(mocks.next).toHaveBeenCalledWith(chat)
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(backgroundNotices()).toEqual([{ chatId: 'c-new', title: 'Go' }])
})

it('says why one did not start, and nothing of one that was deleted', async () => {
  mocks.start.mockResolvedValueOnce([
    { chatId: 'c-new', state: 'draft', reason: 'disk full', notices: [] },
  ])
  await background()
  expect(backgroundNotices()[0].reason).toBe('disk full')
  dismissBackgroundNotice('c-new')
  mocks.start.mockResolvedValueOnce([
    { chatId: 'c-new', state: 'deleted', notices: [] },
  ])
  await background()
  expect(backgroundNotices()).toEqual([])
})

it('stays in the chat while the models are not read yet', async () => {
  mocks.loading = true
  await show(draft)
  await background()
  expect(mocks.start).not.toHaveBeenCalled()
  expect(mocks.next).not.toHaveBeenCalled()
})

it('says that a message of a chat left behind came back', async () => {
  await show({ ...draft, draft: false })
  let refuse = () => {}
  mocks.stream.mockImplementation(async function* () {
    yield* []
    await new Promise<void>((resolve) => {
      refuse = resolve
    })
    throw new Error('refused')
  })
  await background()
  expect(mocks.next).toHaveBeenCalled()
  await show({ ...draft, id: 'c-next' })
  refuse()
  await vi.waitFor(() =>
    expect(backgroundNotices()).toMatchObject([
      { chatId: 'c-new', reason: 'the message is back in its composer' },
    ]),
  )
})

it('says that it may have arrived, where nobody can tell', async () => {
  await show({ ...draft, draft: false })
  let refuse = () => {}
  mocks.stream.mockImplementation(async function* () {
    yield* []
    await new Promise<void>((resolve) => {
      refuse = resolve
    })
    throw new Error('the connection is gone')
  })
  mocks.arrived.mockResolvedValue(undefined)
  await background()
  await show({ ...draft, id: 'c-next' })
  refuse()
  await vi.waitFor(() =>
    expect(backgroundNotices()).toMatchObject([
      { chatId: 'c-new', unsure: true },
    ]),
  )
})

it('has nothing to say any more once the message is sent again', async () => {
  mocks.start.mockResolvedValueOnce([
    { chatId: 'c-new', state: 'draft', reason: 'disk full', notices: [] },
  ])
  await background()
  expect(backgroundNotices()).toHaveLength(1)
  await act(async () => mocks.composer?.onSubmit?.(go))
  expect(backgroundNotices()).toEqual([])
})

it('hands on the model in sight, also from a chat that has started', async () => {
  // Its model is only known from the last reply.
  const reply = {
    id: 'r',
    role: 'assistant',
    content: 'Done',
    model: 'openai::one',
    createdAt: 1,
  } as Conversation['messages'][number]
  await show({ ...draft, draft: false, model: null, messages: [reply] })
  await background()
  expect(mocks.next).toHaveBeenCalledWith(
    expect.objectContaining({ model: 'openai::one' }),
  )
})
