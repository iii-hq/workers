// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { BUILT_IN_HARNESS, setHarnessCatalogForTests } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'

const gate = vi.hoisted(() => ({
  mode: 'manual' as PermissionMode,
  loaded: true,
  setMode: vi.fn(async () => {}),
}))
vi.mock('@/hooks/use-approval-settings', () => ({
  useApprovalSettings: () => ({
    settings: {
      mode: gate.mode,
      mode_set_at: 1,
      always_allow: [],
      approved_always: [],
    },
    loaded: gate.loaded,
    setMode: gate.setMode,
  }),
}))
const ctx = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ctx.value,
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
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

const draft: Conversation = {
  id: 's_1',
  title: 'New chat',
  model: 'acp-made-up/one',
  harness: 'acp-made-up',
  draft: true,
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}
const started: Conversation = {
  ...draft,
  draft: false,
  started: true,
  messages: [{ id: 'm1', role: 'user', content: 'Hi', createdAt: 1 }],
}

let root: Root
let host: HTMLDivElement
const noop = vi.fn()
const show = (conversation: Conversation) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={{ id: 'real', stream: vi.fn() } as unknown as ChatBackend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
const box = () => host.querySelector('[data-harness-notice]')
const line = () => host.querySelector('[data-full-only]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  gate.mode = 'manual'
  gate.loaded = true
  gate.setMode.mockClear()
  setChatCapabilitiesForTests({ harnesses: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        ...BUILT_IN_HARNESS,
        id: 'acp-made-up',
        name: 'Made-up',
        notice: { text: 'Made-up runs on your own account.' },
        full_only: true,
      },
    ],
  })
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
    approvalGateAvailable: true,
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: vi.fn(),
    setDraftAttachments: vi.fn(),
    newChatModel: () => null,
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

it('shows both above the composer of a new chat, and switches only on the press', async () => {
  await show(draft)
  expect(box()?.textContent).toContain('Made-up runs on your own account.')
  expect(line()?.textContent).toContain('Made-up runs on Full only.')
  expect(gate.setMode).not.toHaveBeenCalled()
  await act(async () => line()?.querySelector('button')?.click())
  expect(gate.setMode.mock.calls).toEqual([['full']])
})

it('keeps only the line about Full once the chat has a message', async () => {
  await show(started)
  expect(box()?.textContent).not.toContain('Made-up runs on your own account.')
  expect(line()).not.toBeNull()
  gate.mode = 'full'
  await show({ ...started })
  expect(box()).toBeNull()
})

it('says it to a chat that comes from another harness, before the first message', async () => {
  const from = (agent: string | undefined, role = 'assistant') =>
    ({
      ...started,
      messages: [
        ...started.messages,
        { id: 'm2', role, content: 'Hello', createdAt: 2, agent },
      ],
    }) as Conversation
  for (const agent of [undefined, 'iii', 'acp-codex']) {
    await show(from(agent))
    expect(box()?.textContent).toContain('Made-up runs on your own account.')
  }
  // It has replied here, or its first message is out.
  for (const chat of [from('acp-made-up'), from(undefined, 'user')]) {
    await show(chat)
    expect(box()?.textContent).not.toContain(
      'Made-up runs on your own account.',
    )
  }
})

it('waits for the chat’s mode, and asks nothing without approval-gate', async () => {
  gate.loaded = false
  await show(draft)
  expect(box()).not.toBeNull()
  expect(line()).toBeNull()
  gate.loaded = true
  ctx.value = { ...(ctx.value as object), approvalGateAvailable: false }
  await show({ ...draft })
  expect(line()).toBeNull()
})

it('says nothing in a chat on iii', async () => {
  await show({ ...draft, harness: 'iii' })
  expect(box()).toBeNull()
})
