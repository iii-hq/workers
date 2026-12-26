// @vitest-environment jsdom
import { sendInChat } from '@iii-dev/console-ui/chat'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { IiiClient } from '@/lib/iii-client'
import { type ConversationAdapter, startUiLoader } from '@/lib/ui-loader'
import type { Conversation } from '@/types/chat'
import type { ConsoleApi, SetupFn, UiAssetsEvent } from '@/types/injectable-ui'

/** A worker's page hands over text to send, and the chat has changed. */

const drafts = vi.hoisted(() => new Map<string, string>())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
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
    getDraftText: (id: string) => drafts.get(id),
    setDraftText: (id: string, text: string) => drafts.set(id, text),
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    settleUnsentMessage: () => {},
  }),
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const queueMessage = vi.fn()
const stream = vi.fn(async function* () {})
const selectConversation = vi.fn()
let root: Root
let stop: () => void
let page: Parameters<SetupFn>[0]

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret; jsdom has no layout.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  // A desktop: a chat that opens has the caret.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: /hover|pointer/.test(query),
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  drafts.clear()
  queueMessage.mockReset().mockRejectedValue(new Error('refused'))
  stream.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  let emit: (event: UiAssetsEvent) => void = () => {}
  const client = {
    browserId: 'test',
    call: async () => ({ disabled: false }),
    on: (_id: string, handler: typeof emit) => {
      emit = handler
      return () => {}
    },
    observe: () => () => {},
  } as unknown as IiiClient
  stop = startUiLoader(
    client,
    { iii: client, components: {}, tokens: [] } as unknown as ConsoleApi,
    {
      selectConversation: (id: string) => selectConversation(id),
    } as ConversationAdapter,
    {
      baseUrl: new URL('http://console.test/'),
      importModule: async () => ({
        default: (host: Parameters<SetupFn>[0]) => {
          page = host
        },
      }),
    },
  )
  emit({
    op: 'sync',
    assets: [{ path: 'sentinel/page.js', kind: 'script', hash: 'one' }],
  })
  await vi.waitFor(() => expect(page).toBeDefined())
})

afterEach(async () => {
  await act(async () => root.unmount())
  stop()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
const noop = () => {}
/** The chats on screen, side by side. */
async function show(
  ...chats: [
    id: string,
    status: Conversation['status'],
    model?: string | null,
  ][]
) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        {chats.map(([id, status, model = MODEL]) => (
          <div key={id} data-chat={id}>
            <ChatView
              conversation={{
                id,
                title: id,
                model,
                started: true,
                hydrated: true,
                status,
                messages: [],
                createdAt: 1,
                updatedAt: 2,
              }}
              backend={
                { id: 'mock', queueMessage, stream } as unknown as ChatBackend
              }
              modelOptions={[{ id: MODEL, label: 'Astra' }]}
              catalogLoading={false}
              onUpdateModel={noop}
              onUpdateThinkingLevel={noop}
              onUpdateWorkingDir={noop}
              onAppendMessage={noop}
              onPatchMessage={noop}
              onCompactConversation={noop}
            />
          </div>
        ))}
      </TooltipProvider>,
    ),
  )
  await settle()
}
const open = (
  id: string,
  status: Conversation['status'],
  model?: string | null,
) => show([id, status, model])
const box = (chat = '') =>
  document.querySelector<HTMLElement>(
    `${chat && `[data-chat="${chat}"] `}[contenteditable="true"]`,
  )
async function send() {
  await act(async () =>
    document
      .querySelector<HTMLElement>(
        '[aria-label="send message"], [aria-label="queue message"]',
      )
      ?.click(),
  )
  await settle()
}

it('a message is refused, the chat changes, and a page that names no chat sends nothing there', async () => {
  drafts.set('first', 'Refused')
  await open('first', 'working')
  await send()
  expect(queueMessage).toHaveBeenCalledOnce()

  await open('second', 'idle')
  act(() => {
    page.chat.compose({ text: 'Delete the old ones', submit: true })
  })
  await settle()
  expect(stream).not.toHaveBeenCalled()
  expect(box()?.textContent).toContain('Delete the old ones')
})

it('a page that names the chat, as a question card does, still sends', async () => {
  await open('second', 'idle')
  act(() => {
    page.chat.compose({ text: 'Pear', submit: true, sessionId: 'second' })
  })
  await settle()
  expect(stream).toHaveBeenCalledOnce()
  expect(box()?.textContent).not.toContain('Pear')
})

it('a card answers in its own chat after a refused message there, though the other one was used last', async () => {
  drafts.set('first', 'Refused')
  await show(['first', 'working'], ['second', 'idle'])
  await send()
  expect(queueMessage).toHaveBeenCalledOnce()
  await act(async () => {
    box('first')?.blur()
    box('second')?.focus()
  })
  expect(document.activeElement).toBe(box('second'))

  queueMessage.mockClear().mockResolvedValue(undefined)
  act(() => {
    page.chat.compose({ text: 'Pear', submit: true, sessionId: 'first' })
  })
  await settle()
  expect(queueMessage).toHaveBeenCalledExactlyOnceWith(
    'Pear',
    MODEL,
    expect.objectContaining({ sessionId: 'first' }),
  )
  expect(stream).not.toHaveBeenCalled()
  expect(box('second')?.textContent).toBe('')
})

// Prevents: a send a page named its chat for, taking text along that nobody
// decided to send.
it('unnamed text that joins a send still waiting stops it, and both texts stay', async () => {
  // It has no model yet, so the send waits.
  await open('second', 'idle', null)
  act(() => {
    page.chat.compose({ text: 'Pear', submit: true, sessionId: 'second' })
  })
  await settle()
  expect(stream).not.toHaveBeenCalled()
  act(() => {
    page.chat.compose({ text: 'Delete the old ones', submit: true })
  })
  await settle()
  await open('second', 'idle')
  expect(stream).not.toHaveBeenCalled()
  expect(box()?.textContent).toContain('Pear')
  expect(box()?.textContent).toContain('Delete the old ones')
})

it('a page sends in its own chat while another one is on screen', async () => {
  drafts.set('first', 'half a thought')
  await open('first', 'idle')
  selectConversation.mockReset()
  // The page asks again on its own clock; the chat answers once it is shown
  // and has the caret, however long that takes here.
  let shown = 'first'
  const asked: string[] = []
  const chat: typeof page.chat = {
    ...page.chat,
    compose: (draft) => {
      asked.push(shown)
      return shown === 'opening' ? 'unavailable' : page.chat.compose(draft)
    },
  }
  const sent = sendInChat(chat, { sessionId: 'second', text: 'Record it' })
  expect(selectConversation).toHaveBeenCalledExactlyOnceWith('second')
  // The chat being left is asked too, before and after, and takes nothing.
  expect(new Set(asked)).toEqual(new Set(['first']))
  expect(stream).not.toHaveBeenCalled()
  shown = 'opening'
  await open('second', 'idle')
  expect(stream).not.toHaveBeenCalled()
  shown = 'second'
  await act(async () => {
    expect(await sent).toBe(true)
  })
  await settle()
  expect(stream).toHaveBeenCalledExactlyOnceWith(
    'Record it',
    MODEL,
    expect.objectContaining({ sessionId: 'second' }),
  )
  expect(drafts.get('first')).toBe('half a thought')
})
