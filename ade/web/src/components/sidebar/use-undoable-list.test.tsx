// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useChatListArrangement } from '@/lib/chat-list-arrangement'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import {
  savePinnedConversationIds,
  usePinnedConversations,
} from '@/lib/pinned-conversations'
import { currentUndo } from '@/lib/undo-offers'
import { useUndoableList } from './use-undoable-list'

let root: Root
let failure: string | null
let engine: Parameters<typeof useUndoableList>[2]
const archiving = vi.fn<(id: string, refused: Promise<boolean>) => void>()
/** Pins the engine keeps; without them they are this browser's. */
let pinning: Parameters<typeof usePinnedConversations>[0]
let settling: Parameters<typeof useUndoableList>[3]
let pins: ReturnType<typeof usePinnedConversations>
let filing: ReturnType<typeof useChatListArrangement>
let list: ReturnType<typeof useUndoableList>

function Probe() {
  pins = usePinnedConversations(pinning)
  filing = useChatListArrangement()
  failure = useListFailure()
  list = useUndoableList(pins, filing, engine, settling, archiving)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  localStorage.clear()
  engine = undefined
  archiving.mockClear()
  pinning = undefined
  settling = undefined
  tellListFailure(null)
  savePinnedConversationIds(['a', 'b', 'c'])
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})
afterEach(async () => {
  vi.runAllTimers()
  vi.useRealTimers()
  await act(async () => root.unmount())
})

const undo = () => act(async () => currentUndo()?.undo())

it('puts an unpinned chat back in its place', async () => {
  await act(async () => list.pin('b'))
  expect(pins.pinnedIds).toEqual(['a', 'c'])
  expect(currentUndo()?.text).toBe('Chat unpinned')
  await undo()
  expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
})

// Prevents: "Pin" taking off a pin another device set a moment ago.
it('changes no pin that is as it was asked to be', async () => {
  await act(async () => list.pin('b', true))
  await act(async () => list.pin('x', false))
  expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
  expect(currentUndo()).toBeNull()
  await act(async () => list.pin('x', true))
  await act(async () => list.pin('b', false))
  expect(pins.pinnedIds).toEqual(['x', 'a', 'c'])
})

it('takes back several unpins at once, in the order they had', async () => {
  await act(async () => list.pin('a'))
  await act(async () => list.pin('b'))
  expect(currentUndo()?.text).toBe('2 chats unpinned')
  await undo()
  expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
})

it('archives a pinned chat, and undo brings back both', async () => {
  await act(async () => list.archive('b'))
  expect([...filing.archivedChats]).toEqual(['b'])
  expect(pins.pinnedIds).toEqual(['a', 'c'])
  await undo()
  expect([...filing.archivedChats]).toEqual([])
  expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
})

it('never archives again when the undo comes after the reader did it by hand', async () => {
  await act(async () => list.archiveProject('chat-project:x'))
  await act(async () => filing.archiveGroup('chat-project:x', false))
  await undo()
  expect([...filing.archivedGroups]).toEqual([])
})

it('undoes an unpin after the list that asked for it was closed', async () => {
  await act(async () => list.pin('b'))
  await act(async () => root.unmount())
  currentUndo()?.undo()
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
})

describe('where the engine keeps the pins', () => {
  type Pinning = NonNullable<typeof pinning>
  const show = async (set: Pinning['set']) => {
    savePinnedConversationIds([])
    const ids = ['a', 'b', 'c']
    pinning = { available: true, ids, now: () => ids, set }
    await act(async () => root.unmount())
    root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe />))
  }

  it('leaves the pin on a chat that is archived, and with its undo', async () => {
    const set = vi.fn<Pinning['set']>(async () => ({}))
    await show(set)
    await act(async () => list.archive('b'))
    await undo()
    expect(set).not.toHaveBeenCalled()
  })

  it('offers no undo for an unpin the engine refused', async () => {
    await show(async () => ({ error: new Error('offline') }))
    await act(async () => list.pin('b'))
    expect(currentUndo()).toBeNull()
    expect(failure).toBe('The chat was not unpinned: offline')
  })

  it('says no longer that it failed once it is tried again', async () => {
    const set = vi.fn<Pinning['set']>(async () => ({}))
    set.mockResolvedValueOnce({ error: new Error('offline') })
    await show(set)
    await act(async () => list.pin('b'))
    expect(failure).toContain('offline')
    await act(async () => list.pin('b'))
    expect(failure).toBeNull()
  })
})

describe('where the engine keeps the archive', () => {
  type Engine = NonNullable<typeof engine>
  const chat = (id: string) => ({ id }) as Engine['chats'][number]
  const answers = (...results: Awaited<ReturnType<Engine['set']>>[]) => {
    const set = vi.fn<Engine['set']>()
    for (const result of results) set.mockResolvedValueOnce(result)
    return set
  }
  const show = async (chats: string[], set: Engine['set']) => {
    engine = { chats: chats.map(chat), set }
    await act(async () => root.render(<Probe />))
  }

  it('archives there, and undo brings the chat and its pin back', async () => {
    const set = answers({ archived: true }, { archived: false })
    await show([], set)
    await act(async () => list.archive('b'))
    expect(set).toHaveBeenLastCalledWith('b', true)
    expect(pins.pinnedIds).toEqual(['a', 'c'])
    expect([...filing.archivedChats]).toEqual([])
    await undo()
    expect(set).toHaveBeenLastCalledWith('b', false)
    expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
  })

  it('says of each archive whether it was refused', async () => {
    const error = new Error('offline')
    const refused = async () => archiving.mock.lastCall?.[1]
    await show([], answers({ archived: true }, { archived: false, error }))
    await act(async () => list.archive('b'))
    await expect(refused()).resolves.toBe(false)
    await act(async () => list.archive('c'))
    await expect(refused()).resolves.toBe(true)
    // Undone before the engine had answered, or brought back by a message in
    // it: not there, and still no refusal.
    await show([], answers({ archived: false }))
    await act(async () => list.archive('a'))
    await expect(refused()).resolves.toBe(false)
    // The call failed, and the chat is in the archive all the same.
    await show([], answers({ archived: true, error }))
    await act(async () => list.archive('a'))
    await expect(refused()).resolves.toBe(false)
    // Unarchiving is no archive.
    archiving.mockClear()
    await show(['d'], answers({ archived: false }))
    await act(async () => list.archive('d'))
    expect(archiving).not.toHaveBeenCalled()
  })

  it('settles a settled chat again once it is out of the archive', async () => {
    settling = { isSettled: (id) => id === 'b', again: vi.fn() }
    await show([], answers({ archived: true }, { archived: false }))
    await act(async () => list.archive('b'))
    await undo()
    expect(settling.again).toHaveBeenCalledExactlyOnceWith('b')
    // It is still in there: settling it would only fail as well.
    const error = new Error('offline')
    await show([], answers({ archived: true }, { archived: true, error }))
    await act(async () => list.archive('b'))
    await undo()
    expect(settling.again).toHaveBeenCalledOnce()
  })

  it('puts the pin back, offers no undo and says why when it fails', async () => {
    const error = new Error('no room on the disk')
    await show([], answers({ archived: false, error }))
    await act(async () => list.archive('b'))
    expect(pins.pinnedIds).toEqual(['a', 'b', 'c'])
    expect(currentUndo()).toBeNull()
    expect(failure).toBe('The chat was not archived: no room on the disk')
  })

  it('says it once when only the undo failed', async () => {
    const error = new Error('offline')
    const both = Promise.resolve({ archived: true, error })
    await show([], vi.fn<Engine['set']>().mockReturnValue(both))
    await act(async () => {
      list.archive('b')
      currentUndo()?.undo()
    })
    expect(failure).toBe('The chat was not unarchived: offline')
  })

  it('unarchives there what is archived there', async () => {
    const set = answers({ archived: false })
    await show(['x'], set)
    await act(async () => list.archive('x'))
    expect(set).toHaveBeenCalledExactlyOnceWith('x', false)
    expect(currentUndo()?.text).toBe('Chat unarchived')
  })

  it('takes one that is on its way there out of this browser too', async () => {
    await act(async () => filing.archiveChat('x', true))
    await show(['x'], answers({ archived: false }))
    await act(async () => list.archive('x'))
    expect([...filing.archivedChats]).toEqual([])
  })

  it('takes a chat filed only in this browser out of it only here', async () => {
    const set = answers()
    await act(async () => filing.archiveChat('old', true))
    await show([], set)
    await act(async () => list.archive('old'))
    expect(set).not.toHaveBeenCalled()
    expect([...filing.archivedChats]).toEqual([])
  })

  it('files a chat here when the engine turns out to have none', async () => {
    await show([], answers(null, null))
    await act(async () => list.archive('b'))
    expect([...filing.archivedChats]).toEqual(['b'])
    await undo()
    expect([...filing.archivedChats]).toEqual([])
  })
})
