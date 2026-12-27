// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import {
  CHAT_LIST_ARRANGEMENT_KEY,
  loadArchivedGroups,
  useChatListArrangement,
} from './chat-list-arrangement'

it('knows a project archived for this visit when the browser stores nothing', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('QuotaExceededError')
  })
  let list = {} as ReturnType<typeof useChatListArrangement>
  function Probe() {
    list = useChatListArrangement()
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => list.toggleArchiveGroup('chat-project:api'))
  expect([...loadArchivedGroups()]).toEqual(['chat-project:api'])
  // Stored again: what is stored counts, another window's too.
  full.mockRestore()
  await act(async () => list.toggleArchiveGroup('chat-project:web'))
  localStorage.clear()
  expect([...loadArchivedGroups()]).toEqual([])
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('takes what another window stored while no list was on screen', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('QuotaExceededError')
  })
  let list = {} as ReturnType<typeof useChatListArrangement>
  function Probe() {
    list = useChatListArrangement()
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => list.toggleArchiveGroup('chat-project:api'))
  await act(async () => root.unmount())
  // Nothing newer: what lasts this visit is still there.
  expect([...loadArchivedGroups()]).toEqual(['chat-project:api'])
  full.mockRestore()
  const key = CHAT_LIST_ARRANGEMENT_KEY
  const other = { archivedGroups: ['chat-project:web'] }
  localStorage.setItem(key, JSON.stringify(other))
  window.dispatchEvent(new StorageEvent('storage', { key }))
  expect([...loadArchivedGroups()]).toEqual(['chat-project:web'])
  localStorage.clear()
  vi.unstubAllGlobals()
})
