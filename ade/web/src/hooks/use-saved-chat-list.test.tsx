// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { memoryIndexedDb } from '@/lib/saved-copy/memory-idb'
import { setSavedCopyOn } from '@/lib/saved-copy/setting'
import { openSavedCopy, type SavedCopy } from '@/lib/saved-copy/store'
import { getSession } from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Conversation } from '@/types/chat'

vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  getSession: vi.fn(),
}))

const current = vi.hoisted(() => ({
  copy: null as unknown,
  /** Nobody can tell any more whose copy it is. */
  doubt: () => {},
  isInDoubt: false,
}))
vi.mock('@/lib/saved-copy/current', () => ({
  savedCopyToShow: async () => current.copy,
  savedCopyMatchesEngine: async () => true,
  isSavedCopyInDoubt: () => current.isInDoubt,
  onSavedCopyInDoubt: (listener: () => void) => {
    current.doubt = listener
    return () => {}
  },
  writeSavedCopy: async (
    write: (copy: SavedCopy, current: () => boolean) => Promise<boolean>,
  ) =>
    current.copy ? write((await current.copy) as SavedCopy, () => true) : false,
  watchSavedCopy: () => {},
  tidySavedCopy: () => {},
  forgetSavedChats: () => {},
}))

import { type SavedChatList, useSavedChatList } from './use-saved-chat-list'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

type Props = Parameters<typeof useSavedChatList>[0]

type Shown = Omit<Props, 'conversations' | 'directory'> & Partial<Props>

const directoryOf = (chats: readonly Conversation[]) =>
  new Set(chats.map((chat) => chat.id))

function mount() {
  const result: { current: SavedChatList | null; copy: SavedCopy | null } = {
    current: null,
    copy: null,
  }
  function Probe(props: Props) {
    const state = useSavedChatList(props)
    result.current = state.saved
    result.copy = state.copy
    return null
  }
  const root = createRoot(document.createElement('div'))
  // The same array every time, as the store hands it out.
  const none: Conversation[] = []
  const show = (props: Shown) =>
    act(async () =>
      root.render(
        <Probe
          conversations={none}
          directory={directoryOf(props.conversations ?? none)}
          {...props}
        />,
      ),
    )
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
  vi.mocked(getSession).mockReset().mockResolvedValue(null)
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

it('hands the chat its copy even when the live list answers first', async () => {
  const readList = vi.spyOn(copy, 'readList')
  let give!: (value: SavedCopy) => void
  current.copy = new Promise<SavedCopy>((resolve) => {
    give = resolve
  })
  const { show, result, unmount } = mount()
  await show(loading)
  await show(answered)
  await act(async () => give(copy))
  expect(result.copy).toBe(copy)
  expect(readList).not.toHaveBeenCalled()
  expect(result.current).toBeNull()
  await unmount()
})

it('ignores copy answers from a previous connection or after unmount', async () => {
  let give!: (value: SavedCopy) => void
  current.copy = new Promise<SavedCopy>((resolve) => {
    give = resolve
  })
  const { result, show, unmount } = mount()
  const readList = vi.spyOn(copy, 'readList')
  await show(loading)
  current.copy = null
  await show({ ...loading, connectionState: 'reconnecting' })
  await act(async () => give(copy))
  expect(result.copy).toBeNull()
  current.copy = new Promise<SavedCopy>((resolve) => {
    give = resolve
  })
  await show(loading)
  await unmount()
  await act(async () => give(copy))
  expect(readList).not.toHaveBeenCalled()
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

it('drops retained rows and their text on the next complete answer', async () => {
  const gone = Array.from({ length: 51 }, (_, n) => chat(`gone-${n}`))
  const live = [chat('here')]
  await save([...gone, ...live])
  await copy.writeChat('gone-50', ['old'], Date.now())
  const { show, unmount } = mount()
  await show(loading)
  await show({
    ...answered,
    conversations: [gone[50], ...live],
    directory: directoryOf(live),
  })
  await settle()
  expect((await copy.readList())?.value.map((row) => row.session_id)).toEqual([
    'here',
  ])
  expect(await copy.readChat('gone-50')).toBeNull()
  await unmount()
})

it('checks only omitted ends once, keeps a live side chat and retries a failed read on the next list', async () => {
  const ids = ['old', 'gone', 'archived', 'side', 'failed', 'new-0']
  await save(ids.map((id) => chat(id)))
  for (const id of ids) await copy.writeChat(id, [id], Date.now())
  const meta = (session_id: string, metadata = {}) =>
    ({ session_id, metadata }) as SessionMeta
  vi.mocked(getSession).mockImplementation(async (id) => {
    if (id === 'gone') return null
    if (id === 'failed') throw new Error('timeout')
    if (id === 'archived') return meta(id, { archived_at: 1 })
    if (id === 'side') return meta(id, { side_chat_of: 'new-0' })
    return meta(id)
  })
  const first = Array.from({ length: 200 }, (_, n) => chat(`new-${n}`))
  const { show, unmount } = mount()
  await show(loading)
  await show({ ...answered, conversations: first })
  await settle()
  for (const id of ['gone', 'archived'])
    expect(await copy.readChat(id)).toBeNull()
  for (const id of ['old', 'side', 'failed', 'new-0'])
    expect((await copy.readChat(id))?.value).toEqual([id])
  const all = [...first, chat('old', { updatedAt: 1 })]
  await show({ ...answered, conversations: all })
  await settle(2_000)
  expect(
    vi
      .mocked(getSession)
      .mock.calls.map(([id]) => id)
      .sort(),
  ).toEqual(['archived', 'failed', 'gone', 'old', 'side'])
  expect((await copy.readChat('side'))?.value).toEqual(['side'])
  vi.mocked(getSession).mockImplementation(async (id) =>
    id === 'failed' ? null : meta(id),
  )
  await show(loading)
  await show({ ...answered, conversations: all })
  await settle(2_000)
  expect(await copy.readChat('failed')).toBeNull()
  await unmount()
})

it('only checks hidden records at save time and drops an archive during streaming', async () => {
  const archived = chat('archived')
  await save([archived])
  await copy.writeChat(archived.id, ['old'], Date.now())
  const { show, unmount } = mount()
  const records = [archived]
  const scan = vi.fn(() => new Set([archived.id]))
  const directory = directoryOf(records)
  await show(loading)
  await show({ ...answered, conversations: records, directory })
  await settle()
  scan.mockClear()
  for (let n = 0; n < 10; n++) {
    await show({
      ...answered,
      conversations: [chat('stream', { updatedAt: n })],
      excludedFromCopy: scan,
      directory,
    })
    await settle(100)
  }
  expect(scan).not.toHaveBeenCalled()
  await settle(1_000)
  expect(scan).toHaveBeenCalledOnce()
  expect(await copy.readChat(archived.id)).toBeNull()
  await unmount()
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

it('shows no erased rows when it is turned off and on before the answer', async () => {
  await save([chat('a')])
  const { result, show } = mount()
  await show(loading)
  await settle()
  expect(result.current).not.toBeNull()
  await act(() => setSavedCopyOn(false))
  current.copy = null
  await act(() => setSavedCopyOn(true))
  await settle()
  expect(result.current).toBeNull()
})

it('goes from the screen once it is in doubt whose it is', async () => {
  await save([chat('a')])
  const { result, show } = mount()
  await show(loading)
  await settle()
  expect(result.current).not.toBeNull()
  await act(async () => current.doubt())
  expect(result.current).toBeNull()
})

it('stays away when it comes in doubt while it is read', async () => {
  await save([chat('a')])
  let read = () => {}
  const waits = new Promise<void>((resolve) => {
    read = resolve
  })
  current.copy = {
    ...copy,
    readList: () => waits.then(() => copy.readList()),
  }
  const { result, show } = mount()
  await show(loading)
  current.isInDoubt = true
  await act(async () => current.doubt())
  await act(async () => read())
  await settle()
  current.isInDoubt = false
  expect(result.current).toBeNull()
})

it('tries less and less often where nothing can be stored', async () => {
  const writeList = vi.fn(async () => false)
  current.copy = { ...copy, writeList }
  const { show } = mount()
  await show(loading)
  // A reply that streams for two minutes.
  for (let n = 0; n < 120; n++) {
    await show({ ...answered, conversations: [chat('a', { updatedAt: n })] })
    await settle(1_000)
  }
  expect(writeList.mock.calls.length).toBeGreaterThan(3)
  expect(writeList.mock.calls.length).toBeLessThan(8)
  // A new connection starts over.
  writeList.mockClear()
  const conversations = [chat('a', { updatedAt: 500 })]
  await show({
    ...answered,
    connectionState: 'disconnected',
    loading: true,
    conversations,
  })
  await show({ ...answered, conversations })
  await settle(3_000)
  expect(writeList).toHaveBeenCalled()
})

it('saves rows that change back while others are being stored', async () => {
  const { show } = mount()
  await show(loading)
  await show({ ...answered, conversations: [chat('a')] })
  await settle(3_000)
  let store = (_copy: SavedCopy) => {}
  current.copy = new Promise<SavedCopy>((resolve) => {
    store = resolve
  })
  await show({ ...answered, conversations: [chat('b')] })
  await settle(3_000)
  await show({ ...answered, conversations: [chat('a')] })
  await settle(3_000)
  await act(async () => store(copy))
  await settle(3_000)
  const kept = await copy.readList<{ session_id: string }>()
  expect(kept?.value.map((row) => row.session_id)).toEqual(['a'])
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
