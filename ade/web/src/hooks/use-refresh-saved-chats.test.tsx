// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { SavedMessage } from '@/lib/saved-copy/chat'
import {
  resetSavedCopyForTests,
  watchSavedCopy,
} from '@/lib/saved-copy/current'
import { memoryIndexedDb } from '@/lib/saved-copy/memory-idb'
import { setSavedCopyOn } from '@/lib/saved-copy/setting'
import {
  openSavedCopy,
  SAVED_COPY_LIMITS,
  type SavedCopy,
} from '@/lib/saved-copy/store'
import type { Conversation } from '@/types/chat'
import { useSavedChatList } from './use-saved-chat-list'
import { useSavedChats } from './use-saved-chats'

const client = vi.hoisted(() => ({
  call: vi.fn(),
  addConnectionStateListener: vi.fn(),
}))
vi.mock('@/lib/engine-storage', () => ({ bootEngineId: () => 'home' }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))

type Props = Parameters<typeof useSavedChats>[0]
const chat = (id: string, updatedAt = 2, extra: Partial<Conversation> = {}) =>
  ({
    id,
    title: id,
    status: 'done',
    hydrated: false,
    messages: [],
    createdAt: 1,
    updatedAt,
    ...extra,
  }) as Conversation

const reply = (text: string, n = 1) => ({
  entry_id: `e_${n}`,
  message: {
    role: 'assistant',
    timestamp: n,
    model: 'test',
    provider: 'test',
    stop_reason: 'end',
    content: [{ type: 'text', text }],
  },
})
const tail = { messages: [reply('new')], has_more: false }
let copy: SavedCopy
let root: Root
let hidden: boolean
function Probe(props: Props) {
  useSavedChats(props)
  return null
}
const show = (conversations: Conversation[], props: Partial<Props> = {}) =>
  act(async () =>
    root.render(
      <Probe
        copy={copy}
        listed
        connectionState="connected"
        conversations={conversations}
        {...props}
      />,
    ),
  )
const later = (ms = 2_500) => act(async () => vi.advanceTimersByTimeAsync(ms))
const text = async (id: string) =>
  (await copy.readChat<SavedMessage>(id))?.value.map((message) => message.text)
const seed = async (...ids: string[]) => {
  await copy.writeList(
    ids.map((session_id) => ({ session_id })),
    Date.now(),
  )
  for (const [n, id] of ids.entries())
    await copy.writeChat(id, [{ text: 'old' }], Date.now() - ids.length + n, {
      revision: 1,
    })
}
function holdRead() {
  let finish!: () => void
  const wait = new Promise((resolve) => {
    finish = () => resolve(tail)
  })
  client.call.mockReturnValueOnce(wait)
  return finish
}
function visibility(value: boolean) {
  hidden = value
  document.dispatchEvent(new Event('visibilitychange'))
}

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  hidden = false
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden)
  const { factory } = memoryIndexedDb()
  vi.stubGlobal('indexedDB', factory)
  resetSavedCopyForTests()
  await setSavedCopyOn(true)
  client.addConnectionStateListener.mockImplementation((tell) =>
    tell('connected'),
  )
  client.call.mockReset().mockResolvedValueOnce({ id: 'garden' })
  watchSavedCopy()
  await later(0)
  expect(client.call).toHaveBeenCalledWith(
    'ade::copy-id',
    {},
    expect.anything(),
  )
  client.call.mockClear().mockResolvedValue(tail)
  copy = openSavedCopy('garden', factory)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

it.each([
  ['address', 'kitchen'],
  ['list', 'kitchen'],
  ['list', 'garden'],
  ['address', 'garden'],
])(
  'checks the copy when the %s arrives first and the engine says %s',
  async (first, project) => {
    await seed('shared')
    expect(await text('shared')).toEqual(['old'])
    resetSavedCopyForTests()
    let engine!: (value: { id: string }) => void
    client.call.mockReturnValueOnce(
      new Promise((resolve) => {
        engine = resolve
      }),
    )
    let address!: () => void
    vi.stubGlobal(
      'WebSocket',
      class {
        onmessage?: (message: { data: string }) => void
        constructor() {
          address = () => this.onmessage?.({ data: 'garden' })
        }
        close() {}
      },
    )
    const handed: SavedCopy[] = []
    const live = chat('shared', 2, { title: project })
    let preview: SavedCopy | null = null
    function List({ stage }: { stage: 'saved' | 'event' | 'list' }) {
      const record = stage === 'saved' ? null : live
      const state = useSavedChatList({
        enabled: true,
        connectionState: 'connected',
        loading: stage !== 'list',
        failed: false,
        conversations: record ? [record] : [],
        directory: () => (record ? 'listed' : undefined),
      })
      preview = state.canShow(live.id, record) ? state.copy : null
      if (record && preview) handed.push(preview)
      return null
    }
    await act(async () => root.render(<List stage="saved" />))
    if (first === 'address') {
      await act(async () => address())
      expect(preview).not.toBeNull()
    }
    // A creation event brings the live title before the list.
    await act(async () => root.render(<List stage="event" />))
    expect(preview).toBeNull()
    await act(async () => root.render(<List stage="list" />))
    if (first === 'list') await act(async () => address())
    await later(200)
    expect(handed).toEqual([])
    await act(async () => engine({ id: project }))
    await later()
    if (project === 'kitchen') expect(handed).toEqual([])
    else
      expect((await handed.at(-1)?.readChat('shared'))?.value).toEqual([
        { text: 'old' },
      ])
  },
)

it('folds a burst into one tail read when the turn ends, even after a reload', async () => {
  await seed('a')
  await show([chat('a', 2, { status: 'working' })])
  await later()
  expect(client.call).not.toHaveBeenCalled()
  await show([chat('a', 3)])
  await show([chat('a', 4)])
  await later()
  expect(await text('a')).toEqual(['new'])
  expect((await copy.chatRevisions()).get('a')).toBe(4)
  await show([], { listed: false })
  await show([chat('a', 4), chat('never-saved')])
  await later()
  expect(client.call).toHaveBeenCalledOnce()
})

it('groups changes that arrive while another chat is being read', async () => {
  await seed('a', 'b')
  const finish = holdRead()
  await show([chat('a'), chat('b', 1)])
  await later(500)
  await show([chat('a'), chat('b', 2)])
  await later(10)
  finish()
  await later(100)
  expect(client.call).toHaveBeenCalledOnce()
  await show([chat('a'), chat('b', 3)])
  await later()
  expect(client.call).toHaveBeenCalledTimes(2)
  expect((await copy.chatRevisions()).get('b')).toBe(3)
})

it('keeps a finished reply when a panel closes before a retry', async () => {
  await seed('a', 'b')
  const b = chat('b', 2, {
    hydrated: true,
    messages: [{ id: 'm', role: 'user', content: 'hello', createdAt: 2 }],
  })
  await show([chat('a'), b])
  await later(1_900)
  expect(await text('a')).toEqual(['new'])

  const a = chat('a', 2, {
    hydrated: true,
    messages: [{ id: 'q', role: 'user', content: 'question', createdAt: 1 }],
  })
  const loadErrors = { a: 'Unable to load messages.' }
  await show([a, b], { loadErrors, watchedIds: new Set(['a', 'b']) })
  await later(200)
  expect(await text('b')).toEqual(['hello'])
  await show([{ ...a, hydrated: false }, b], { loadErrors })
  await later()
  expect(await text('a')).toEqual(['new'])
  expect(client.call).toHaveBeenCalledOnce()

  await show([chat('a', 3, { hydrated: true, messages: b.messages }), b])
  await later()
  expect(await text('a')).toEqual(['hello'])
})

it('skips open panels, even while loading, and saves the revision with visible text', async () => {
  await seed('a', 'loading')
  const open = chat('a', 7, {
    hydrated: true,
    serverStatusUpdatedAt: 6,
    messages: [{ id: 'm', role: 'user', content: 'typed', createdAt: 5 }],
  })
  await show([open, chat('loading')], { watchedIds: new Set(['a', 'loading']) })
  await later()
  expect(await text('a')).toEqual(['typed'])
  await show([chat('a', 8, { serverStatusUpdatedAt: 6 })])
  await later()
  expect(client.call).not.toHaveBeenCalled()
})

it('waits for a visible tab and a confirmed list and ignores ineligible chats', async () => {
  await seed('a', 'draft', 'automatic')
  const chats = [
    chat('a'),
    chat('draft', 2, { draft: true }),
    chat('automatic', 2, { kind: 'automation' }),
  ]
  await show(chats, { listed: false })
  await later()
  visibility(true)
  await show(chats)
  await later()
  expect(client.call).not.toHaveBeenCalled()
  visibility(false)
  await later()
  expect(client.call).toHaveBeenCalledOnce()
  expect(await text('a')).toEqual(['new'])
})

it('pauses between reads and drops a result from a lost connection', async () => {
  await seed('a', 'b')
  const chats = [chat('a'), chat('b')]
  const finishFirst = holdRead()
  await show(chats)
  await later()
  expect(client.call).toHaveBeenCalledOnce()
  visibility(true)
  finishFirst()
  await later()
  expect(client.call).toHaveBeenCalledOnce()
  expect(await text('a')).toEqual(['new'])
  const finish = holdRead()
  visibility(false)
  await later()
  expect(client.call).toHaveBeenCalledTimes(2)
  await show(chats, { connectionState: 'disconnected' })
  finish()
  await later()
  expect(await text('b')).toEqual(['old'])
  expect(client.call).toHaveBeenCalledTimes(2)
})

it.each(['deleted', 'archived', 'working', 'disabled'] as const)(
  'does not restore a chat that was %s while the read was pending',
  async (change) => {
    await seed('a')
    const finish = holdRead()
    await show([chat('a')])
    await later()
    if (change === 'deleted') await copy.deleteChats(['a'], Date.now())
    if (change === 'archived') await copy.writeList([], Date.now())
    if (change === 'working') await show([chat('a', 3, { status: 'working' })])
    if (change === 'disabled') await act(async () => setSavedCopyOn(false))
    finish()
    await later()
    expect(await text('a')).toEqual(change === 'working' ? ['old'] : undefined)
    expect(client.call).toHaveBeenCalledOnce()
  },
)

it('checks again after a different tab has saved, cleared or evicted a chat', async () => {
  await seed('a', 'b', 'c')
  const finish = holdRead()
  await show([chat('a'), chat('b'), chat('c')])
  await later()
  await copy.writeChat('a', [], Date.now())
  await copy.writeChat('b', [{ text: 'newer' }], Date.now(), { revision: 3 })
  await copy.deleteChats(['c'], Date.now())
  finish()
  await later()
  expect(client.call).toHaveBeenCalledOnce()
  expect(await text('a')).toBeUndefined()
  expect(await text('b')).toEqual(['newer'])
  expect(await text('c')).toBeUndefined()
})

it('stops on connection loss before the next render', async () => {
  await seed('a', 'b')
  const finish = holdRead()
  await show([chat('a'), chat('b')])
  await later()
  client.addConnectionStateListener.mock.calls.at(-1)?.[0]('disconnected')
  finish()
  await later()
  expect(await text('a')).toEqual(['old'])
  expect(client.call).toHaveBeenCalledOnce()
})

it('forgets a refused or missing chat and keeps the old copy on timeout', async () => {
  const ids = ['a', 'b', 'c', 'd', 'e', 'f']
  await seed(...ids)
  client.call
    .mockRejectedValueOnce({ code: 'permission_denied' })
    .mockRejectedValueOnce(new Error('session/not_found: gone'))
    .mockRejectedValueOnce({
      code: 'invocation_failed',
      message: 'handler error: session/not_found: gone',
    })
    .mockRejectedValueOnce({
      code: 'handler_error',
      message: 'handler error: session/not_found: gone',
    })
    .mockRejectedValueOnce({ code: 'timeout' })
    .mockRejectedValueOnce({ code: 'function_not_found' })
  await show(ids.map((id) => chat(id)))
  await later()
  expect((await copy.readList())?.value).toEqual([
    { session_id: 'e' },
    { session_id: 'f' },
  ])
  for (const id of ids.slice(0, 4)) expect(await text(id)).toBeUndefined()
  for (const id of ids.slice(4)) expect(await text(id)).toEqual(['old'])
})

it('uses the same masking, message selection and size limit as an open chat', async () => {
  await seed('a')
  client.call.mockResolvedValueOnce({
    messages: [
      reply('x'.repeat(SAVED_COPY_LIMITS.length)),
      reply('Use sk-proj-abcdef0123456789', 2),
      {
        ...reply('unfinished', 3),
        message: { ...reply('unfinished', 3).message, stop_reason: 'aborted' },
      },
    ],
  })
  await show([chat('a')])
  await later()
  expect(await text('a')).toEqual(['Use [masked]'])
})

it('counts calls and UTF-8 payload bytes when 20 chats finish while one is open', async () => {
  const ids = Array.from({ length: 20 }, (_, i) => `chat-${i}`)
  await seed(...ids, 'open')
  const open = chat('open', 1, { hydrated: true })
  const bytes = (value: unknown) =>
    new TextEncoder().encode(JSON.stringify(value)).length
  let sent = 0
  let received = 0
  client.call.mockImplementation(async (name, input) => {
    sent += bytes({ name, input })
    const page = {
      messages: Array.from({ length: input.limit }, (_, n) =>
        reply(`Reply ${n} — ${'x'.repeat(256)}`, n),
      ),
      has_more: true,
    }
    received += bytes(page)
    return page
  })
  await show([open, ...ids.map((id) => chat(id, 2, { status: 'working' }))])
  await later()
  await show([open, ...ids.map((id) => chat(id, 3))])
  await later()
  expect(
    client.call.mock.calls.map(([name, input]) => [name, input.session_id]),
  ).toEqual(ids.slice(-9).map((id) => ['session::messages-tail', id]))
  expect((await copy.chatRevisions()).size).toBe(10)
  expect({ sent, received }).toEqual({ sent: 1_134, received: 57_510 })
})
