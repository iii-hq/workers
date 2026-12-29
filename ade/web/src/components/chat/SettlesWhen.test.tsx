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
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtxOptional: () => null,
}))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (original) => ({
  ...(await original<object>()),
  MessageList: () => null,
}))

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

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  disposeObserver.mockClear()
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
    'Settles by itself: Settle this once all ten are merged',
  )
  expect(line()?.textContent).toContain('7 of 10')
  rows = [rule({ progress: { have: 8, of: 10 } })]
  await act(async () => changed())
  expect(line()?.textContent).toContain('8 of 10')
  rows = []
  await act(async () => line()?.querySelector('button')?.click())
  expect(disposeObserver).toHaveBeenCalledExactlyOnceWith('o1', 's-1')
  expect(line()).toBeNull()
})

// Prevents: "0 of 10" from a harness that never says how far it is.
it('shows no numbers where the harness says none', async () => {
  rows = [rule()]
  await open()
  expect(line()?.textContent).toContain('Settles by itself')
  expect(line()?.textContent).not.toMatch(/\d of/)
})

it('is gone once the chat is settled', async () => {
  rows = [rule({ once: false })]
  await open({ ...chat, settled: { at: 5 } })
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
    'Settles by itself: the build is green',
  )
  expect(
    settlesWhenText({
      ...bare,
      functionId: 'cron::on-tick',
      args: { expression: '0 0 18 * * * *' },
    }),
  ).toBe('Settles by itself every day at 18:00')
})
