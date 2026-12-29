// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { useChatListArrangement } from './chat-list-arrangement'
import { usePinnedConversations } from './pinned-conversations'

afterEach(() => vi.unstubAllGlobals())

// Prevents: a chat pinned or archived from its header that the list next to it
// neither shows nor keeps: the list saved its own older copy over it.
it('shows a pin and an archived chat in every reader at once', () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  type Reader = ReturnType<typeof usePinnedConversations> &
    ReturnType<typeof useChatListArrangement>
  const readers: Reader[] = []
  function Reads({ at }: { at: number }) {
    readers[at] = { ...usePinnedConversations(), ...useChatListArrangement() }
    return null
  }
  const root = createRoot(document.createElement('div'))
  act(() =>
    root.render(
      <>
        <Reads at={0} />
        <Reads at={1} />
      </>,
    ),
  )
  act(() => {
    readers[0].togglePin('a')
    readers[0].toggleArchiveChat('b')
  })
  act(() => readers[1].togglePin('c'))
  expect(readers.map((r) => r.pinnedIds)).toEqual([
    ['c', 'a'],
    ['c', 'a'],
  ])
  expect(readers[1].archivedChats.has('b')).toBe(true)
  act(() => root.unmount())
})
