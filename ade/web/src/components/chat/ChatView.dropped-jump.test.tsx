// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { Conversation, Message } from '@/types/chat'

const { ctx, loadOlderMessages } = vi.hoisted(() => {
  const loadOlderMessages = vi.fn(async () => {})
  return {
    loadOlderMessages,
    ctx: {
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
      setDraftText: () => {},
      setDraftAttachments: () => {},
      setSessionMetadata: () => {},
      loadOlderMessages,
      shellAvailable: false,
      worktreeAvailable: false,
      approvalGateAvailable: false,
    },
  }
})
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtxOptional: () => ctx,
}))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))

import { requestChatMessageFocus } from '@/lib/trace-links'
import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-5.6'
const backend = {
  id: 'mock',
  stream: async function* () {},
} as unknown as ChatBackend
const mutate = () => {}
const append = vi.fn()
const message = (id: string, createdAt: number): Message => ({
  id,
  role: 'user',
  content: id,
  createdAt,
})
const chat = (messages: Message[], loadingOlder: boolean): Conversation => ({
  id: 's_1',
  title: 'A chat',
  model: MODEL,
  started: true,
  hydrated: true,
  messages,
  history: { hasMore: true, loadingOlder },
  createdAt: 1,
  updatedAt: 2,
})

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  Element.prototype.scrollTo ??= () => {}
  loadOlderMessages.mockClear()
  append.mockClear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const show = (conversation: Conversation) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={backend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
          onUpdateModel={mutate}
          onUpdateThinkingLevel={mutate}
          onUpdateWorkingDir={mutate}
          onAppendMessage={append}
          onPatchMessage={mutate}
          onCompactConversation={mutate}
        />
      </TooltipProvider>,
    ),
  )
const wheel = (init: WheelEventInit) =>
  act(async () =>
    host
      .querySelector('[data-message-list]')
      ?.dispatchEvent(new WheelEvent('wheel', { bubbles: true, ...init })),
  )
const landed = () => host.querySelector('[data-flash="true"]')

const recent = [message('e_8', 8), message('e_9', 9)]
const older = [message('e_1', 1), message('e_2', 2)]
/** A jump to `e_1`, on a page that isn't there yet. */
const jumpAndLoad = async (meanwhile?: () => Promise<unknown>) => {
  await show(chat(recent, false))
  await act(async () =>
    requestChatMessageFocus({ sessionId: 's_1', turnId: '', entryId: 'e_1' }),
  )
  expect(loadOlderMessages).toHaveBeenCalledOnce()
  await show(chat(recent, true))
  await meanwhile?.()
  await show(chat([...older, ...recent], false))
}

describe('a jump whose page is still loading', () => {
  it('lands once the page is there', async () => {
    await jumpAndLoad()
    expect(landed()?.textContent).toContain('e_1')
  })

  it('is dropped when the person scrolls meanwhile', async () => {
    await jumpAndLoad(() => wheel({ deltaY: 40 }))
    expect(landed()).toBeNull()
  })

  it('is dropped when the person sends something meanwhile', async () => {
    await jumpAndLoad(async () => {
      await act(async () => insertIntoComposer('Never mind'))
      await act(() => new Promise((resolve) => setTimeout(resolve, 50)))
      await act(async () =>
        host
          .querySelector<HTMLButtonElement>('[aria-label="send message"]')
          ?.click(),
      )
      expect(append).toHaveBeenCalled()
    })
    expect(landed()).toBeNull()
  })

  it('survives a sideways swipe over a table', async () => {
    await jumpAndLoad(() => wheel({ deltaX: 40, deltaY: 3 }))
    expect(landed()?.textContent).toContain('e_1')
  })
})
