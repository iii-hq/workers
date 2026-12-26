// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import type { ComposerSubmitPayload } from './composer/host'
import type { HarnessChoice } from './model-picker/types'

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  composer: null as null | {
    harnessChoice?: HarnessChoice
    submitBlocked?: boolean
    onSubmit: (p: ComposerSubmitPayload) => Promise<void>
  },
  switchOptions: null as null | {
    onSwitched: (
      harness: string,
      pick?: { model: string | null; effort: string },
    ) => void
    onNotice: (text: string) => void
  },
  request: vi.fn(),
  followMove: vi.fn(async () => {}),
  pending: false,
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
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
vi.mock('./use-harness-switch', () => ({
  useHarnessSwitch: (options: NonNullable<typeof mocks.switchOptions>) => {
    mocks.switchOptions = options
    return {
      request: mocks.request,
      followMove: mocks.followMove,
      dialog: null,
      pending: mocks.pending,
    }
  },
}))

import { ChatView } from './ChatView'

const agent = (id: string, name: string): HarnessEntry => ({
  id,
  name,
  description: '',
  worker: 'acp-client',
  state: 'ready',
  capabilities: {
    ...ALL_HARNESS_CAPABILITIES,
    switch_from: true,
    switch_to: true,
  },
})
const claude = agent('claude-code', 'Claude Code')
const started: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: 'anthropic::claude-sonnet-5-5',
  harness: 'codex',
  started: true,
  hydrated: true,
  status: 'idle',
  messages: [{ id: 'e1', role: 'assistant', content: 'Done.', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}
const choice = () => {
  const given = mocks.composer?.harnessChoice
  if (!given) throw new Error('the Composer got no harnesses')
  return given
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
  mocks.call.mockReset().mockRejectedValue(new Error('no engine in tests'))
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
    getDraftAttachments: () => undefined,
    setDraftText: vi.fn(),
    setDraftAttachments: vi.fn(),
    saveDetails: vi.fn(),
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
    setHarness: vi.fn(),
    setModelOptions: vi.fn(),
    newChatModel: () => null,
  }
  mocks.composer = null
  mocks.pending = false
  setChatCapabilitiesForTests({ harnesses: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [BUILT_IN_HARNESS, agent('codex', 'Codex'), claude],
  })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

async function open(
  conversation: Conversation,
  backend = {
    id: 'mock',
    stream: vi.fn(async function* () {}),
  } as unknown as ChatBackend,
) {
  const noop = vi.fn()
  const onAppendMessage = vi.fn()
  const onUpdateModel = vi.fn()
  const onUpdateThinkingLevel = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          key={conversation.id}
          conversation={conversation}
          backend={backend}
          modelOptions={[
            {
              id: 'anthropic::claude-sonnet-5-5',
              label: 'Claude Sonnet 5.5',
            },
          ]}
          catalogLoading={false}
          onUpdateModel={onUpdateModel}
          onUpdateThinkingLevel={onUpdateThinkingLevel}
          onUpdateWorkingDir={noop}
          onAppendMessage={onAppendMessage}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
  return { onAppendMessage, onUpdateModel, onUpdateThinkingLevel }
}

it('tells a started chat where it can go, and what a pick does', async () => {
  await open(started)
  expect(choice().reasonFor(claude)).toBeNull()
  expect(choice().note).toContain('continues this chat there')
  expect(choice().reasonFor(BUILT_IN_HARNESS)).toBe(
    'iii can’t take over a chat yet',
  )
})

it('says what a harness needs before it can be used', async () => {
  await open(started)
  const signedOut = { ...claude, state: 'sign_in' as const }
  expect(choice().reasonFor(signedOut)).toBe('Sign in')
  expect(choice().reasonFor({ ...signedOut, detail: 'Run it' })).toBe('Run it')
})

it('keeps the harnesses waiting while a turn runs', async () => {
  await open({ ...started, status: 'working' })
  expect(choice().reasonFor(claude)).toBe('Wait for the current turn to finish')
})

const PICK = { model: 'claude-code::opus', effort: 'high' }

it('asks the switch when a started chat picks in another harness', async () => {
  await open(started)
  let asks: boolean | undefined
  await act(async () => {
    asks = choice().onPick(claude, PICK.model, PICK.effort).asks
  })
  expect(asks).toBe(true)
  expect(mocks.request).toHaveBeenCalledWith(claude, PICK)
  expect(mocks.ctx?.setHarness).not.toHaveBeenCalled()
})

it('lets a draft pick its harness and model in place', async () => {
  const { onUpdateModel, onUpdateThinkingLevel } = await open({
    ...started,
    id: 'new',
    draft: true,
    started: false,
    messages: [],
    model: null,
  })
  expect(choice().note).toBeNull()
  await act(async () => {
    choice().onPick(claude, PICK.model, PICK.effort)
  })
  expect(mocks.ctx?.setHarness).toHaveBeenCalledWith(
    'new',
    'claude-code',
    PICK.model,
    // Chosen by hand: the default for new chats leaves it alone.
    true,
  )
  expect(onUpdateModel).toHaveBeenCalledWith('new', PICK.model)
  expect(onUpdateThinkingLevel).toHaveBeenCalledWith('new', 'high')
  expect(mocks.request).not.toHaveBeenCalled()
})

it('moves the chat once the switch is done, onto the model picked with it', async () => {
  const { onUpdateModel, onUpdateThinkingLevel } = await open(started)
  act(() => mocks.switchOptions?.onSwitched('claude-code', PICK))
  expect(mocks.ctx?.setHarness).toHaveBeenCalledWith('s-1', 'claude-code')
  // What was chosen for the old agent's model does not go along.
  expect(mocks.ctx?.setModelOptions).toHaveBeenCalledWith('s-1', undefined)
  expect(onUpdateModel).toHaveBeenCalledWith('s-1', PICK.model)
  expect(onUpdateThinkingLevel).toHaveBeenCalledWith('s-1', 'high')
})

it('follows a chat moved elsewhere without picking a model for it', async () => {
  const { onUpdateModel } = await open(started)
  act(() => mocks.switchOptions?.onSwitched('claude-code'))
  expect(mocks.ctx?.setHarness).toHaveBeenCalledWith('s-1', 'claude-code')
  expect(onUpdateModel).not.toHaveBeenCalled()
})

it('writes a switch notice as a warn row and announces it', async () => {
  const { onAppendMessage } = await open(started)
  const text =
    'This chat has observers that would notify it: deploy finished. Remove them, then switch.'
  act(() => mocks.switchOptions?.onNotice(text))
  expect(onAppendMessage).toHaveBeenCalledWith(
    's-1',
    expect.objectContaining({ role: 'system', tone: 'warn', content: text }),
  )
  expect(
    [...host.querySelectorAll('[aria-live="assertive"]')].some(
      (n) => n.textContent === text,
    ),
  ).toBe(true)
})

it('holds sends and the picker while a switch runs', async () => {
  mocks.pending = true
  const stream = vi.fn(async function* () {})
  await open(started, { id: 'mock', stream } as unknown as ChatBackend)
  expect(choice().reasonFor(claude)).toBe('This chat can’t switch now')
  expect(mocks.composer?.submitBlocked).toBe(true)
  await act(async () =>
    mocks.composer?.onSubmit({ text: 'hi', attachments: [] }),
  )
  expect(stream).not.toHaveBeenCalled()
})

it('follows a moved chat instead of drawing a failure card', async () => {
  mocks.ctx = null // the send path needs no conversations context
  const stream = vi.fn(async function* () {
    yield {
      kind: 'stop-reason',
      reason: 'error',
      code: 'harness_mismatch',
      message: 'harness::send failed — moved',
    }
    yield { kind: 'assistant-end' }
  })
  const { onAppendMessage } = await open(started, {
    id: 'mock',
    stream,
  } as unknown as ChatBackend)
  await act(async () =>
    mocks.composer?.onSubmit({ text: 'hi', attachments: [] }),
  )
  expect(stream).toHaveBeenCalled()
  expect(mocks.followMove).toHaveBeenCalledWith('harness::send failed — moved')
  expect(
    onAppendMessage.mock.calls.map(([, message]) => message.kind),
  ).not.toContain('turn-failure')
})

it('a send refused as harness_mismatch puts the message back in the composer', async () => {
  let draft: string | undefined
  if (!mocks.ctx) throw new Error('no conversations context')
  mocks.ctx.getDraftText = () => draft
  mocks.ctx.setDraftText = (_id: string, text: string) => {
    draft = text
  }
  const stream = vi.fn(async function* () {
    yield {
      kind: 'stop-reason',
      reason: 'error',
      code: 'harness_mismatch',
      message: 'harness::send failed — moved',
    }
    yield { kind: 'assistant-end' }
  })
  const { onAppendMessage } = await open(started, {
    id: 'mock',
    stream,
  } as unknown as ChatBackend)
  await act(async () =>
    mocks.composer?.onSubmit({ text: 'Fix the parser', attachments: [] }),
  )
  expect(draft).toBe('Fix the parser')
  expect(mocks.followMove).toHaveBeenCalledWith('harness::send failed — moved')
  expect(
    onAppendMessage.mock.calls.map(([, message]) => message.kind),
  ).not.toContain('turn-failure')
})
