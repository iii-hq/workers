// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { chatsSending, heldMessage } from '@/lib/chat-sends'
import { insertIntoComposer } from '@/lib/composer-insert'
import { refillComposers } from '@/lib/composer-refill'
import type { Conversation } from '@/types/chat'

/** A question card's answer that waits because the chat cannot send yet. */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  askAgent: (_text: string, _send: boolean) => {},
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: (props: { onAskAgent: typeof mocks.askAgent }) => {
    mocks.askAgent = props.onAskAgent
    return null
  },
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

let draft: string
let root: Root
const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: null,
  hydrated: true,
  started: true,
  status: 'idle',
  messages: [],
  createdAt: 1,
  updatedAt: 2,
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  draft = 'half a thought'
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => draft,
    setDraftText: (_id: string, text: string) => {
      draft = text
    },
    getDraftAttachments: () => undefined,
    setDraftAttachments: vi.fn(),
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

/** The chat, once per key: each is a view of its own. */
const show = (...views: string[]) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        {views.map((view) => (
          <ChatView
            key={view}
            conversation={chat}
            backend={{ id: 'real' } as unknown as ChatBackend}
            modelOptions={[]}
            catalogLoading={false}
            onUpdateModel={noop}
            onUpdateThinkingLevel={noop}
            onUpdateWorkingDir={noop}
            onAppendMessage={noop}
            onPatchMessage={noop}
            onCompactConversation={noop}
          />
        ))}
      </TooltipProvider>,
    ),
  )
const noop = vi.fn()
const editor = () => document.querySelector('[contenteditable="true"]')
const answer = () =>
  act(async () => insertIntoComposer('Tree: Pear', { submit: true }))

it('survives a new composer, and stays in the draft when the chat closes', async () => {
  await show('a')
  const first = editor()
  await answer()
  // The side panel writes into the draft, which replaces the composer.
  await act(async () => mocks.askAgent('Update the summary', false))
  expect(editor()).not.toBe(first)
  expect(draft).toBe('half a thought\n\nUpdate the summary')
  // Whatever takes the page away waits for it.
  expect(chatsSending()).toEqual(['s-1'])
  expect(heldMessage()).toContain('an answer waits beside your draft')
  await act(async () => root.unmount())
  expect(draft).toBe('half a thought\n\nUpdate the summary\n\nTree: Pear')
  expect(chatsSending()).toEqual([])
})

it.each([
  ['stays open', ['a', 'b']],
  ['opens in the same moment', ['a']],
])('shows in another view of the chat that %s', async (_when, before) => {
  await show(...before)
  await answer()
  expect(document.body.textContent).not.toContain('Tree: Pear')
  await show('b')
  expect(draft).toBe('half a thought\n\nTree: Pear')
  expect(editor()?.textContent).toContain('Tree: Pear')
})

it('shows what another window wrote in the draft', async () => {
  await show('a')
  const first = editor()
  draft = 'half a thought, and the other half'
  await act(async () => refillComposers(chat.id))
  expect(editor()).not.toBe(first)
  expect(editor()?.textContent).toBe('half a thought, and the other half')
})
