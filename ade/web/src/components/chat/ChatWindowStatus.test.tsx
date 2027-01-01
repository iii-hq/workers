// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { WindowTitle } from '@/components/workspace/WindowTitle'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
import { beginChatSend } from '@/lib/chat-sends'
import { leaveWindow } from '@/lib/chat-window-leaving'
import { ChatWindows } from '@/lib/chat-windows'
import type { Conversation } from '@/types/chat'
import { ChatWindowStatus } from './ChatWindowStatus'

const mocks = vi.hoisted(() => ({ store: {} as Record<string, unknown> }))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.store,
}))

const chat = (over: Partial<Conversation> = {}): Conversation => ({
  id: 's_1',
  title: 'Fix the login page',
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
  ...over,
})
const ownWindow = () =>
  new ChatWindows({
    own: 's_1',
    window,
    openChannel: () => null,
    become: vi.fn(),
  })

let host: HTMLElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("in a chat's own window", () => {
  const store = (over: Record<string, unknown> = {}) => {
    mocks.store = {
      conversations: [chat()],
      conversationRecords: [chat()],
      activeId: 's_1',
      select: vi.fn(),
      missingConversationIds: new Set(),
      conversationLoadErrors: {},
      sessionsAvailable: true,
      ...over,
    }
  }
  const status = async (windows = ownWindow()) => {
    await act(async () =>
      root.render(
        <>
          <WindowTitle sessionId="s_1" screens={[]} shown={0} />
          <ChatWindowStatus sessionId="s_1" windows={windows} />
        </>,
      ),
    )
    return host.querySelector('[data-chat-window-gone]')?.textContent
  }

  it("has the chat's name as its title, also after a rename", async () => {
    store()
    const windows = ownWindow()
    expect(await status(windows)).toBeUndefined()
    expect(document.title).toBe('Fix the login page - iii ADE')
    store({ conversationRecords: [chat({ title: 'Login, done' })] })
    await status(windows)
    expect(document.title).toBe('Login, done - iii ADE')
  })

  it('stays on its chat when a new one is started beside it', async () => {
    store({ activeId: 'console-new' })
    await status()
    expect(mocks.store.select).toHaveBeenCalledWith('s_1')
  })

  it('says that the chat was archived, on the engine or in the list', async () => {
    store({ conversations: [] })
    expect(await status()).toContain('This chat was archived.')
    store()
    localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify({ archivedChats: ['s_1'] }),
    )
    await act(async () => root.render(null))
    expect(await status()).toContain('This chat was archived.')
  })

  it('says that the chat was deleted, and closes', async () => {
    store()
    const windows = ownWindow()
    await status(windows)
    store({
      conversations: [],
      conversationRecords: [],
      missingConversationIds: new Set(['s_1']),
    })
    expect(await status(windows)).toContain('This chat was deleted.')

    const close = vi.spyOn(window, 'close').mockImplementation(() => {})
    await act(async () => host.querySelector('button')?.click())
    expect(close).toHaveBeenCalledOnce()
    // Still open: a tab the browser won't let a page close.
    expect(host.textContent).toContain('This window is done.')
  })

  it('says that there is no chat at an address that never had one', async () => {
    store({
      conversations: [],
      conversationRecords: [],
      missingConversationIds: new Set(['s_1']),
    })
    expect(await status()).toContain('There is no chat at this address.')
  })

  it('leads to the main window when the chat never loads', async () => {
    const nothing = { conversations: [], conversationRecords: [] }
    // Not in the list: an older one is still being looked up.
    store(nothing)
    expect(await status()).toBeUndefined()
    store({ ...nothing, conversationLoadErrors: { s_1: 'Unable to load.' } })
    expect(await status()).toContain('This chat has not loaded.')
    // No sessions on this engine: nobody will ever say the chat is missing.
    store({ ...nothing, sessionsAvailable: false })
    expect(await status()).toContain('This chat has not loaded.')
    vi.spyOn(window, 'close').mockImplementation(() => {})
    await act(async () => host.querySelector('button')?.click())
    expect(host.textContent).toContain('Use it as the main window')
  })

  it('says what it waits for, and why it stayed until that is read', async () => {
    store()
    await status()
    const word = () =>
      host.querySelector('[data-chat-window-notice]')?.textContent
    const settled = beginChatSend('s_1')
    await act(async () => void leaveWindow(() => {}))
    expect(word()).toContain('still on its way')
    const ask = (event: Event) => event.preventDefault()
    window.addEventListener('beforeunload', ask)
    await act(async () => settled())
    window.removeEventListener('beforeunload', ask)
    expect(word()).toContain('Save it or discard it first')
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="Dismiss"]')
        ?.click(),
    )
    expect(word()).toBeUndefined()
  })
})
