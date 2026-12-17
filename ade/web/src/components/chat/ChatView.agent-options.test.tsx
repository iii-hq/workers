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
import type { ComposerSubmitPayload } from './Composer'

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
const ctx = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx.value,
}))
const composer = vi.hoisted(() => ({
  props: null as null | {
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
    onStop?: () => void
    agentOptions?: AgentOptionsHandle | null
  },
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof composer.props>) => {
    composer.props = props
    return <textarea />
  },
}))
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

function view(conversation: Conversation, backendId: string, side?: object) {
  const noop = vi.fn()
  return (
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={{ id: backendId, stream } as unknown as ChatBackend}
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
  { backendId = 'mock', side }: { backendId?: string; side?: object } = {},
) {
  renderToStaticMarkup(view(conversation, backendId, side))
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
  composer.props = null
  stream.mockClear()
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
