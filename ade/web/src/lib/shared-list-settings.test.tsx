// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useChatListArrangement } from './chat-list-arrangement'
import {
  PINNED_CONVERSATIONS_KEY,
  savePinnedConversationIds,
  usePinnedConversations,
} from './pinned-conversations'

type Reader = { pins: readonly string[]; archived: string[] } & Pick<
  ReturnType<typeof usePinnedConversations>,
  'togglePin'
> &
  Pick<ReturnType<typeof useChatListArrangement>, 'toggleArchiveChat'>

const readers: Record<string, Reader> = {}
function Read({ name }: { name: string }) {
  const { pinnedIds, togglePin } = usePinnedConversations()
  const { archivedChats, toggleArchiveChat } = useChatListArrangement()
  readers[name] = {
    pins: pinnedIds,
    archived: [...archivedChats],
    togglePin,
    toggleArchiveChat,
  }
  return null
}

let root: Root
const show = (...names: string[]) =>
  act(async () =>
    root.render(names.map((name) => <Read key={name} name={name} />)),
  )
const both = (name: string, id: string) =>
  act(async () => {
    readers[name].togglePin(id)
    readers[name].toggleArchiveChat(id)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

// Prevents: a chat's header, opened later, that takes back what the list shows,
// because the browser could not store it.
it('starts from what is shown, also when nothing could be stored', async () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('full', 'QuotaExceededError')
  })
  await show('list')
  await both('list', 'a')
  await show('list', 'header')
  await both('header', 'c')
  for (const name of ['list', 'header'])
    expect(readers[name]).toMatchObject({
      pins: ['c', 'a'],
      archived: ['c', 'a'],
    })
})

it('reads the store again once nobody shows it any more', async () => {
  await show('list')
  await both('list', 'a')
  await show()
  window.localStorage.clear()
  await show('list')
  expect(readers.list).toMatchObject({ pins: [], archived: [] })
})

// Prevents: a pin that overwrites the ones another tab set meanwhile.
it('takes in what another tab pinned', async () => {
  await show('list')
  await both('list', 'a')
  savePinnedConversationIds(['b', 'a'])
  await act(async () => {
    window.dispatchEvent(
      new StorageEvent('storage', { key: PINNED_CONVERSATIONS_KEY }),
    )
  })
  await show('list', 'header')
  await both('header', 'c')
  expect(readers.list.pins).toEqual(['c', 'b', 'a'])
})
