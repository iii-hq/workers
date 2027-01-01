// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import { useFinishedUnseen } from './finished-unseen'
import { useChatsOnScreen, useShownChats, useShowsChat } from './shown-chats'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
beforeEach(() => localStorage.clear())

function Panel({ chat }: { chat: string | null }) {
  useShowsChat(chat)
  return null
}
const seen: string[] = []
function Reader() {
  seen.push([...useShownChats()].sort().join(' '))
  return null
}

it('knows the chats every panel shows, one shown twice until both let go', async () => {
  const root = createRoot(document.createElement('div'))
  const draw = (left: string | null, right: string | null) =>
    act(async () =>
      root.render(
        <>
          <Panel chat={left} />
          <Panel chat={right} />
          <Reader />
        </>,
      ),
    )
  await draw('a', 'b')
  expect(seen.at(-1)).toBe('a b')
  await draw('b', 'b')
  expect(seen.at(-1)).toBe('b')
  // Behind another tab it shows none.
  await draw(null, 'b')
  expect(seen.at(-1)).toBe('b')
  await draw(null, null)
  expect(seen.at(-1)).toBe('')
  await act(async () => root.unmount())
})

/** Two panels side by side; what each one's list calls finished. */
async function twoPanels() {
  const marks: Record<string, ReadonlySet<string>> = {}
  function List({ name, chat, list }: ListProps) {
    marks[name] = useFinishedUnseen(list, useChatsOnScreen(chat))
    return null
  }
  interface ListProps {
    name: string
    chat: string | null
    list: Conversation[]
  }
  const root = createRoot(document.createElement('div'))
  const draw = (
    status: Conversation['status'],
    left: string | null,
    right: string | null,
  ) => {
    const list = [{ id: 'a', status } as Conversation]
    return act(async () =>
      root.render(
        <>
          <List name="left" chat={left} list={list} />
          <List name="right" chat={right} list={list} />
        </>,
      ),
    )
  }
  const finished = () => [marks.left.has('a'), marks.right.has('a')]
  return { draw, finished, end: () => act(async () => root.unmount()) }
}

it('marks a finished chat in both lists, and in none once one panel shows it', async () => {
  const { draw, finished, end } = await twoPanels()
  await draw('working', 'b', 'c')
  await draw('done', 'b', 'c')
  expect(finished()).toEqual([true, true])
  await draw('done', 'a', 'c')
  expect(finished()).toEqual([false, false])
  // It stays read when that panel moves on.
  await draw('done', 'b', 'c')
  expect(finished()).toEqual([false, false])
  await end()
})

it('never marks a chat that one panel watched to its end', async () => {
  const { draw, finished, end } = await twoPanels()
  await draw('working', 'a', 'c')
  await draw('done', 'a', 'c')
  await draw('done', 'b', 'c')
  expect(finished()).toEqual([false, false])
  await end()
})
