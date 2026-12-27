// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { Conversation, ModelOption } from '@/types/chat'
import type { AgentOptionsHandle } from './agent-options/use-agent-options'
import type { ComposerSubmitPayload } from './composer/host'

// The hook has its own tests; here only what a send does with the changes out.
const hook = vi.hoisted(() => ({
  args: [] as Array<{
    sessionId: string | null
    harness: string | null
    model?: string | null
    running: boolean
  }>,
  handle: null as AgentOptionsHandle | null,
  changes: null as Promise<void> | null,
  mode: null as Promise<void> | null,
}))
vi.mock('@/hooks/use-approval-settings', () => ({
  useApprovalSettings: () => ({
    mode: undefined,
    loading: true,
    settled: () => hook.mode,
  }),
}))
vi.mock('./agent-options/use-agent-options', () => ({
  useAgentOptions: (args: (typeof hook.args)[number]) => {
    hook.args.push(args)
    return hook.handle
  },
  optionChanges: () => hook.changes,
}))
const ctx = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx.value,
}))
const composer = vi.hoisted(() => ({
  mounts: 0,
  props: null as null | {
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
    onStop?: () => void
    agentOptions?: AgentOptionsHandle | null
    modelOptions: ModelOption[]
    modelOptionChoices?: unknown
    onModelOptionsChange?: (
      picks: Array<{ id: string; value: string | boolean }>,
    ) => void
  },
}))
vi.mock('./Composer', async () => {
  const { useState } = await import('react')
  return {
    Composer: (props: NonNullable<typeof composer.props>) => {
      useState(() => composer.mounts++)
      composer.props = props
      return <textarea />
    },
  }
})
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))
vi.mock('./ChatAside', () => ({
  CONTEXT_PANE_SHORTCUT: 'Mod+Alt+0',
  ChatAside: () => null,
  QuoteChip: () => null,
  SelectionToolbar: () => null,
}))

import { ChatView } from './ChatView'

const stream = vi.fn(async function* () {})
const queueMessage = vi.fn(async () => {})
const appended = vi.fn()
const setDraftText = vi.fn()

const chat: Conversation = {
  id: 's_1',
  title: 'Plan it',
  model: 'acp-codex/gpt',
  harness: 'acp-codex',
  started: true,
  hydrated: true,
  messages: [{ id: 'm1', role: 'user', content: 'Hi', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

let models: ModelOption[]

function view(
  conversation: Conversation,
  backendId: string,
  side?: object,
  queues = false,
) {
  const noop = vi.fn()
  const backend = { id: backendId, stream, ...(queues ? { queueMessage } : {}) }
  return (
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={backend as unknown as ChatBackend}
        modelOptions={models}
        catalogLoading={false}
        onUpdateModel={noop}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={appended}
        onPatchMessage={noop}
        onCompactConversation={noop}
        side={side as React.ComponentProps<typeof ChatView>['side']}
      />
    </TooltipProvider>
  )
}

function render(
  conversation: Conversation = chat,
  {
    backendId = 'mock',
    side,
    queues,
  }: { backendId?: string; side?: object; queues?: boolean } = {},
) {
  renderToStaticMarkup(view(conversation, backendId, side, queues))
  if (!composer.props) throw new Error('the composer did not mount')
  return composer.props
}

function withPending(pending: Promise<void> | null) {
  hook.changes = pending
  hook.handle = {
    view: { rev: 1, options: [], chosen: true, asks: true, autoAllow: false },
    error: null,
    refresh: vi.fn(),
    pick: vi.fn(),
    reset: vi.fn(),
  }
}

beforeEach(() => {
  models = [{ id: 'acp-codex/gpt', label: 'GPT' }]
  hook.args = []
  hook.handle = null
  hook.changes = null
  hook.mode = null
  composer.props = null
  stream.mockClear()
  queueMessage.mockClear()
  appended.mockClear()
  setDraftText.mockClear()
  ctx.value = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
    hasConversation: () => true,
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText,
    setDraftAttachments: vi.fn(),
  }
})

afterEach(() => {
  vi.unstubAllGlobals()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

describe("a send and the agent's options", () => {
  it('a_send_waits_for_the_change', async () => {
    let answer!: () => void
    withPending(
      new Promise<void>((resolve) => {
        answer = resolve
      }),
    )
    const sending = render().onSubmit({ text: 'Go', attachments: [] })
    for (let i = 0; i < 10; i++) await Promise.resolve()
    expect(stream).not.toHaveBeenCalled()
    answer()
    await sending
    expect(stream).toHaveBeenCalledTimes(1)
    expect(stream).toHaveBeenCalledWith(
      'Go',
      'acp-codex/gpt',
      expect.anything(),
    )
  })

  it('a_send_waits_for_the_permission_mode', async () => {
    let answer!: () => void
    hook.mode = new Promise<void>((resolve) => {
      answer = resolve
    })
    const sending = render().onSubmit({ text: 'Go', attachments: [] })
    for (let i = 0; i < 10; i++) await Promise.resolve()
    expect(stream).not.toHaveBeenCalled()
    answer()
    await sending
    expect(stream).toHaveBeenCalledTimes(1)
  })

  it('a_permission_mode_that_cannot_be_read_keeps_the_message', async () => {
    hook.mode = Promise.reject(new Error('the gate is away'))
    await render().onSubmit({ text: 'Keep me', attachments: [] })
    expect(stream).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', 'Keep me')
    expect(appended).toHaveBeenCalledExactlyOnceWith(
      's_1',
      expect.objectContaining({
        tone: 'error',
        content:
          "this chat's permission mode could not be read or set, so nothing was sent — the gate is away",
      }),
    )
  })

  it('a_reload_during_the_wait_keeps_the_text', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.stubGlobal('matchMedia', () => ({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }))
    const leave = () => window.dispatchEvent(new Event('pagehide'))
    let answer!: () => void
    hook.mode = new Promise<void>((resolve) => {
      answer = resolve
    })
    // A new chat's message is held with its files, and not kept twice.
    const fresh = render({ ...chat, draft: true }, { backendId: 'real' })
    const first = fresh.onSubmit({ text: 'New', attachments: [] })
    leave()
    expect(localStorage.getItem('iii-waiting-text:s_1')).toBeNull()
    answer()
    await first
    // Another chat takes its text back when it opens again, once.
    setDraftText.mockClear()
    hook.mode = new Promise<void>(() => {})
    void render().onSubmit({ text: 'Old', attachments: [] })
    leave()
    expect(setDraftText).not.toHaveBeenCalled()
    for (const times of [1, 1]) {
      const root = createRoot(document.createElement('div'))
      await act(async () => root.render(view(chat, 'mock')))
      expect(setDraftText).toHaveBeenCalledTimes(times)
      expect(setDraftText).toHaveBeenCalledWith('s_1', 'Old')
      await act(async () => root.unmount())
    }
  })

  it('a_change_that_fails_keeps_the_message', async () => {
    withPending(
      Promise.reject({ code: 'invocation_failed', message: 'unknown value' }),
    )
    await render().onSubmit({ text: 'Keep me', attachments: [] })
    expect(stream).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', 'Keep me')
    expect(appended).toHaveBeenCalledTimes(1)
    expect(appended).toHaveBeenCalledWith(
      's_1',
      expect.objectContaining({
        role: 'system',
        tone: 'error',
        content:
          "the agent's option was not changed, so nothing was sent — unknown value",
      }),
    )
  })

  it('a_chat_that_moves_to_another_harness_meanwhile_keeps_the_message', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.stubGlobal('matchMedia', () => ({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }))
    setChatCapabilitiesForTests({ harnesses: true })
    let answer!: () => void
    withPending(
      new Promise<void>((resolve) => {
        answer = resolve
      }),
    )
    const root = createRoot(document.createElement('div'))
    const show = (harness: string) =>
      act(async () => root.render(view({ ...chat, harness }, 'real')))
    await show('acp-codex')
    const sending = composer.props?.onSubmit({
      text: 'Keep me',
      attachments: [],
    })
    await show('acp-opencode')
    await act(async () => {
      answer()
      await sending
    })
    expect(stream).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', 'Keep me')
    expect(appended).toHaveBeenCalledWith(
      's_1',
      expect.objectContaining({
        tone: 'warn',
        content: 'the chat moved to another harness, so nothing was sent.',
      }),
    )
    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  })

  it('a_message_that_waits_goes_back_when_the_person_presses_stop', async () => {
    let answer!: () => void
    withPending(
      new Promise<void>((resolve) => {
        answer = resolve
      }),
    )
    const { onSubmit, onStop } = render({ ...chat, status: 'working' })
    const sending = onSubmit({ text: 'Keep me', attachments: [] })
    onStop?.()
    answer()
    await sending
    expect(stream).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', 'Keep me')
    expect(appended).toHaveBeenCalledWith(
      's_1',
      expect.objectContaining({
        content:
          'Your queued message was not sent. It is back in the composer.',
      }),
    )
    // The next one goes out.
    withPending(Promise.resolve())
    await onSubmit({ text: 'Go', attachments: [] })
    expect(stream).toHaveBeenCalledTimes(1)
  })

  it('stop_in_the_reopened_chat_gives_back_a_message_that_waits', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.stubGlobal('matchMedia', () => ({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }))
    let answer!: () => void
    withPending(
      new Promise<void>((resolve) => {
        answer = resolve
      }),
    )
    const working = { ...chat, status: 'working' as const }
    const first = createRoot(document.createElement('div'))
    await act(async () => first.render(view(working, 'mock')))
    const sending = composer.props?.onSubmit({
      text: 'Keep me',
      attachments: [],
    })
    await act(async () => first.unmount())
    const second = createRoot(document.createElement('div'))
    await act(async () => second.render(view(working, 'mock')))
    const mounts = composer.mounts
    await act(async () => {
      composer.props?.onStop?.()
      answer()
      await sending
    })
    expect(stream).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', 'Keep me')
    // The open view's composer takes the draft up.
    expect(composer.mounts).toBe(mounts + 1)
    await act(async () => second.unmount())
  })

  it('stop_while_a_send_is_prepared_gives_the_message_back', async () => {
    withPending(null)
    const created: Array<() => void> = []
    ;(ctx.value as { ensureSession: unknown }).ensureSession = () =>
      new Promise<void>((resolve) => created.push(resolve))
    const { onSubmit, onStop } = render(
      { ...chat, status: 'working' },
      { backendId: 'real', queues: true },
    )
    const sending = onSubmit({ text: 'Keep me', attachments: [] })
    for (let i = 0; i < 10; i++) await Promise.resolve()
    onStop?.()
    created.shift()?.()
    await sending
    expect(queueMessage).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', 'Keep me')
    expect(appended).toHaveBeenCalledWith(
      's_1',
      expect.objectContaining({
        content:
          'Your queued message was not sent. It is back in the composer.',
      }),
    )
    // The next one is queued.
    const next = onSubmit({ text: 'Go', attachments: [] })
    for (let i = 0; i < 10; i++) await Promise.resolve()
    created.shift()?.()
    await next
    expect(queueMessage).toHaveBeenCalledTimes(1)
  })

  it('writes a pick from the picker to the agent, and a send names none', async () => {
    setChatCapabilitiesForTests({
      harnesses: true,
      optionHarnesses: ['acp-codex'],
    })
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        BUILT_IN_HARNESS,
        {
          ...BUILT_IN_HARNESS,
          id: 'acp-codex',
          name: 'Codex',
          capabilities: ALL_HARNESS_CAPABILITIES,
        },
      ],
    })
    withPending(null)
    models = [
      {
        id: 'acp-codex/gpt',
        label: 'GPT',
        optionDescriptors: [
          { id: 'web', label: 'Web', type: 'boolean' },
          {
            id: 'effort',
            label: 'Reasoning',
            type: 'select',
            options: [{ id: 'low', label: 'Low' }],
          },
        ],
      },
    ]
    hook.handle?.view.options.push({
      id: 'web',
      name: 'Web',
      description: null,
      type: 'boolean',
      permission: false,
      value: true,
      values: [],
    })
    const show = () =>
      render(
        {
          ...chat,
          thinkingLevel: 'max',
          modelOptions: [{ id: 'web', value: false }],
        },
        { backendId: 'real' },
      )
    // An older worker doesn't say whose options they are: they stay in the pill.
    expect(
      show().modelOptions[0].optionDescriptors?.map(({ id }) => id),
    ).toEqual(['effort'])
    expect(show().onModelOptionsChange).toBeUndefined()
    expect(show().agentOptions?.view.options).toHaveLength(1)
    if (hook.handle) hook.handle.view.model = hook.args.at(-1)?.model ?? ''
    expect(hook.args.at(-1)?.model).toBe('acp-codex/gpt')
    const props = show()
    expect(props.agentOptions?.view.options).toEqual([])
    expect(props.modelOptionChoices).toBeUndefined()
    expect(props.modelOptions[0].optionDescriptors?.[0].currentValue).toBe(true)
    props.onModelOptionsChange?.([{ id: 'web', value: false }])
    expect(hook.handle?.pick).toHaveBeenCalledWith('web', false, false)
    await props.onSubmit({ text: 'Go', attachments: [] })
    expect(stream).toHaveBeenCalledWith(
      'Go',
      'acp-codex/gpt',
      // Nor a level the model does not have: the agent would fail the turn.
      expect.objectContaining({
        modelOptions: undefined,
        thinkingLevel: 'default',
      }),
    )
  })

  it('hands the options to the composer', () => {
    withPending(null)
    expect(render().agentOptions).toBe(hook.handle)
  })

  it('sends in the same tick with nothing pending', () => {
    withPending(null)
    void render().onSubmit({ text: 'Go', attachments: [] })
    expect(stream).toHaveBeenCalledTimes(1)
  })

  it("tells the hook when the chat's turn runs", () => {
    withPending(null)
    render({ ...chat, status: 'working' })
    expect(hook.args.at(-1)?.running).toBe(true)
    render()
    expect(hook.args.at(-1)?.running).toBe(false)
  })

  it("reads the options of a harness with the four functions, never a side chat's", () => {
    setChatCapabilitiesForTests({
      harnesses: true,
      optionHarnesses: ['acp-codex'],
    })
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        BUILT_IN_HARNESS,
        ...['acp-codex', 'acp-opencode'].map((id) => ({
          id,
          name: id,
          description: '',
          worker: 'acp-client',
          state: 'ready' as const,
          capabilities: ALL_HARNESS_CAPABILITIES,
        })),
      ],
    })
    const harnessOf = (conversation: Conversation, side?: object) => {
      hook.args = []
      render(conversation, { backendId: 'real', side })
      return hook.args.at(-1)
    }
    expect(harnessOf(chat)).toEqual({
      sessionId: 's_1',
      harness: 'acp-codex',
      model: 'acp-codex/gpt',
      running: false,
      ready: true,
    })
    expect(harnessOf({ ...chat, harness: 'acp-opencode' })?.harness).toBeNull()
    expect(
      harnessOf(chat, { since: 0, empty: null, quote: null })?.harness,
    ).toBeNull()
  })
})
