// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatWindowSessionForTests } from '@/lib/chat-window-identity'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  become: vi.fn(),
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
}))
vi.mock('@/lib/chat-window-target', async (original) => ({
  ...(await original<object>()),
  becomeWindow: mocks.become,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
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
  }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 's_1',
  title: 'Fix the parser',
  model: null,
  status: 'done',
  hydrated: true,
  started: true,
  messages: [],
  createdAt: 1,
  updatedAt: 2,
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
  mocks.call.mockReset().mockResolvedValue(null)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  setChatWindowSessionForTests(null)
  vi.unstubAllGlobals()
})

/** The chat's ⋯ menu, opened: its rows. */
async function menu(own: string | null) {
  setChatWindowSessionForTests(own)
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={chat}
          backend={{ id: 'real', stream: vi.fn() } as unknown as ChatBackend}
          modelOptions={[]}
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
  await act(async () =>
    host
      .querySelector<HTMLButtonElement>('button[aria-label="More actions"]')
      ?.click(),
  )
  const rows = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
  return rows
}

it('leads back to the main window, with this chat in front', async () => {
  const rows = await menu('s_1')
  expect(rows.map((row) => row.textContent)).toEqual([
    'Copy link',
    'Return to main window',
  ])
  await act(async () => rows[1].click())
  expect(mocks.become).toHaveBeenCalledWith('#/', { kind: 'chat', id: 's_1' })
})

it('has no such row in a main window', async () => {
  expect(await menu(null)).toEqual([])
})
