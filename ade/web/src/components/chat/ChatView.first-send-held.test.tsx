// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { StreamEvent } from '@/lib/backend/types'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { ChatStart } from '@/lib/chat-start'
import {
  forgetPageForTests,
  heldMessages,
  isMessageHeld,
} from '@/lib/held-message'
import type { Attachment, Conversation, Message } from '@/types/chat'
import type { ComposerSubmitPayload } from './composer/host'

/** A new chat's first message, from its session until the harness has it. */

const mocks = vi.hoisted(() => ({
  models: [{ id: 'openai::one', label: 'one' }],
  keys: ['openai::one'],
  none: [] as never[],
  start: vi.fn<() => Promise<ChatStart | null>>(),
  upload: vi.fn(),
  gone: false,
  draft: {} as { text?: string; attachments?: Attachment[] },
  submit: (_: ComposerSubmitPayload): Promise<void> | undefined => undefined,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => Promise.reject(new Error('no engine in tests')),
  }),
}))
vi.mock('@/lib/chat-start', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  startNewChat: mocks.start,
}))
vi.mock('@/lib/attachments/store', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  uploadAttachments: mocks.upload,
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  activateWorkingDir: async (path: string) =>
    mocks.gone
      ? { status: 'recovered', path: '/w/default' }
      : { status: 'valid', path },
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
    ensureSession: async () => {},
    hasConversation: () => true,
    getDraftText: () => mocks.draft.text,
    setDraftText: (_id: string, text: string) => {
      mocks.draft.text = text
    },
    getDraftAttachments: () => mocks.draft.attachments,
    setDraftAttachments: (_id: string, attachments: Attachment[]) => {
      mocks.draft.attachments = attachments
    },
    settleUnsentMessage: vi.fn(),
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
    catalogLoading: false,
    presentProviders: mocks.none,
    listHarness: null,
    refresh: async () => {},
  }),
}))
vi.mock('./Composer', () => ({
  Composer: (props: { onSubmit: typeof mocks.submit }) => {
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
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

/** The browser's store of files: it outlives the page. */
function fileStore() {
  const kept = new Map<string, unknown>()
  const ask = (result?: unknown) => {
    const request = { result, onsuccess: () => {} }
    queueMicrotask(() => request.onsuccess())
    return request
  }
  const store = {
    put: (value: unknown, id: string) => ask(void kept.set(id, value)),
    get: (id: string) => ask(kept.get(id)),
    delete: (id: string) => ask(void kept.delete(id)),
  }
  const transaction = () => ({ objectStore: () => store })
  return { open: () => ask({ transaction, close: () => {} }) }
}

const draft = {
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
const plan = new File(['x'], 'plan.pdf', { type: 'application/pdf' })
const message: ComposerSubmitPayload = {
  text: 'Read this',
  attachments: [
    { id: 'f', name: plan.name, size: 1, type: plan.type, file: plan },
  ],
}
const forever = () => new Promise<never>(() => {})

let root: Root
let said: Message[]
let backend: Partial<ChatBackend>
let mounts = 0
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('indexedDB', fileStore())
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  setChatCapabilitiesForTests({ chatSettings: true, projects: true })
  localStorage.clear()
  sessionStorage.clear()
  forgetPageForTests()
  vi.clearAllMocks()
  mocks.start.mockResolvedValue(null)
  mocks.upload.mockResolvedValue({ uploaded: [], blocks: [], failures: [] })
  mocks.gone = false
  mocks.draft = {}
  said = []
  backend = {
    id: 'real',
    stream: vi.fn(async function* () {
      yield await forever()
    }),
    hasMessage: vi.fn(async () => false),
    contextUsage: async () => null,
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

/** Until it is so, however busy the machine is. */
const until = (isSo: () => void) =>
  vi.waitFor(async () => {
    await act(async () => {})
    isSo()
  })
async function show(conversation: Conversation) {
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          key={++mounts}
          conversation={conversation}
          backend={backend as ChatBackend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={(_id, m) => said.push(m)}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  await act(async () => {})
}
async function send(conversation = draft) {
  await show(conversation)
  await act(async () => void mocks.submit(message))
}
/** Only what the browser and the engine keep is left; the chat is no draft. */
async function reload() {
  await act(async () => root.unmount())
  forgetPageForTests()
  mocks.draft = {}
  said = []
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await show({ ...draft, draft: undefined, started: true })
}
const notices = () =>
  said
    .filter((m) => m.role === 'system')
    .map((m) => m.content)
    .join()
const options = () =>
  vi.mocked(backend.stream as ChatBackend['stream']).mock.calls[0][2]

it('is back with its file after a reload during the upload', async () => {
  mocks.upload.mockImplementation(forever)
  await send()
  await until(() => expect(mocks.upload).toHaveBeenCalledOnce())
  expect(backend.stream).not.toHaveBeenCalled()
  await reload()
  await until(() => expect(mocks.draft).toEqual(message))
  // It never went out, so there is nothing to look for.
  expect(notices()).toBe('')
  expect(isMessageHeld('c-new')).toBe(true)
})

it.each([
  ['the harness has it', true, undefined, ''],
  ['nobody can tell', undefined, 'Read this', 'It may have arrived'],
])(
  'after a reload before the answer, when %s',
  async (_when, has, text, notice) => {
    await send()
    await until(() => expect(options()?.messageId).toBeTruthy())
    vi.mocked(backend.hasMessage as () => unknown).mockResolvedValue(has)
    await reload()
    await until(() => {
      expect(backend.hasMessage).toHaveBeenCalledWith(
        'c-new',
        `e_idem_${options()?.messageId}`,
      )
      expect(mocks.draft.text).toBe(text)
      expect(notices()).toContain(notice)
      expect(isMessageHeld('c-new')).toBe(!has)
    })
  },
)

it('is let go once the harness has answered', async () => {
  await send()
  await until(() => expect(options()?.onSent).toBeTruthy())
  expect(isMessageHeld('c-new')).toBe(true)
  options()?.onSent?.()
  expect(isMessageHeld('c-new')).toBe(false)
  await reload()
  expect(mocks.draft).toEqual({})
})

it('stays held in the queue of a chat that works, until it is taken', async () => {
  let take = () => {}
  backend.queueMessage = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        take = resolve
      }),
  )
  await send({ ...draft, status: 'working' })
  await until(() => expect(backend.queueMessage).toHaveBeenCalledOnce())
  expect(isMessageHeld('c-new')).toBe(true)
  await act(async () => take())
  await until(() => expect(isMessageHeld('c-new')).toBe(false))
})

/** Back in the composer, and held until the session has it as its draft. */
async function expectReturned() {
  await until(() => {
    expect(mocks.draft).toEqual(message)
    expect(heldMessages(true)).toMatchObject([{ returned: true }])
  })
  await reload()
  await until(() => expect(mocks.draft).toEqual(message))
}

it('is a draft again, over a reload too, when the send is refused', async () => {
  backend.stream = vi.fn(async function* (): AsyncGenerator<StreamEvent> {
    yield {
      kind: 'stop-reason',
      reason: 'error',
      message: 'harness::send failed — down',
    }
  })
  await send()
  await expectReturned()
})

it('is a draft again when the refusal comes after a Stop', async () => {
  await send()
  await until(() => expect(options()?.onSendFailed).toBeTruthy())
  await act(async () => options()?.onSendFailed?.(new Error('down')))
  await expectReturned()
})

it('is a draft again when the folder is gone', async () => {
  mocks.gone = true
  await send({ ...draft, keepFolder: true })
  await until(() => expect(notices()).toContain("isn't there any more"))
  expect(backend.stream).not.toHaveBeenCalled()
  mocks.gone = false
  await expectReturned()
})
