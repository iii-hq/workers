// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { SavedMessage } from '@/lib/saved-copy/chat'
import { memoryIndexedDb } from '@/lib/saved-copy/memory-idb'
import { setSavedCopyOn } from '@/lib/saved-copy/setting'
import { openSavedCopy, type SavedCopy } from '@/lib/saved-copy/store'
import type { Conversation, Message } from '@/types/chat'

const current = vi.hoisted(() => ({
  copy: null as unknown,
  doubted: false,
  tell: () => {},
}))
vi.mock('@/lib/saved-copy/current', () => ({
  writeSavedCopy: async (
    write: (copy: SavedCopy, current: () => boolean) => Promise<boolean>,
  ) =>
    current.copy
      ? write(current.copy as SavedCopy, () => !current.doubted)
      : false,
  isSavedCopyInDoubt: () => current.doubted,
  onSavedCopyInDoubt: (tell: () => void) => {
    current.tell = tell
    return () => {}
  },
}))

import { useSavedChats } from './use-saved-chats'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

type Props = Parameters<typeof useSavedChats>[0]

const said = (content: string): Message[] => [
  { id: `m-${content}`, role: 'user', content, createdAt: 1 } as Message,
]
const chat = (id: string, extra: Partial<Conversation> = {}) =>
  ({
    id,
    title: id,
    status: 'idle',
    hydrated: true,
    messages: said(`hello from ${id}`),
    createdAt: 1,
    updatedAt: 2,
    ...extra,
  }) as unknown as Conversation

let copy: SavedCopy
let root: Root
let shown: SavedCopy | null
function Probe(props: Props) {
  shown = useSavedChats(props)
  return null
}
const show = (props: Partial<Props>) =>
  act(async () =>
    root.render(
      <Probe
        copy={copy}
        listed
        connectionState="connected"
        conversations={[]}
        {...props}
      />,
    ),
  )
/** Longer than the pause between two saves. */
const later = () => act(async () => vi.advanceTimersByTimeAsync(2_500))
const text = async (id: string) =>
  (await copy.readChat<SavedMessage>(id))?.value.map((each) => each.text)

beforeEach(async () => {
  vi.useFakeTimers()
  await setSavedCopyOn(true)
  copy = openSavedCopy('garden', memoryIndexedDb().factory)
  await copy.writeList(
    ['a', 'working', 'loading', 'draft', 'idle', 'call'].map((session_id) => ({
      session_id,
    })),
    Date.now(),
  )
  current.copy = copy
  current.doubted = false
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
})

describe('saving the chats on screen', () => {
  it('writes a confirmed open chat beyond row 200, but never a deleted one', async () => {
    await copy.writeList(
      Array.from({ length: 200 }, (_, n) => ({ session_id: String(n) })),
      Date.now(),
    )
    const directory = new Set(['older'])
    await show({
      directory,
      conversations: [chat('older'), chat('unconfirmed')],
    })
    await later()
    expect(await text('older')).toEqual(['hello from older'])
    expect(await text('unconfirmed')).toBeUndefined()
    await copy.deleteChats(['older'], Date.now())
    await show({
      directory,
      conversations: [chat('older', { messages: said('late') })],
    })
    await later()
    expect(await text('older')).toBeUndefined()
  })

  it('saves unchanged messages when a pinned chat returns from the archive', async () => {
    const pinned = chat('a')
    await show({ conversations: [pinned] })
    await later()
    expect(await text('a')).toEqual(['hello from a'])
    const evicted = new Set(['a'])
    await copy.writeList([], Date.now(), evicted)
    await show({ conversations: [], evicted })
    expect(await text('a')).toBeUndefined()
    await copy.writeList([{ session_id: 'a' }], Date.now())
    await show({ conversations: [pinned], evicted })
    await later()
    expect(await text('a')).toEqual(['hello from a'])
  })

  it('keeps the end of a chat, and what is said after that', async () => {
    await show({ conversations: [chat('a')] })
    await later()
    expect(await text('a')).toEqual(['hello from a'])

    await show({ conversations: [chat('a', { messages: said('more') })] })
    await later()
    expect(await text('a')).toEqual(['more'])
  })

  it('waits until the agent is done, the chat is loaded and the list is there', async () => {
    const messages = said('hello')
    await show({
      conversations: [
        chat('working', { status: 'working' }),
        chat('loading', { hydrated: false }),
        chat('draft', { draft: true }),
        chat('idle', { messages }),
      ],
      listed: false,
    })
    await later()
    expect(await text('idle')).toBeUndefined()

    await show({
      conversations: [
        chat('working', { status: 'working' }),
        chat('loading', { hydrated: false }),
        chat('draft', { draft: true }),
        chat('idle', { messages }),
      ],
    })
    await later()
    expect(await text('idle')).toEqual(['hello'])
    for (const id of ['working', 'loading', 'draft'])
      expect(await text(id)).toBeUndefined()
  })

  it('saves nothing while it is off, and tries again when a save was refused', async () => {
    await setSavedCopyOn(false)
    const conversations = [chat('a')]
    await show({ conversations })
    await later()
    expect(await text('a')).toBeUndefined()

    current.copy = null
    await act(async () => setSavedCopyOn(true))
    await later()
    current.copy = copy
    await show({ conversations: [...conversations] })
    await later()
    expect(await text('a')).toEqual(['hello from a'])
  })

  it('asks less and less often for a chat that is refused', async () => {
    const writeChat = vi.fn(async () => false)
    current.copy = { ...copy, writeChat }
    const messages = said('hello')
    const conversations = (n: number) => [
      chat('a', { messages }),
      // Another chat changes all the time.
      chat('working', { status: 'working', updatedAt: n }),
    ]
    for (let n = 0; n < 60; n++) {
      await show({ conversations: conversations(n) })
      await later()
    }
    expect(writeChat.mock.calls.length).toBeGreaterThan(3)
    expect(writeChat.mock.calls.length).toBeLessThan(8)
    // New words don't wait for the end of the pause.
    writeChat.mockClear()
    await show({ conversations: [chat('a', { messages: said('more') })] })
    await later()
    expect(writeChat).toHaveBeenCalledOnce()
  })

  it('takes back a message that turned out not to be sent', async () => {
    await show({ conversations: [chat('a')] })
    await later()
    await show({ conversations: [chat('a', { messages: [] })] })
    await later()
    expect(await text('a')).toBeUndefined()
  })

  it('writes nothing any more once the answer is taken back', async () => {
    await show({ conversations: [chat('a')] })
    await show({ conversations: [chat('a')], listed: false })
    await later()
    expect(await text('a')).toBeUndefined()
  })
})

describe('showing the ends from the last visit', () => {
  it('stops as soon as it is unsure whose chats they are', async () => {
    await show({})
    expect(shown).toBe(copy)
    await act(async () => {
      current.doubted = true
      current.tell()
    })
    expect(shown).toBeNull()
  })

  it('stops for good when the connection ends after the list was there', async () => {
    await show({ listed: false, connectionState: 'connecting' })
    expect(shown).toBe(copy)
    await show({ listed: true })
    expect(shown).toBe(copy)
    await show({ connectionState: 'disconnected' })
    expect(shown).toBeNull()
    await show({})
    expect(shown).toBeNull()
  })

  it('shows nothing when it is off or somebody else has the address', async () => {
    await show({ copy: null })
    expect(shown).toBeNull()
    await show({})
    expect(shown).toBe(copy)
    await act(async () => setSavedCopyOn(false))
    expect(shown).toBeNull()
  })
})
