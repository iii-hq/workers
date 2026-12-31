// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import type { Conversation } from '@/types/chat'
import { settlesWhenText, settlingObservers } from './SettlesWhen'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
const mocks = vi.hoisted(() => ({ ctx: null as object | null }))
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('@/lib/composer-insert', async (original) => ({
  ...(await original<object>()),
  requestComposerFocus: vi.fn(),
}))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (original) => ({
  ...(await original<object>()),
  MessageList: () => null,
}))

import { requestComposerFocus } from '@/lib/composer-insert'
import { ChatView } from './ChatView'

const rule = (extra: Partial<SessionObserverInfo> = {}) => ({
  id: 'o1',
  functionId: 'github::pr::on-merged',
  delivery: { kind: 'call' as const, functionId: 'harness::settle' },
  rule: 'Settle this once all ten are merged',
  ...extra,
})
const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: 'openai::gpt-6-astra',
  started: true,
  hydrated: true,
  status: 'done',
  messages: [],
  createdAt: 1,
  updatedAt: 2,
}

let root: Root
let host: HTMLDivElement
let rows: SessionObserverInfo[]
let changed: () => void
const disposeObserver = vi.fn(async () => {})

const open = (conversation = chat) => {
  const noop = vi.fn()
  const backend = {
    id: 'mock',
    listObservers: async () => rows,
    onObserversChanged: (_id: string, listener: () => void) => {
      changed = listener
      return () => {}
    },
    disposeObserver,
  } as unknown as ChatBackend
  return act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={backend}
          modelOptions={[{ id: 'openai::gpt-6-astra', label: 'Astra' }]}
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
}
const line = () => host.querySelector<HTMLElement>('[data-settles-when]')
const press = (name: string) =>
  act(async () =>
    [...document.querySelectorAll('button')]
      .find((b) => b.textContent?.trim() === name)
      ?.click(),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  disposeObserver.mockReset()
  vi.mocked(requestComposerFocus).mockClear()
  mocks.ctx = null
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('says what settles the chat and how far it is, and takes it off', async () => {
  rows = [rule({ progress: { have: 7, of: 10 } })]
  await open()
  expect(line()?.textContent).toContain(
    'Settles by itself: “Settle this once all ten are merged”',
  )
  expect(line()?.textContent).toContain('7 of 10')
  // An older harness doesn't say who set it up, and nobody guesses.
  expect(line()?.textContent).not.toContain('set by')
  rows = [rule({ progress: { have: 8, of: 10 }, madeBy: 'agent' })]
  await act(async () => changed())
  expect(line()?.textContent).toContain('· set by the agent· 8 of 10')
  // It asks first, with all of the words.
  await press('Don’t')
  expect(disposeObserver).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
    'Settle this once all ten are merged”, set by the agent.',
  )
  rows = []
  await press('Don’t settle')
  expect(disposeObserver).toHaveBeenCalledExactlyOnceWith('o1', 's-1')
  expect(line()).toBeNull()
  // The button had the focus and is gone.
  expect(requestComposerFocus).toHaveBeenCalledOnce()
})

it('stays when the harness can’t take it off, and says why', async () => {
  rows = [rule()]
  await open()
  disposeObserver.mockRejectedValue(new Error('the harness is away'))
  await press('Don’t')
  await press('Don’t settle')
  expect(line()).not.toBeNull()
  expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
    'the harness is away',
  )
  expect(requestComposerFocus).not.toHaveBeenCalled()
})

// Prevents: "another agent" about the chat's own, in Claude Code or Codex.
it('names whoever called from outside a turn of iii’s agent as what it knows', async () => {
  rows = [rule({ madeBy: 'client' })]
  await open()
  expect(line()?.textContent).toContain('· set by an agent or an app')
})

// Prevents: "0 of 10" from a harness that never says how far it is.
it('shows no numbers where the harness says none', async () => {
  rows = [rule()]
  await open()
  expect(line()?.textContent).toContain('Settles by itself')
  expect(line()?.textContent).not.toMatch(/\d of/)
})

it('is gone once the chat is settled, and in the archive', async () => {
  rows = [rule({ once: false })]
  await open({ ...chat, settled: { at: 5 } })
  expect(line()).toBeNull()
  mocks.ctx = {
    conversations: [],
    conversationRecords: [chat],
    connectionState: 'connected',
    harnessStatus: { present: true, loading: false },
    getDraftText: () => undefined,
    setDraftText: () => {},
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    archivedConversations: { chats: [chat], below: [], set: async () => null },
  }
  await open()
  expect(line()).toBeNull()
})

it('is only about observers that still can settle it', () => {
  const others = [
    rule({ delivery: { kind: 'notify' } }),
    rule({ delivery: { kind: 'call', functionId: 'state::set' } }),
    rule({ fired: true }),
    rule({ stopped: true }),
  ]
  expect(settlingObservers([...others, rule()])).toEqual([rule()])
})

it('without words of its own says what sets it off', () => {
  const bare = { ...rule(), rule: undefined }
  expect(settlesWhenText({ ...bare, action: 'the build is green' })).toBe(
    'Settles by itself after “the build is green”',
  )
  // The hours of a schedule are in UTC, so it names none.
  expect(
    settlesWhenText({
      ...bare,
      functionId: 'cron::on-tick',
      args: { expression: '0 0 18 * * * *' },
    }),
  ).toBe('Settles by itself at a set time')
})
