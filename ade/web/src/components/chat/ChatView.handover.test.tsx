// @vitest-environment jsdom
import { act, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetHarnessModelsForTests } from '@/hooks/use-harness-models'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { onComposerFocusRequest } from '@/lib/composer-insert'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import {
  type HarnessSwitchEntry,
  parseHarnessSwitch,
} from '@/lib/sessions/handover'
import type { StoredPick } from '@/lib/sessions/pending-handover'
import type { Conversation } from '@/types/chat'
import type { ComposerProps } from './Composer'

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  composer: null as unknown,
  thinking: undefined as string | undefined,
  call: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/models-catalog', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  subscribeHarnessModelChanges: async () => () => {},
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./Composer', () => ({
  Composer: (props: unknown) => {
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
  MessageList: (props: { footer?: ReactNode; thinkingDetail?: string }) => {
    mocks.thinking = props.thinkingDetail
    return props.footer ?? null
  },
}))

import { ChatView } from './ChatView'

const agent = (id: string, name: string, over = {}): HarnessEntry => ({
  id,
  name,
  description: '',
  worker: 'acp-client',
  state: 'ready',
  capabilities: {
    ...ALL_HARNESS_CAPABILITIES,
    profiles: false,
    switch_from: true,
    switch_to: true,
    ...over,
  },
})
const iii: HarnessEntry = {
  ...BUILT_IN_HARNESS,
  capabilities: {
    ...ALL_HARNESS_CAPABILITIES,
    switch_from: true,
    switch_to: true,
  },
}
const codex = agent('codex', 'Codex')
const claude = agent('claude-code', 'Claude Code', { compact: false })
const OPUS = 'anthropic::opus'
const SONNET = 'anthropic::sonnet'
const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: 'openai::gpt',
  thinkingLevel: 'low',
  harness: 'codex',
  started: true,
  hydrated: true,
  status: 'idle',
  messages: [{ id: 'e1', role: 'assistant', content: 'Done.', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}
const pending = {
  pending_handover: {
    harness: 'claude-code',
    name: 'Claude Code',
    model: OPUS,
    thinking_level: 'high',
  },
}

let root: Root
let host: HTMLDivElement
let draft: { text: string; files: unknown[] }
let pickElsewhere: (pick: StoredPick | null) => void
const settled = vi.fn()
const pickHarness = vi.fn()
const switchHarness = vi.fn()
const stream = vi.fn()
const queueMessage = vi.fn()
const onAppendMessage = vi.fn()
const onUpdateModel = vi.fn()
const onUpdateThinkingLevel = vi.fn()

const waitsForMessage = (waits: boolean) =>
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [iii, codex, claude],
    ...(waits ? { switchesWithNextMessage: true } : {}),
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  vi.clearAllMocks()
  resetHarnessModelsForTests()
  mocks.call.mockReset().mockImplementation(async (id: string) => {
    if (id === 'approval::confirm-move')
      return { confirmed_at: Date.now(), until: Date.now() + 60000 }
    if (id !== 'harness::harnesses::models') throw new Error('no engine')
    return {
      providers: [{ id: 'anthropic', display_name: 'Anthropic' }],
      models: [
        { id: 'opus', provider: 'anthropic', display_name: 'Opus 5.6' },
        { id: 'sonnet', provider: 'anthropic', display_name: 'Sonnet 5.6' },
      ],
    }
  })
  pickHarness.mockReset().mockImplementation(async (_id, harness, choice) => ({
    status: 'picked',
    pending: choice
      ? { harness, model: choice.model, thinking_level: choice.thinkingLevel }
      : null,
  }))
  stream.mockReset().mockImplementation(async function* () {
    yield { kind: 'assistant-end' }
  })
  queueMessage.mockReset()
  setChatCapabilitiesForTests({ harnesses: true })
  waitsForMessage(true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

async function open(over: Partial<Conversation> = {}) {
  draft = { text: '', files: [] }
  function Host() {
    const [conversation, set] = useState<Conversation>({ ...chat, ...over })
    pickElsewhere = (pick) =>
      set((c) => ({
        ...c,
        sessionMetadata: pick ? { pending_handover: pick } : {},
      }))
    mocks.ctx = {
      conversations: [],
      connectionState: 'connected',
      harnessStatus: {
        present: true,
        loading: false,
        installing: false,
        error: null,
      },
      getDraftText: () => draft.text,
      getDraftAttachments: () => draft.files,
      setDraftText: (_id: string, text: string) => {
        draft.text = text
      },
      setDraftAttachments: (_id: string, files: unknown[]) => {
        draft.files = files
      },
      saveDetails: vi.fn(),
      settleUnsentMessage: settled,
      newChatModel: () => null,
      setHarness: vi.fn(),
      setModelOptions: vi.fn(),
      setPendingHandover: (_id: string, pick: StoredPick | null) =>
        pickElsewhere(pick),
    }
    return (
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={
            {
              id: 'mock',
              stream,
              queueMessage,
              pickHarness,
              switchHarness,
            } as unknown as ChatBackend
          }
          modelOptions={[{ id: 'openai::gpt', label: 'GPT-6 Astra' }]}
          catalogLoading={false}
          onUpdateModel={onUpdateModel}
          onUpdateThinkingLevel={onUpdateThinkingLevel}
          onUpdateWorkingDir={vi.fn()}
          onAppendMessage={onAppendMessage}
          onPatchMessage={vi.fn()}
          onCompactConversation={vi.fn()}
        />
      </TooltipProvider>
    )
  }
  await act(async () => root.render(<Host />))
  await act(async () => vi.dynamicImportSettled())
}

const composer = () => mocks.composer as ComposerProps
const choice = () => {
  const given = composer().harnessChoice
  if (!given) throw new Error('the Composer got no harnesses')
  return given
}
const send = (text: string, attachments: unknown[] = []) =>
  act(async () => {
    await composer().onSubmit({ text, attachments } as never)
  })
const sent = () => stream.mock.lastCall as [string, string, object]
const line = () => host.querySelector('[data-handover="pending"]')
const notices = () => onAppendMessage.mock.calls.map(([, m]) => m)
const notice = (text: string) =>
  expect.objectContaining({ role: 'system', tone: 'warn', content: text })

it('stores a pick, asks nothing, and shows it at the end of the chat', async () => {
  await open()
  expect(line()).toBeNull()
  expect(choice().note).toBe(
    'A model of another harness takes this chat over with your next message.',
  )
  const before = choice().interruptions
  await act(async () => {
    // The picker stays open, for the effort of what was picked.
    expect(choice().onPick(claude, OPUS, 'high')).toEqual({ asks: false })
  })
  await act(async () => vi.dynamicImportSettled())
  expect(choice().interruptions).toBe(before)
  expect(pickHarness).toHaveBeenCalledOnce()
  expect(switchHarness).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alertdialog"]')).toBeNull()
  expect(line()?.textContent).toContain(
    'Handover pending from Codex · GPT-6 Astra to Claude Code · Opus 5.6',
  )
  expect(line()?.textContent).toContain('Claude Code (Anthropic) gets')
})

it('keeps the question and the move at once with an older harness', async () => {
  waitsForMessage(false)
  await open({ sessionMetadata: pending })
  expect(line()).toBeNull()
  expect(composer()).toMatchObject({ harness: 'codex', model: 'openai::gpt' })
  expect(choice().note).toContain('You are asked first.')
  await act(async () => {
    expect(choice().onPick(claude, OPUS, 'high')).toEqual({ asks: true })
  })
  expect(document.body.textContent).toContain('Continue in Claude Code?')
  expect(pickHarness).not.toHaveBeenCalled()
})

it('shows what was picked in the picker, and a change there changes the pick', async () => {
  await open({ sessionMetadata: pending })
  expect(composer()).toMatchObject({
    harness: 'claude-code',
    model: OPUS,
    thinkingLevel: 'high',
    speed: 'standard',
  })
  expect(composer().modelOptions?.map(({ id }) => id)).toEqual([
    OPUS,
    'anthropic::sonnet',
  ])
  await act(async () => composer().onThinkingLevelChange('low'))
  await act(async () => void composer().onModelChange('anthropic::sonnet'))
  expect(pickHarness).toHaveBeenLastCalledWith(
    's-1',
    'claude-code',
    expect.objectContaining({
      model: 'anthropic::sonnet',
      thinkingLevel: 'low',
    }),
  )
  // The chat's own agent keeps what it has.
  expect(onUpdateModel).not.toHaveBeenCalled()
  expect(onUpdateThinkingLevel).not.toHaveBeenCalled()
})

it('takes the new agent’s own model and effort where the pick names none', async () => {
  await open({
    sessionMetadata: { pending_handover: { harness: 'claude-code' } },
  })
  expect(composer()).toMatchObject({ model: OPUS, thinkingLevel: 'default' })
})

it('takes the pick back with a model of the agent that has the chat', async () => {
  await open({
    harness: 'iii',
    model: 'openai::gpt',
    sessionMetadata: pending,
  })
  expect(choice().reasonFor(iii)).toBeNull()
  await act(async () => {
    choice().onPick(iii, 'openai::other', 'low')
  })
  expect(pickHarness).toHaveBeenCalledExactlyOnceWith('s-1', 'iii', undefined)
  expect(line()).toBeNull()
  expect(onUpdateModel).toHaveBeenCalledWith('s-1', 'openai::other')
})

it('takes the pick back with the line’s button', async () => {
  await open({ sessionMetadata: pending })
  const stay = [...host.querySelectorAll('button')].find(
    (button) => button.textContent === 'Stay with Codex',
  )
  await act(async () => stay?.click())
  expect(pickHarness).toHaveBeenCalledExactlyOnceWith('s-1', 'codex', undefined)
  expect(line()).toBeNull()
  expect(composer()).toMatchObject({ harness: 'codex', model: 'openai::gpt' })
})

it('puts the caret back into the composer, also when the way back is refused', async () => {
  const onFocus = vi.fn()
  const off = onComposerFocusRequest(onFocus)
  pickHarness.mockResolvedValue({
    status: 'refused',
    code: 'x',
    message: 'No.',
  })
  await open({ sessionMetadata: pending })
  const stay = [...host.querySelectorAll('button')].find(
    (button) => button.textContent === 'Stay with Codex',
  )
  await act(async () => stay?.click())
  expect(line()).not.toBeNull()
  expect(onFocus).toHaveBeenCalledOnce()
  off()
})

it('calls an agent that was removed by the name the chat has for it', async () => {
  const removed = {
    id: 'move',
    role: 'system' as const,
    kind: 'harness-switch' as const,
    tone: 'info' as const,
    content: 'Handed over.',
    createdAt: 1,
    harnessSwitch: parseHarnessSwitch('harness_switch', {
      from: 'codex',
      to: 'acp-two',
      state: 'done',
      old_agent: { name: 'Codex' },
      new_agent: { name: 'Agent Two' },
    }) as HarnessSwitchEntry,
  }
  await open({
    harness: 'acp-two',
    messages: [removed],
    sessionMetadata: pending,
  })
  expect(line()?.textContent).toContain('Agent Two’s memory of this chat ends')
  expect(line()?.textContent).toContain('Stay with Agent Two')
})

it('returns to iii without reviving a previous profile, instructions or skills', async () => {
  await open({
    messages: [],
    agentProfile: { id: 'reviewer', name: 'Reviewer' },
    skills: ['notes'],
    sessionMetadata: {
      earlier_harnesses: [
        { harness: 'iii', model: SONNET, thinking_level: 'high' },
      ],
      pending_handover: { harness: 'iii' },
    },
  })
  expect(composer()).toMatchObject({
    harness: 'iii',
    model: SONNET,
    thinkingLevel: 'high',
  })
  expect(line()?.textContent).toContain('to iii · Sonnet 5.6')
  await send('Go on')
  const [, model, options] = sent()
  expect(model).toBe(SONNET)
  expect(options).toMatchObject({
    harness: 'iii',
    systemPrompt: null,
    skills: undefined,
  })
  expect(options).not.toHaveProperty('agent')
})

it.each(['Manual', 'Auto'])(
  'asks before leaving iii on %s, even for Claude Code',
  async (mode) => {
    const sentence = `Claude Code asks you on ${mode} too, but not about everything iii asks about.`
    const needs_yes = {
      id: `yes_${mode}`,
      sentence,
      mode: mode.toLowerCase(),
      valid_for_ms: 60000,
    }
    const asking = {
      status: 'picked',
      pending: {
        ...pending.pending_handover,
        permissions: sentence,
        needs_yes,
      },
    }
    pickHarness.mockResolvedValueOnce(asking).mockResolvedValueOnce(asking)
    await open({ harness: 'iii' })
    expect(choice().reasonFor(claude)).toBeNull()
    const before = choice().interruptions
    await act(async () => {
      choice().onPick(claude, OPUS, 'high')
    })
    expect(choice().interruptions).not.toBe(before)
    expect(mocks.call).not.toHaveBeenCalledWith(
      'approval::confirm-move',
      expect.anything(),
    )
    expect(line()?.textContent?.split(sentence)).toHaveLength(2)
    await send('Go on')
    expect(stream).not.toHaveBeenCalled()
    expect(draft.text).toBe('Go on')
    const agree = [...host.querySelectorAll('button')].find(
      (button) => button.textContent === 'Agree',
    )
    mocks.call.mockResolvedValueOnce({
      meta: { title: 'Stored title', created_at: 321, harness: 'iii' },
    })
    const time = vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 1000)
    try {
      await act(async () => agree?.click())
    } finally {
      time.mockRestore()
    }
    expect(pickHarness).toHaveBeenCalledTimes(3)
    expect(pickHarness).toHaveBeenLastCalledWith('s-1', 'claude-code', {
      model: OPUS,
      thinkingLevel: 'high',
      speed: 'standard',
    })
    expect(mocks.call).toHaveBeenCalledWith('approval::confirm-move', {
      session_id: 's-1',
      to: 'claude-code',
      title: 'Stored title',
      created_at: 321,
      from: 'iii',
      question_id: needs_yes.id,
      sentence,
      mode: needs_yes.mode,
      until: expect.any(Number),
    })
    expect(stream).not.toHaveBeenCalled()
    await send(draft.text)
    expect(sent()[2]).toMatchObject({ harness: 'claude-code' })
  },
)

it('says what stays with iii', async () => {
  await open({
    harness: 'iii',
    sessionMetadata: pending,
    agentProfile: { id: 'reviewer', name: 'Reviewer' },
    skills: ['notes'],
  })
  expect(line()?.textContent).toContain(
    'The profile Reviewer, the skills and any hooks of this chat stay with iii, and what you always allowed in this chat ends.',
  )
})

it('sends the next message to the picked agent, with what was picked', async () => {
  await open({
    harness: 'iii',
    messages: [],
    agentProfile: { id: 'reviewer', name: 'Reviewer' },
    sessionMetadata: pending,
  })
  await send('Go on')
  const [text, model, options] = sent()
  expect([text, model]).toEqual(['Go on', OPUS])
  expect(options).toMatchObject({
    harness: 'claude-code',
    thinkingLevel: 'high',
    systemPrompt: null,
  })
  expect(options).not.toHaveProperty('agent')
})

it('leaves /compact with the agent that has the chat', async () => {
  await open({ sessionMetadata: pending })
  expect(composer().harnessControls?.compact).toBe(true)
  await send('/compact')
  expect(sent()[1]).toBe('openai::gpt')
  expect(sent()[2]).toMatchObject({ harness: 'codex', thinkingLevel: 'low' })
  // Not even a missing yes to the handover holds it back.
  const asking = {
    ...pending.pending_handover,
    needs_yes: { id: 'yes_1', sentence: 'It may ask less.' },
  }
  await act(async () => pickElsewhere(asking))
  await send('/compact')
  expect(stream).toHaveBeenCalledTimes(2)
  expect(pickHarness).not.toHaveBeenCalled()
  pickHarness.mockResolvedValueOnce({ status: 'picked', pending: asking })
  await send('Go on')
  expect(pickHarness).toHaveBeenCalledOnce()
  expect(stream).toHaveBeenCalledTimes(2)
  expect(draft.text).toBe('Go on')
})

it('offers no speed and no options that a turn there doesn’t take', async () => {
  await open({
    sessionMetadata: {
      pending_handover: {
        ...pending.pending_handover,
        speed: 'fast',
        model_options: [{ id: 'thinking', value: true }],
      },
    },
  })
  expect(composer().onSpeedChange).toBeUndefined()
  expect(composer().onModelOptionsChange).toBeUndefined()
  await send('Go on')
  expect(sent()[2]).toMatchObject({ modelOptions: undefined })
  expect(sent()[2]).not.toMatchObject({ speed: 'fast' })
})

it('names the model that the message was sent to while it waits', async () => {
  let end = () => {}
  stream.mockImplementation(async function* () {
    await new Promise<void>((resolve) => {
      end = resolve
    })
    yield { kind: 'assistant-end' }
  })
  await open({ sessionMetadata: pending })
  act(() => void composer().onSubmit({ text: 'Go on', attachments: [] }))
  await act(async () => {})
  // Another window picks meanwhile: that is for the message after this one.
  await act(async () =>
    pickElsewhere({ harness: 'claude-code', model: SONNET }),
  )
  expect(composer().model).toBe(SONNET)
  expect(mocks.thinking).toContain('Opus')
  await act(async () => end())
})

it('holds messages until the page can show who gets them', async () => {
  vi.useFakeTimers()
  try {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
    await open({ sessionMetadata: pending })
    expect(composer()).toMatchObject({ submitBlocked: true, holdSubmit: true })
    await send('Fix the parser')
    expect(stream).not.toHaveBeenCalled()
    expect(draft.text).toBe('Fix the parser')
    setChatCapabilitiesForTests({ harnesses: true })
    await act(async () => {})
    // Which agents there are is still not read.
    expect(composer().submitBlocked).toBe(true)
    await act(async () => waitsForMessage(true))
    expect(composer()).toMatchObject({
      submitBlocked: false,
      holdSubmit: false,
      harness: 'claude-code',
    })
    expect(line()).not.toBeNull()
  } finally {
    vi.useRealTimers()
  }
})

it('puts what waited for a refused pick into the draft', async () => {
  let answer = (_result: unknown) => {}
  pickHarness.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  await open()
  draft.text = 'Half a thought'
  await act(async () => {
    choice().onPick(claude, OPUS, 'high')
  })
  expect(composer().submitBlocked).toBe(true)
  const held = composer().heldSends as { current: string[] }
  held.current.push('An answer')
  const drops = composer().dropHeld ?? 0
  await act(async () =>
    answer({ status: 'refused', code: 'x', message: 'No.' }),
  )
  expect(composer().submitBlocked).toBe(false)
  expect(composer().dropHeld).toBeGreaterThan(drops)
  // The refusal is the only thing said.
  expect(notices()).toEqual([notice('No.')])
  expect(composer().heldSends?.current).toEqual([])
  expect(draft.text).toBe('Half a thought\n\nAn answer')
  expect(stream).not.toHaveBeenCalled()
})

it('keeps what waits through the question about a gone worker', async () => {
  pickHarness.mockResolvedValueOnce({
    status: 'refused',
    code: 'switch_refused',
    message: 'Gone.',
    workerGone: true,
  })
  await open()
  const drops = composer().dropHeld
  await act(async () => {
    choice().onPick(claude, OPUS, 'high')
  })
  const during = composer().dropHeld
  const yes = [...document.querySelectorAll('button')].find(
    (button) => button.textContent === 'Hand over anyway',
  )
  await act(async () => yes?.click())
  expect(line()).not.toBeNull()
  // Only the pick itself was news: nothing given to it since is taken away.
  expect(during).toBe((drops ?? 0) + 1)
  expect(composer().dropHeld).toBe(during)
})

it('sends nothing when another agent is picked while the message is prepared', async () => {
  setChatCapabilitiesForTests({ harnesses: true, harnessModels: true })
  let read = () => {}
  const answers = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id: string, payload) => {
    if (payload?.harness === 'codex')
      await new Promise<void>((resolve) => {
        read = resolve
      })
    return answers?.(id, payload)
  })
  await open({ modelOptions: [{ id: 'thinking', value: true }] })
  act(() => void composer().onSubmit({ text: 'Fix it', attachments: [] }))
  await act(async () => {})
  await act(async () => pickElsewhere(pending.pending_handover))
  await act(async () => read())
  expect(stream).not.toHaveBeenCalled()
  expect(draft.text).toBe('Fix it')
  expect(notices()).toEqual([
    notice(
      'the next message of this chat goes to another agent now, so nothing was sent.',
    ),
  ])
})

it('takes back a message that was refused for a pick the page can’t show', async () => {
  waitsForMessage(false)
  stream.mockImplementation(async function* () {
    yield {
      kind: 'stop-reason',
      reason: 'error',
      code: 'harness_mismatch',
      message: 'harness::send failed — x',
      handoverRefusal: {
        code: 'harness_mismatch',
        message: 'x',
        pending: 'claude-code',
      },
    }
    yield { kind: 'assistant-end' }
  })
  await open()
  await send('Fix the parser')
  expect(draft.text).toBe('Fix the parser')
  expect(settled).toHaveBeenCalledWith('s-1', expect.any(String), {
    keepRow: false,
  })
  expect(notices().filter(({ role }) => role === 'system')).toEqual([
    notice(
      'The next message of this chat goes to Claude Code now. Your message was not sent: send it again.',
    ),
  ])
})

it('only takes the pick back where a profile fixes iii’s model', async () => {
  const agentProfile = {
    id: 'reviewer',
    name: 'Reviewer',
    model: 'openai::gpt',
  }
  await open({ harness: 'iii', agentProfile })
  expect(composer().modelLockedReason).toContain('Reviewer')
  expect(choice()).toMatchObject({ lockEndsWithHarness: true })
  await act(async () => {
    choice().onPick(claude, OPUS, 'high')
  })
  expect(composer().modelLockedReason).toBeNull()
  await act(async () => {
    choice().onPick(iii, 'openai::other', 'low')
  })
  expect(line()).toBeNull()
  expect(onUpdateModel).not.toHaveBeenCalled()
})

const refusal = {
  code: 'switch_refused',
  reason: 'agent_busy',
  message: 'Codex is still finishing its last turn.',
}
const file = {
  id: 'f1',
  name: 'notes.txt',
  size: 1,
  type: 'text/plain',
  file: new File(['a'], 'notes.txt', { type: 'text/plain' }),
}

it('gives a refused message back whole, says why once, and keeps the pick', async () => {
  stream.mockImplementation(async function* () {
    yield {
      kind: 'stop-reason',
      reason: 'error',
      message: 'harness::send failed — x',
      code: 'invocation_failed',
      handoverRefusal: refusal,
    }
    yield { kind: 'assistant-end' }
  })
  await open({ sessionMetadata: pending })
  await send('Fix the parser', [file])
  expect(draft.text).toBe('Fix the parser')
  expect(draft.files).toEqual([expect.objectContaining({ id: 'f1' })])
  const row = notices().find(({ role }) => role === 'user')
  expect(settled).toHaveBeenCalledWith('s-1', row.id, { keepRow: false })
  expect(notices().filter(({ role }) => role === 'system')).toEqual([
    notice(refusal.message),
  ])
  expect(line()).not.toBeNull()
})

it('gives a message back once when a Stop came on the way', async () => {
  let failed = () => {}
  stream.mockImplementation(async function* (_text, _model, options) {
    failed = () =>
      options.onSendFailed(new Error('x'), {
        code: 'send_stopped',
        message: 'Stopped.',
      })
  })
  await open({ sessionMetadata: pending })
  await send('Fix the parser')
  await act(async () => failed())
  await act(async () => failed())
  expect(draft.text).toBe('Fix the parser')
  expect(notices()).toContainEqual(
    notice('Stopped. It is back in the composer.'),
  )
})

it('does the same for a message that a running turn would queue', async () => {
  queueMessage.mockRejectedValue({
    code: 'invocation_failed',
    message: `handler error: ${JSON.stringify(refusal)}`,
  })
  await open({ status: 'working', sessionMetadata: pending })
  await send('Fix the parser')
  expect(queueMessage.mock.lastCall?.[2]).toMatchObject({
    harness: 'claude-code',
  })
  expect(draft.text).toBe('Fix the parser')
  expect(notices()).toEqual([notice(refusal.message)])
})

it('refuses another pick while a turn runs, but not the way back', async () => {
  await open({ status: 'working', sessionMetadata: pending })
  expect(choice().reasonFor(claude)).toBe('Wait for the current turn to finish')
  expect(choice().reasonFor(codex)).toBeNull()
})

it('has no pick in a draft and in a chat that is only read', async () => {
  await open({ draft: true, started: false, messages: [] })
  expect(choice().note).toBeNull()
  await act(async () => {
    choice().onPick(claude, OPUS, 'high')
  })
  expect(pickHarness).not.toHaveBeenCalled()
  expect(mocks.ctx?.setHarness).toHaveBeenCalledWith(
    's-1',
    'claude-code',
    OPUS,
    true,
  )
})
