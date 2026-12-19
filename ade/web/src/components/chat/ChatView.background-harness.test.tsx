import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import {
  type ChatCapabilities,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import type { BackgroundStore } from './background/background-store'

// The store the composer's tray gets: which harness it reads, and through
// which functions (chat harnesses H26). A static render runs no effect, so
// the store is made and never started: nothing is called.
vi.mock('./background/ConversationBackground', () => ({
  ConversationBackground: ({ store }: { store: BackgroundStore | null }) =>
    store ? (
      <div
        data-background-harness={store.harness}
        data-background-session={store.sessionId}
        data-background-transcript={String(store.transcript)}
        data-background-functions={[
          store.functions.list,
          store.functions.read,
          store.functions.stop,
          store.functions.onChanged,
        ].join(' ')}
      />
    ) : (
      <div data-background-off="" />
    ),
}))
vi.mock('./ChatAside', () => ({
  CONTEXT_PANE_SHORTCUT: 'Mod+Alt+0',
  ChatAside: () => null,
  QuoteChip: () => null,
  SelectionToolbar: () => null,
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: 'connected',
    harnessStatus: { kind: 'ready' },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    shellAvailable: false,
    worktreeAvailable: false,
    approvalGateAvailable: false,
  }),
}))

import { ChatView } from './ChatView'

const row = (id: string, background: boolean): HarnessEntry => ({
  id,
  name: id,
  description: '',
  worker: id,
  state: 'ready',
  capabilities: { ...ALL_HARNESS_CAPABILITIES, background },
})

const FOUR = [
  'claude-code::background::list',
  'claude-code::background::read',
  'claude-code::background::stop',
  'claude-code::background::on-changed',
].join(' ')

const chat: Conversation = {
  id: 's_1',
  title: 'Dev server',
  model: null,
  harness: 'claude-code',
  started: true,
  hydrated: true,
  messages: [{ id: 'm1', role: 'user', content: 'Start it', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

function setup({
  background = true,
  caps = {},
}: {
  background?: boolean
  caps?: Partial<ChatCapabilities>
} = {}) {
  setChatCapabilitiesForTests({
    harnesses: true,
    backgroundHarnesses: ['claude-code'],
    ...caps,
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      row('claude-code', background),
      row('codex', false),
    ],
  })
}

function render(conversation: Conversation, backendId = 'real') {
  const mutate = vi.fn()
  return renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={{ id: backendId } as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={mutate}
        onUpdateThinkingLevel={mutate}
        onUpdateWorkingDir={mutate}
        onAppendMessage={mutate}
        onPatchMessage={mutate}
        onCompactConversation={mutate}
      />
    </TooltipProvider>,
  )
}

afterEach(() => {
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

describe("the background tray follows the conversation's harness (H26)", () => {
  it('turns on for a harness whose row declares background, with its four functions', () => {
    setup()
    const html = render(chat)
    expect(html).toContain('data-background-harness="claude-code"')
    expect(html).toContain('data-background-session="s_1"')
    expect(html).toContain(`data-background-functions="${FOUR}"`)
    expect(html).toContain('data-background-transcript="false"')
    expect(html).not.toContain('acp-client')
  })

  it("reads a sub-agent's own items in its transcript", () => {
    setup()
    const html = render({ ...chat, id: 's_child', parentId: 's_1' })
    expect(html).toContain('data-background-session="s_child"')
    expect(html).toContain('data-background-transcript="true"')
  })

  it('stays off when the row does not declare background, even with the functions', () => {
    setup({ background: false })
    expect(render(chat)).toContain('data-background-off')
  })

  it('stays off when the engine lacks the functions, even with the capability', () => {
    setup({ caps: { backgroundHarnesses: [] } })
    expect(render(chat)).toContain('data-background-off')
    setup({ caps: { backgroundHarnesses: ['codex'] } })
    expect(render(chat)).toContain('data-background-off')
  })

  it('stays off on another harness, an unlisted one, iii, and an engine without harnesses', () => {
    setup({ caps: { backgroundHarnesses: ['claude-code', 'codex', 'gone'] } })
    expect(render({ ...chat, harness: 'codex' })).toContain(
      'data-background-off',
    )
    expect(render({ ...chat, harness: 'gone' })).toContain(
      'data-background-off',
    )
    expect(render({ ...chat, harness: undefined })).toContain(
      'data-background-off',
    )
    setup({ caps: { harnesses: false } })
    expect(render(chat)).toContain('data-background-off')
  })

  it('stays off for a draft and on a mock backend', () => {
    setup()
    expect(render({ ...chat, draft: true })).not.toContain(
      'data-background-harness',
    )
    expect(render(chat, 'mock')).toContain('data-background-off')
  })
})
