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

// The hook has its own tests; here only what a send does with its `pending`.
const hook = vi.hoisted(() => ({
  args: [] as Array<{
    sessionId: string | null
    harness: string | null
    running: boolean
  }>,
  handle: null as AgentOptionsHandle | null,
}))
vi.mock('./agent-options/use-agent-options', () => ({
  useAgentOptions: (args: (typeof hook.args)[number]) => {
    hook.args.push(args)
    return hook.handle
  },
}))
const ctx = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx.value,
}))
const composer = vi.hoisted(() => ({
  props: null as null | {
    onSubmit: (payload: ComposerSubmitPayload) => Promise<void>
    agentOptions?: AgentOptionsHandle | null
  },
}))
vi.mock('./Composer', () => ({
  Composer: (props: NonNullable<typeof composer.props>) => {
    composer.props = props
    return <textarea />
  },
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

function render(
  conversation: Conversation = chat,
  { backendId = 'mock', side }: { backendId?: string; side?: object } = {},
) {
  const noop = vi.fn()
  renderToStaticMarkup(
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
    </TooltipProvider>,
  )
  if (!composer.props) throw new Error('the composer did not mount')
  return composer.props
}

function withPending(pending: Promise<void> | null) {
  hook.handle = {
    view: { rev: 1, options: [], chosen: true, asks: true, autoAllow: false },
    pending,
    error: null,
    refresh: vi.fn(),
    pick: vi.fn(),
    reset: vi.fn(),
  }
}

beforeEach(() => {
  hook.args = []
  hook.handle = null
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
