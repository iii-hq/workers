// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { NewChatDraft } from './NewChatDialog'

const mocks = vi.hoisted(() => ({
  open: undefined as undefined | ((draft: unknown) => void),
  store: {} as Record<string, unknown>,
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.store,
}))
vi.mock('./ChatView', () => ({
  ChatView: (props: { onOpenNewChat?: (draft: unknown) => void }) => {
    mocks.open = props.onOpenNewChat
    return null
  },
}))

import { ChatPanel } from './ChatPanel'

const chat = {
  id: 'c-1',
  title: 'c-1',
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
}
const draft = {
  text: '',
  model: null,
  thinkingLevel: 'default',
  workingDir: '/w/acme.chat-1',
  systemPrompt: null,
  attachments: [],
} as unknown as NewChatDraft

let root: Root
let host: HTMLDivElement
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  mocks.store = {
    conversations: [chat],
    activeId: 'c-1',
    active: chat,
    watchConversation: () => () => {},
    createNew: () => 'c-2',
    select: vi.fn(),
    setSystemPrompt: vi.fn(),
    setModel: vi.fn(),
    setThinkingLevel: vi.fn(),
    setWorkingDir: vi.fn(),
    moveToProject: vi.fn(async () => {}),
    chooseNoProject: vi.fn(),
    setDraftAttachments: vi.fn(),
    backend: {},
    modelOptions: [],
    catalogLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set(),
  }
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatPanel density="dock" />
      </TooltipProvider>,
    ),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it("goes on in another chat's folder without making it the next one's default", async () => {
  await act(async () =>
    mocks.open?.({ ...draft, keepFolder: true, projectId: 'prj_a' }),
  )
  expect(mocks.store.setWorkingDir).toHaveBeenCalledWith(
    'c-2',
    '/w/acme.chat-1',
    { keep: true, remember: false },
  )
  expect(mocks.store.moveToProject).toHaveBeenCalledWith('c-2', 'prj_a')
})

it('takes a picked folder as the default, and lets it have a worktree', async () => {
  await act(async () => mocks.open?.(draft))
  expect(mocks.store.setWorkingDir).toHaveBeenCalledWith(
    'c-2',
    '/w/acme.chat-1',
    { keep: false, remember: true },
  )
  expect(mocks.store.moveToProject).not.toHaveBeenCalled()
})

it('gives a chat its own worktree, and leaves the next one where it would go', async () => {
  localStorage.setItem('iii-chat-new-no-project', '1')
  const before = { ...localStorage }
  await act(async () =>
    mocks.open?.({ ...draft, text: 'Fix it', ownWorktree: true }),
  )
  expect(mocks.store.setWorkingDir).toHaveBeenCalledWith(
    'c-2',
    '/w/acme.chat-1',
    { keep: false, remember: false, ownWorktree: true },
  )
  expect({ ...localStorage }).toEqual(before)
})
