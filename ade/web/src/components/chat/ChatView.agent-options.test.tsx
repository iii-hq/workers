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
import type { Conversation } from '@/types/chat'
import type { AgentOptionsHandle } from './agent-options/use-agent-options'
import type { ComposerSubmitPayload } from './composer/host'

// The hook has its own tests; here only what a send does with the changes out.
const hook = vi.hoisted(() => ({
  args: [] as Array<{
    sessionId: string | null
    harness: string | null
    running: boolean
  }>,
  handle: null as AgentOptionsHandle | null,
  changes: null as Promise<void> | null,
}))
vi.mock('./agent-options/use-agent-options', () => ({
  useAgentOptions: (args: (typeof hook.args)[number]) => {
    hook.args.push(args)
    return hook.handle
  },
  optionChanges: () => hook.changes,
}))
/** Whether a message is a command, while that is looked up; null: it is none. */
const lookup = vi.hoisted(() => ({ pending: null as Promise<boolean> | null }))
vi.mock('./use-chat-commands', () => ({
  useChatCommands: () => ({ commands: [], run: () => lookup.pending }),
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
    claimDraftSend?: () => string | undefined
    onTextChange?: (text: string) => void
    agentOptions?: AgentOptionsHandle | null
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

import { sendDraftWhenReady } from '@/lib/composer-insert'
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
        modelOptions={[{ id: 'acp-codex/gpt', label: 'GPT' }]}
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
  hook.args = []
  hook.handle = null
  hook.changes = null
  lookup.pending = null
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

  // Prevents: "/side …", looked up for up to three seconds, goes to the agent
  // after the person pressed Stop.
  it('stop_while_a_command_is_looked_up_gives_the_message_back', async () => {
    withPending(null)
    let answer!: (isCommand: boolean) => void
    lookup.pending = new Promise((resolve) => {
      answer = resolve
    })
    const { onSubmit, onStop } = render({ ...chat, status: 'working' })
    const sending = onSubmit({ text: '/side why?', attachments: [] })
    onStop?.()
    answer(false)
    await sending
    expect(stream).not.toHaveBeenCalled()
    expect(setDraftText).toHaveBeenCalledWith('s_1', '/side why?')
    expect(appended).toHaveBeenCalledTimes(1)
    // Without a Stop it goes out.
    lookup.pending = Promise.resolve(false)
    await onSubmit({ text: '/side why?', attachments: [] })
    expect(stream).toHaveBeenCalledTimes(1)
  })

  // Prevents: the first message of a new chat lost on a reload while it is looked
  // up whether its first word is a command; and words kept that a command took.
  it('a_first_message_is_kept_while_its_command_is_looked_up', async () => {
    withPending(null)
    const calls: string[] = []
    let typedSince: string | undefined
    Object.assign(ctx.value as object, {
      beginFirstSend: () => calls.push('begin'),
      endFirstSend: () => calls.push('end'),
      getDraftText: () => typedSince,
      setDraftText: (_id: string, text: string) => calls.push(`text:${text}`),
      setDraftAttachments: (_id: string, files: unknown[]) =>
        calls.push(`files:${files.length}`),
    })
    let answer!: (isCommand: boolean) => void
    const look = () => {
      lookup.pending = new Promise((resolve) => {
        answer = resolve
      })
    }
    const draft = { ...chat, started: false, draft: true, messages: [] }
    const { onSubmit } = render(draft)
    look()
    let sending = onSubmit({ text: '/standup', attachments: [] })
    expect(calls).toEqual(['begin'])
    answer(true)
    await sending
    expect(calls).toEqual(['begin', 'end', 'text:', 'files:0'])
    // Typed since: that stays.
    look()
    sending = onSubmit({ text: '/standup', attachments: [] })
    typedSince = 'next'
    answer(true)
    await sending
    expect(calls.slice(4)).toEqual(['begin', 'end', 'text:next', 'files:0'])
    // Words after all: the send lets go of them.
    look()
    sending = onSubmit({ text: '/tmp is full', attachments: [] })
    answer(false)
    await sending
    expect(calls.slice(8)).not.toContain('end')
  })

  // Prevents: "/side /standup is late" runs a worker's command in the side chat.
  it('words_that_were_decided_to_be_sent_are_no_command', async () => {
    withPending(null)
    lookup.pending = Promise.resolve(true)
    const { onSubmit, claimDraftSend, onTextChange } = render()
    const words = { text: '/standup is late', attachments: [] }
    // Asked for by the "New chat" dialog, it is still a command.
    sendDraftWhenReady('s_1', words.text)
    expect(claimDraftSend?.()).toBe(words.text)
    await onSubmit(words)
    expect(stream).not.toHaveBeenCalled()
    sendDraftWhenReady('s_1', words.text, { message: true })
    expect(claimDraftSend?.()).toBe(words.text)
    await onSubmit(words)
    expect(stream).toHaveBeenCalledTimes(1)
    await onSubmit(words)
    expect(stream).toHaveBeenCalledTimes(1)
    // Edited after it was claimed, it is the person's again.
    sendDraftWhenReady('s_1', words.text, { message: true })
    claimDraftSend?.()
    onTextChange?.('/standup is lat')
    await onSubmit(words)
    expect(stream).toHaveBeenCalledTimes(1)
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
      running: false,
      ready: true,
    })
    expect(harnessOf({ ...chat, harness: 'acp-opencode' })?.harness).toBeNull()
    expect(
      harnessOf(chat, { since: 0, empty: null, quote: null })?.harness,
    ).toBeNull()
  })
})
