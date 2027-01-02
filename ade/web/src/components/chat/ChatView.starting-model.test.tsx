// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { Conversation, Message, ModelOption } from '@/types/chat'
import type { ComposerSubmitPayload } from './composer/host'

const mocks = vi.hoisted(() => ({
  conversations: [] as unknown[],
  models: [{ id: 'claude-code::one', label: 'one' }],
  keys: ['claude-code::one'],
  // Set: the source still reports the list it read for this harness.
  staleHarness: null as string | null,
  // Set: the source's first read failed, so it holds no list at all.
  unread: false,
  none: [] as never[],
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
  setHarness:
    vi.fn<(id: string, harness: string, model?: string | null) => void>(),
  append: vi.fn(),
  stream: vi.fn<ChatBackend['stream']>(async function* () {}),
  composer: null as null | {
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
    modelOptions: { id: string }[]
    catalogLoading?: boolean
    onModelOptionsChange?: unknown
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: mocks.call,
    browserId: 'tab',
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: mocks.conversations,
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
    setHarness: mocks.setHarness,
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }),
}))
vi.mock('@/hooks/use-model-picker-source', () => ({
  // Every harness's list holds one model, read for the harness asked.
  useModelPickerSource: (
    _backend: string,
    enabled: boolean,
    opts?: { harness?: string },
  ) => ({
    modelOptions: enabled ? mocks.models : mocks.none,
    catalogKeys: enabled ? mocks.keys : mocks.none,
    catalogLoading: false,
    presentProviders: mocks.none,
    listHarness:
      enabled && !mocks.unread
        ? (mocks.staleHarness ?? opts?.harness ?? null)
        : null,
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
  contextUsage: async () => null,
} as unknown as ChatBackend
const ask: Message = { id: 'e_u1', role: 'user', content: 'Go', createdAt: 1 }
const reply = (agent: string, model: string): Message => ({
  id: 'e_a1',
  role: 'assistant',
  content: 'Done',
  agent,
  provider: agent,
  model,
  createdAt: 2,
})
// Switched from codex to claude-code: the switch cleared the stored model.
const switched: Conversation = {
  id: 'c-sw',
  title: 'Fix the parser',
  harness: 'claude-code',
  model: null,
  status: 'done',
  hydrated: true,
  started: true,
  messages: [ask, reply('codex', 'gpt-5.5')],
  createdAt: 1,
  updatedAt: 2,
}

let root: Root
let host: HTMLDivElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  setChatCapabilitiesForTests({ harnesses: true, harnessModels: true })
  localStorage.clear()
  mocks.call.mockReset().mockRejectedValue(new Error('no engine in tests'))
  mocks.setHarness.mockReset()
  mocks.append.mockReset()
  mocks.stream.mockClear()
  mocks.composer = null
  mocks.staleHarness = null
  mocks.unread = false
  mocks.models = [{ id: 'claude-code::one', label: 'one' }]
  mocks.keys = ['claude-code::one']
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

async function open(
  conversation: Conversation,
  modelOptions: ModelOption[] = [],
) {
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          key={conversation.id}
          conversation={conversation}
          backend={backend}
          modelOptions={modelOptions}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={mocks.append}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
}
const send = () =>
  act(async () => mocks.composer?.onSubmit({ text: 'Go on', attachments: [] }))

it("gives a chat switched to another agent that agent's starting model", async () => {
  await open(switched)
  expect(mocks.setHarness).toHaveBeenCalledWith(
    'c-sw',
    'claude-code',
    'claude-code::one',
  )
})

it('leaves a chat whose own agent named its model, and one switched back to the agent that did', async () => {
  await open({
    ...switched,
    messages: [ask, reply('claude-code', 'claude-opus-5-5')],
  })
  // Switched back to codex: codex's own earlier reply names gpt-5.5, which codex takes.
  await open({ ...switched, id: 'c-back', harness: 'codex' })
  expect(mocks.setHarness).not.toHaveBeenCalled()
})

it('leaves an iii chat and a read-only one', async () => {
  await open({ ...switched, id: 'c-iii', harness: undefined })
  await open({ ...switched, id: 'c-ro', sessionMetadata: { read_only: true } })
  expect(mocks.setHarness).not.toHaveBeenCalled()
})

it("gives an imported chat that continues in its agent that agent's starting model", async () => {
  // No turn yet: without this answer the chat never learns it, and the setup
  // line could never show.
  mocks.call.mockImplementation(async (id) =>
    id === 'harness::status'
      ? null
      : Promise.reject(new Error('no engine in tests')),
  )
  const continued: Conversation = {
    ...switched,
    id: 'c-cont',
    harness: 'acp-codex',
    workingDir: '/work/app',
    sessionMetadata: {
      external_source: 'codex',
      external_session_id: 'x',
      source_cwd: '/work/app',
    },
  }
  await open(continued)
  expect(mocks.setHarness).toHaveBeenCalledWith(
    'c-cont',
    'acp-codex',
    'claude-code::one',
  )
  expect(host.innerHTML).toContain('Choose an ADE model and working directory')
  await open({ ...continued, model: 'claude-code::one' })
  expect(host.innerHTML).not.toContain(
    'Choose an ADE model and working directory',
  )
})

it("sends the first message after a switch on the new agent's model, never the old one", async () => {
  await open({ ...switched, model: 'claude-code::one' })
  await send()
  expect(mocks.stream).toHaveBeenCalledWith(
    'Go on',
    'claude-code::one',
    expect.objectContaining({ harness: 'claude-code' }),
  )
  mocks.stream.mockClear()
  // Before the starting model landed: a notice, and nothing goes out on gpt-5.5.
  await open({ ...switched, id: 'c-sw2' })
  await send()
  expect(mocks.stream).not.toHaveBeenCalled()
  expect(mocks.append).toHaveBeenCalledWith(
    'c-sw2',
    expect.objectContaining({ content: 'select a model before sending.' }),
  )
})

it('a message waits for the starting model, and only while one comes', async () => {
  // Right after the switch: the list here is still the earlier agent's.
  mocks.staleHarness = 'codex'
  await open(switched)
  expect(mocks.composer).toMatchObject({
    submitBlocked: true,
    holdSubmit: true,
  })
  // Read, but not on the chat yet.
  mocks.staleHarness = null
  await open(switched)
  expect(mocks.composer).toMatchObject({
    submitBlocked: true,
    holdSubmit: true,
  })
  await open({ ...switched, model: 'claude-code::one' })
  expect(mocks.composer).toMatchObject({
    submitBlocked: false,
    holdSubmit: false,
  })
  // A list without a model: nothing comes, so the chat asks for one.
  mocks.models = []
  mocks.keys = []
  await open({ ...switched, id: 'c-none' })
  expect(mocks.composer).toMatchObject({
    submitBlocked: false,
    holdSubmit: false,
  })
})

it('a message does not wait forever for a list that never comes', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    mocks.staleHarness = 'codex'
    await open(switched)
    await act(async () => vi.advanceTimersByTimeAsync(14_000))
    expect(mocks.composer).toMatchObject({ submitBlocked: true })
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    expect(mocks.composer).toMatchObject({
      submitBlocked: false,
      holdSubmit: false,
    })
  } finally {
    vi.useRealTimers()
  }
})

it('does not pick a starting model before the transcript is read', async () => {
  await open({ ...switched, hydrated: false, messages: [] })
  expect(mocks.setHarness).not.toHaveBeenCalled()
  await open({
    ...switched,
    messages: [ask, reply('claude-code', 'claude-opus-5-5')],
  })
  expect(mocks.setHarness).not.toHaveBeenCalled()
})

it("picks the starting model once the transcript shows only the earlier harness's replies", async () => {
  await open({ ...switched, hydrated: false, messages: [] })
  expect(mocks.setHarness).not.toHaveBeenCalled()
  await open(switched)
  expect(mocks.setHarness).toHaveBeenCalledTimes(1)
  expect(mocks.setHarness).toHaveBeenCalledWith(
    'c-sw',
    'claude-code',
    'claude-code::one',
  )
})

it("does not offer the earlier harness's models while the new list is read", async () => {
  mocks.staleHarness = 'codex'
  mocks.models = [{ id: 'codex::gpt-5.5', label: 'gpt-5.5' }]
  mocks.keys = ['codex::gpt-5.5']
  await open(switched)
  expect(mocks.composer?.modelOptions).toEqual([])
  expect(mocks.composer?.catalogLoading).toBe(true)
  expect(mocks.setHarness).not.toHaveBeenCalled()
  mocks.staleHarness = null
  mocks.models = [{ id: 'claude-code::one', label: 'one' }]
  mocks.keys = ['claude-code::one']
  await open({ ...switched })
  expect(mocks.composer?.modelOptions).toEqual(mocks.models)
  expect(mocks.composer?.catalogLoading).toBe(false)
})

it('a list that could not be read shows no loading state', async () => {
  mocks.unread = true
  mocks.models = []
  mocks.keys = []
  await open(switched)
  expect(mocks.composer?.catalogLoading).toBe(false)
  expect(mocks.composer?.modelOptions).toEqual([])
})

it('a draft gets its starting model before any transcript read', async () => {
  await open({
    ...switched,
    id: 'c-draft',
    draft: true,
    started: false,
    hydrated: false,
    messages: [],
  })
  expect(mocks.setHarness).toHaveBeenCalledWith(
    'c-draft',
    'claude-code',
    'claude-code::one',
  )
})

it('sends all options of the model once the chat chose one, and none the next model lacks', async () => {
  const effort = {
    id: 'effort',
    label: 'Reasoning',
    type: 'select' as const,
    options: [{ id: 'high', label: 'High', isDefault: true }],
  }
  const ultracode = {
    id: 'ultracode',
    label: 'Ultracode',
    type: 'boolean' as const,
  }
  const models: ModelOption[] = [
    {
      id: 'claude-code::one',
      label: 'one',
      optionDescriptors: [effort, ultracode],
    },
    { id: 'claude-code::two', label: 'two', optionDescriptors: [effort] },
    { id: 'claude-code::three', label: 'three' },
  ]
  mocks.models = models as typeof mocks.models
  const chat: Conversation = {
    ...switched,
    model: 'claude-code::one',
    thinkingLevel: 'high',
  }
  const sent = async (over: Partial<Conversation>) => {
    mocks.stream.mockClear()
    await open(
      { ...chat, id: `c-${JSON.stringify(over)}`, ...over },
      // iii's own models come with the page, another harness's are read.
      over.harness === 'iii' ? (models as ModelOption[]) : [],
    )
    await send()
    return mocks.stream.mock.calls[0]?.[2]?.modelOptions
  }
  expect(await sent({})).toBeUndefined()
  const modelOptions = [{ id: 'ultracode', value: true }]
  const high = { id: 'effort', value: 'high' }
  expect(await sent({ modelOptions })).toEqual([high, ...modelOptions])
  expect(await sent({ modelOptions, model: 'claude-code::two' })).toEqual([
    high,
  ])
  expect(await sent({ modelOptions, model: 'claude-code::three' })).toEqual([])
  // iii's profile names an effort, which counts for one that is left out, so
  // Default is named.
  expect(
    await sent({
      harness: 'iii',
      modelOptions,
      thinkingLevel: 'default',
      agentProfile: { id: 'p', name: 'P', reasoningEffort: 'max' },
    }),
  ).toEqual([{ id: 'effort', value: 'default' }, ...modelOptions])
  expect(
    await sent({
      modelOptions,
      model: 'claude-code::three',
      thinkingLevel: 'default',
      agentProfile: { id: 'p', name: 'P', reasoningEffort: 'max' },
    }),
  ).toEqual([])
})

it('looks the model up when a send comes before the page has read the list', async () => {
  mocks.unread = true
  mocks.models = []
  mocks.call.mockImplementation(async (id) => {
    if (id !== 'harness::harnesses::models') throw new Error('not here')
    return {
      providers: [],
      model_options: true,
      models: [
        {
          id: 'one',
          provider: 'claude-code',
          option_descriptors: [
            { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
          ],
        },
      ],
    }
  })
  const modelOptions = [{ id: 'ultracode', value: true }]
  await open({ ...switched, model: 'claude-code::one', modelOptions })
  await send()
  expect(mocks.stream.mock.calls[0]?.[2]?.modelOptions).toEqual(modelOptions)
})

it('gives the message back when the harness does not say what the model takes', async () => {
  mocks.unread = true
  mocks.models = []
  mocks.call.mockRejectedValue(new Error('timed out'))
  await open({
    ...switched,
    model: 'claude-code::one',
    modelOptions: [{ id: 'ultracode', value: true }],
  })
  mocks.append.mockClear()
  await send()
  expect(mocks.stream).not.toHaveBeenCalled()
  // Only the notice: no bubble of a message that never went out.
  expect(mocks.append.mock.calls.map(([, message]) => message)).toEqual([
    expect.objectContaining({
      content: expect.stringContaining(
        "the model's options could not be read, so nothing was sent",
      ),
    }),
  ])
})

it('does not wait for the model’s options with /compact, which takes none', async () => {
  mocks.unread = true
  mocks.models = []
  mocks.call.mockRejectedValue(new Error('timed out'))
  await open({
    ...switched,
    id: 'c-compact',
    model: 'claude-code::one',
    modelOptions: [{ id: 'ultracode', value: true }],
  })
  mocks.append.mockClear()
  await act(async () =>
    mocks.composer?.onSubmit({ text: '/compact', attachments: [] }),
  )
  // Claude Code has the command itself: it is a message there.
  expect(mocks.stream).toHaveBeenCalledTimes(1)
})

it('takes no option into the chat while the agent that keeps them restarts', async () => {
  const has = (optionHarnesses: string[]) =>
    act(async () =>
      setChatCapabilitiesForTests({
        harnesses: true,
        harnessModels: true,
        optionHarnesses,
      }),
    )
  const chat = { ...switched, model: 'claude-code::one' }
  await has([])
  await open(chat)
  // An agent without options of its own: the chat keeps them.
  expect(mocks.composer?.onModelOptionsChange).toBeTypeOf('function')
  await has(['claude-code'])
  await open(chat)
  expect(mocks.composer?.onModelOptionsChange).toBeUndefined()
  // Its functions are gone for the moment; it still is the one that keeps them.
  await has([])
  await open(chat)
  expect(mocks.composer?.onModelOptionsChange).toBeUndefined()
})
