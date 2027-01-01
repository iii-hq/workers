// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useChatListArrangement } from '@/lib/chat-list-arrangement'
import {
  savePinnedConversationIds,
  usePinnedConversations,
} from '@/lib/pinned-conversations'
import { currentUndo } from '@/lib/undo-offers'
import { useUndoableList } from './use-undoable-list'

let root: Root
let pins: ReturnType<typeof usePinnedConversations>
let filing: ReturnType<typeof useChatListArrangement>
let list: ReturnType<typeof useUndoableList>

const onArchived = vi.fn()

function Probe() {
  pins = usePinnedConversations()
  filing = useChatListArrangement()
  list = useUndoableList(pins, filing, onArchived)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  localStorage.clear()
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
  expect(onArchived.mock.lastCall).toEqual(['b', true])
  await undo()
  expect(onArchived.mock.lastCall).toEqual(['b', false])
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
