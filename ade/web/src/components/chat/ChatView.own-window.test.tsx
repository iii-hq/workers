// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { ChatWindows } from '@/lib/chat-windows'
import { noDrafts } from '@/lib/chat-windows.testkit'
import { ChatWindowsProvider } from '@/lib/chat-windows-context'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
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
  vi.stubGlobal('BroadcastChannel', class {})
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
  vi.unstubAllGlobals()
})

/** The chat's ⋯ menu, opened: its rows. */
async function menu(own: string | null, conversation = chat) {
  const windows = new ChatWindows({
    own,
    window,
    openChannel: () => null,
    become: vi.fn(),
  })
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatWindowsProvider windows={windows} store={noDrafts as never}>
          <ChatView
            conversation={conversation}
            backend={{ id: 'real', stream: vi.fn() } as unknown as ChatBackend}
            modelOptions={[]}
            onUpdateModel={noop}
            onUpdateThinkingLevel={noop}
            onUpdateWorkingDir={noop}
            onAppendMessage={noop}
            onPatchMessage={noop}
            onCompactConversation={noop}
          />
        </ChatWindowsProvider>
      </TooltipProvider>,
    ),
  )
  await act(async () =>
    host
      .querySelector<HTMLButtonElement>('button[aria-label="More actions"]')
      ?.click(),
  )
  const rows = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
  return { windows, rows }
}

it("opens the chat's own window from its header", async () => {
  const { windows, rows } = await menu(null)
  const open = vi.spyOn(windows, 'open').mockImplementation(() => {})
  expect(rows.map((row) => row.textContent)).toEqual([
    'Copy link',
    'Open in its own window',
  ])
  await act(async () => rows[1].click())
  expect(open).toHaveBeenCalledWith('s_1')
})

it('leads back to the main window from there', async () => {
  const { windows, rows } = await menu('s_1')
  const back = vi.spyOn(windows, 'returnToMain').mockResolvedValue()
  expect(rows.map((row) => row.textContent)).toEqual([
    'Copy link',
    'Return to main window',
  ])
  await act(async () => rows[1].click())
  expect(back).toHaveBeenCalledOnce()
})

it('says why a chat nobody has sent anything in stays', async () => {
  const { rows } = await menu(null, { ...chat, draft: true, started: false })
  expect(rows[0].textContent).toContain('Send a message first')
  expect(rows[0].getAttribute('aria-disabled')).toBe('true')
})
