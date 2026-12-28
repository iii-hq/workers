// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { memoryIndexedDb } from '@/lib/saved-copy/memory-idb'
import { setSavedCopyOn } from '@/lib/saved-copy/setting'
import { openSavedCopy, type SavedCopy } from '@/lib/saved-copy/store'
import type { Conversation } from '@/types/chat'

const current = vi.hoisted(() => ({ copy: null as unknown }))
vi.mock('@/lib/saved-copy/current', () => ({
  savedCopyToShow: async () => current.copy,
  writeSavedCopy: async (write: (copy: SavedCopy) => Promise<void>) => {
    if (!current.copy) return false
    await write((await current.copy) as SavedCopy)
    return true
  },
  watchSavedCopy: () => {},
  tidySavedCopy: () => {},
  forgetSavedChats: () => {},
}))

import { type SavedChatList, useSavedChatList } from './use-saved-chat-list'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

type Props = Parameters<typeof useSavedChatList>[0]

type Shown = Omit<Props, 'conversations'> & Partial<Props>

function mount() {
  const result: { current: SavedChatList | null } = { current: null }
  function Probe(props: Props) {
    result.current = useSavedChatList(props).saved
    return null
  }
  const root = createRoot(document.createElement('div'))
  // The same array every time, as the store hands it out.
  const none: Conversation[] = []
  const show = (props: Shown) =>
    act(async () => root.render(<Probe conversations={none} {...props} />))
  return { result, show, unmount: () => act(async () => root.unmount()) }
}

const chat = (id: string, extra: Partial<Conversation> = {}) =>
  ({
    id,
    title: `Chat ${id}`,
    status: 'idle',
    messages: [],
    createdAt: 1,
    updatedAt: 2,
    ...extra,
  }) as unknown as Conversation

const base = {
  enabled: true,
  connectionState: 'connected' as const,
  failed: false,
}
const loading = { ...base, loading: true }
const answered = { ...base, loading: false }
const failed = { ...answered, failed: true }
const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms))
let copy: SavedCopy

beforeEach(async () => {
  vi.useFakeTimers()
  copy = openSavedCopy('garden', memoryIndexedDb().factory)
  current.copy = copy
})
afterEach(() => {
  vi.useRealTimers()
})

const save = async (conversations: Conversation[]) => {
  const visit = mount()
  await visit.show(loading)
  await visit.show({ ...answered, conversations })
  await settle(1_500)
  await visit.unmount()
}

it('shows the last list until the engine has answered, and then never again', async () => {
  await save([chat('a', { status: 'working' }), chat('b')])
  const { result, show } = mount()
  await show(loading)
  await settle()
  expect(result.current?.conversations.map((each) => each.id)).toEqual([
    'a',
    'b',
  ])
  expect(result.current?.conversations[0]?.status).toBe('idle')

  await show(answered)
  expect(result.current).toBeNull()
  await show(loading)
  expect(result.current).toBeNull()
})

it('keeps the copy, on screen and saved, when the list cannot be read', async () => {
  await save([chat('a')])
  const { result, show } = mount()
  await show(loading)
  await show(failed)
  await settle(5_000)
  expect(result.current?.conversations).toHaveLength(1)
  expect((await copy.readList())?.value).toHaveLength(1)
})

it('shows nothing that comes after the answer, a reconnect later neither', async () => {
  await save([chat('a')])
  let give: (copy: SavedCopy) => void = () => {}
  current.copy = new Promise<SavedCopy>((resolve) => {
    give = resolve
  })
  const { result, show } = mount()
  await show(loading)
  await show(answered)
  give(copy)
  await settle()
  for (const later of [
    loading,
    failed,
    { ...loading, enabled: false },
    loading,
  ]) {
    await show(later)
    await settle()
    expect(result.current).toBeNull()
  }
})

it('takes no missing session-manager for an empty list', async () => {
  await save([chat('a')])
  const { show } = mount()
  await show({ ...answered, enabled: false })
  await settle(5_000)
  await show(answered)
  await settle(5_000)
  expect((await copy.readList())?.value).toHaveLength(1)
})

it('saves right after the answer, and goes on while a reply streams', async () => {
  const { show } = mount()
  await show(loading)
  await show({ ...answered, conversations: [chat('a')] })
  await settle()
  expect((await copy.readList())?.value).toHaveLength(1)

  // A change every 100 ms, for longer than it waits between two saves.
  const rows = [chat('a'), chat('b')]
  for (let n = 0; n < 40; n += 1) {
    await show({ ...answered, conversations: [...rows] })
    await settle(100)
  }
  expect((await copy.readList())?.value).toHaveLength(2)
})

it('goes as soon as the address says that it is another project now', async () => {
  await save([chat('a')])
  const { result, show } = mount()
  await show(loading)
  await settle()
  expect(result.current?.conversations).toHaveLength(1)

  // The engine has said nothing yet.
  current.copy = null
  await show({ ...loading, connectionState: 'reconnecting' })
  await settle()
  expect(result.current).toBeNull()
})

it('comes back when it is turned off and on again, without a change', async () => {
  const { result, show } = mount()
  await save([chat('a')])
  await show(loading)
  await settle()
  expect(result.current).not.toBeNull()
  await act(() => setSavedCopyOn(false))
  expect(result.current).toBeNull()

  const conversations = [chat('a')]
  await show({ ...answered, conversations })
  await act(() => setSavedCopyOn(true))
  await settle(3_000)
  expect((await copy.readList())?.value).toHaveLength(1)
})

it('is saved later when it could not be saved at once', async () => {
  const { show } = mount()
  current.copy = null
  await show(loading)
  await show({ ...answered, conversations: [chat('a')] })
  await settle(3_000)
  current.copy = copy
  await show({ ...answered, conversations: [chat('a')] })
  await settle(3_000)
  expect((await copy.readList())?.value).toHaveLength(1)
})

it('is not there without a copy', async () => {
  current.copy = null
  const { result, show } = mount()
  await show(loading)
  await settle(5_000)
  expect(result.current).toBeNull()
})
