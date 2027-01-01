// @vitest-environment jsdom
import { Activity, act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  CHAT_LIST_ARRANGEMENT_KEY,
  useChatListArrangement,
} from './chat-list-arrangement'
import {
  PINNED_CONVERSATIONS_KEY,
  usePinnedConversations,
} from './pinned-conversations'

/** Two workspaces with a chat list each; the one out of sight stays mounted. */
let root: Root
let lists: Record<
  string,
  ReturnType<typeof usePinnedConversations> &
    ReturnType<typeof useChatListArrangement>
> = {}

function List({ id }: { id: string }) {
  lists[id] = { ...usePinnedConversations(), ...useChatListArrangement() }
  return null
}

let strict = false
const show = (...shown: string[]) =>
  act(async () => {
    const workspaces = ['a', 'b'].map((id) => (
      <Activity key={id} mode={shown.includes(id) ? 'visible' : 'hidden'}>
        <List id={id} />
      </Activity>
    ))
    root.render(strict ? <StrictMode>{workspaces}</StrictMode> : workspaces)
  })
const saved = () =>
  JSON.parse(window.localStorage.getItem(PINNED_CONVERSATIONS_KEY) ?? '[]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  lists = {}
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

// The development build runs every effect twice.
describe.each([false, true])('two chat lists, strict mode %s', (on) => {
  beforeEach(() => {
    strict = on
  })

  it('keep a chat pinned in the other one, and show it on return', async () => {
    await show('a')
    await act(async () => lists.a.togglePin('one'))
    await show('b')
    await act(async () => lists.b.togglePin('two'))
    await show('a')
    expect(saved()).toEqual(['two', 'one'])
    expect(lists.a.pinnedIds).toEqual(['two', 'one'])
  })

  it('keep a chat archived in the other one when the next one is', async () => {
    await show('a')
    await show('b')
    await act(async () => lists.b.archiveChat('two', true))
    await show('a')
    await act(async () => lists.a.archiveChat('one', true))
    expect(
      JSON.parse(window.localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY) ?? ''),
    ).toMatchObject({ archivedChats: ['one', 'two'] })
  })

  it('show each other’s pins at once when both are on screen', async () => {
    await show('a', 'b')
    await act(async () => lists.a.togglePin('one'))
    expect(lists.b.pinnedIds).toEqual(['one'])
    await act(async () => lists.b.togglePin('two'))
    await show('a')
    await show('a', 'b')
    await act(async () => lists.a.togglePin('three'))
    expect(saved()).toEqual(['three', 'two', 'one'])
  })

  it('keep a pin made in the moment its workspace is left', async () => {
    await show('a')
    await act(async () => {
      lists.a.togglePin('one')
      void show('b')
    })
    await act(async () => lists.b.togglePin('two'))
    await show('a')
    expect(saved()).toEqual(['two', 'one'])
  })

  it('take what another tab saved', async () => {
    await show('a')
    window.localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["other"]')
    await act(async () => {
      window.dispatchEvent(
        new StorageEvent('storage', { key: PINNED_CONVERSATIONS_KEY }),
      )
    })
    expect(lists.a.pinnedIds).toEqual(['other'])
  })
})
