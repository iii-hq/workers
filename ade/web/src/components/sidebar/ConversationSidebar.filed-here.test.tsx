// @vitest-environment jsdom
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
import type { Conversation } from '@/types/chat'
import {
  archive,
  button,
  chat,
  click,
  closeList,
  header,
  host,
  menuEntry,
  render,
  row,
} from './archive-list-kit'

describe('chats archived only in this browser', () => {
  /** An engine that keeps what it is told, and a list that follows it. */
  function engine(chats: Conversation[], archivedThere: string[] = []) {
    const there = new Map(archivedThere.map((id) => [id, 1]))
    const calls: string[] = []
    const refuses = new Set<string>()
    const show = () =>
      render(
        chats.filter((c) => !there.has(c.id)),
        {
          ...archive,
          chats: chats
            .filter((c) => there.has(c.id))
            .map((c) => ({ ...c, sessionMetadata: { archived_at: 1 } })),
          set,
          bringBack,
        },
      )
    /** Set, a call waits until the test lets it go. */
    const gate = {
      closed: false,
      open: [] as (() => void)[],
      answer: undefined as boolean | undefined,
    }
    const set = async (id: string, archived: boolean) => {
      calls.push(`${archived ? 'archive' : 'unarchive'} ${id}`)
      if (gate.closed)
        await new Promise<void>((resolve) => gate.open.push(resolve))
      if (gate.answer !== undefined) return { archived: gate.answer }
      if (refuses.has(calls.at(-1) as string))
        return { archived: !archived, error: new Error('offline') }
      if (archived) there.set(id, 1)
      else there.delete(id)
      show()
      return { archived }
    }
    const bringBack = async (ids: readonly string[]) => {
      const still: string[] = []
      for (const id of ids) if ((await set(id, false)).archived) still.push(id)
      return still
    }
    return { calls, gate, refuses, show, there }
  }
  const file = (...ids: string[]) =>
    localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify({ archivedChats: ids }),
    )
  const filed = () =>
    JSON.parse(localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY) ?? '{}')
      .archivedChats
  const line = () =>
    [...host.querySelectorAll('p')].find((p) =>
      p.textContent?.includes('only in this browser'),
    )?.textContent
  const everywhere = async () => {
    await click(button('Archive everywhere'))
    const dialog = document.querySelector('[role="alertdialog"]')
    if (!dialog) throw new Error('nothing was asked')
    return dialog
  }
  const settle = () =>
    act(async () => new Promise((resolve) => setTimeout(resolve, 10)))

  it('counts what is there, once, and moves nothing by itself', async () => {
    file('a', 'gone', 'b', 'there', 'child')
    const { calls, show } = engine(
      [
        chat('open'),
        chat('a'),
        chat('b'),
        chat('there'),
        chat('child', { parentId: 'further down' }),
      ],
      ['there'],
    )
    show()
    await click(header())
    expect(line()).toBe('2 chats are archived only in this browser.')
    expect(
      host.querySelectorAll('[data-conversation-id="there"]'),
    ).toHaveLength(1)
    // The engine has that one: its entry here is done with.
    expect(filed()).toEqual(['a', 'gone', 'b', 'child'])
    expect(calls).toEqual([])
  })

  it('asks, then archives them one after the other, and undo takes it back', async () => {
    file('a', 'busy', 'b')
    const { calls, show, there } = engine([
      chat('open'),
      chat('a'),
      chat('b'),
      chat('busy', { status: 'working' }),
    ])
    show()
    await click(header())
    const dialog = await everywhere()
    expect(calls).toEqual([])
    expect(dialog.textContent).toContain('Archive 2 chats everywhere?')
    expect(dialog.textContent).toContain('They leave the chat list on all')
    expect(dialog.textContent).toContain('1 chat works or waits for you')
    await click(button('Archive 2 chats', dialog))
    await settle()
    expect(calls).toEqual(['archive a', 'archive b'])
    expect(filed()).toEqual(['busy'])
    expect(line()).toBe('1 chat is archived only in this browser.')
    await click(button('Undo'))
    await settle()
    expect([...there.keys()]).toEqual([])
    expect(filed()).toEqual(['a', 'b', 'busy'])
    expect(line()).toBe('3 chats are archived only in this browser.')
  })

  it('leaves one here that began to work while the others went', async () => {
    file('a', 'b')
    const b = chat('b')
    const { calls, show } = engine([chat('open'), chat('a'), b])
    show()
    await click(header())
    const dialog = await everywhere()
    // Seen with the redraw that follows the first one's call.
    b.status = 'working'
    await click(button('Archive 2 chats', dialog))
    await settle()
    expect(calls).toEqual(['archive a'])
    expect(filed()).toEqual(['b'])
  })

  it('leaves alone what the person takes out while the others go', async () => {
    file('a', 'b')
    const { calls, gate, show } = engine([chat('open'), chat('a'), chat('b')])
    show()
    await click(header())
    gate.closed = true
    await click(button('Archive 2 chats', await everywhere()))
    await click(await menuEntry('b', 'Unarchive'))
    gate.closed = false
    gate.open.shift()?.()
    await settle()
    expect(calls).toEqual(['archive a'])
    expect(filed()).toEqual([])
  })

  it('takes the one out whose own call is on its way', async () => {
    file('a')
    const { gate, show, there } = engine([chat('open'), chat('a')])
    show()
    await click(header())
    gate.closed = true
    await click(button('Archive 1 chat', await everywhere()))
    // The store shows it archived at the click, and answers once for both.
    there.set('a', 1)
    show()
    await click(await menuEntry('a', 'Unarchive'))
    there.delete('a')
    gate.answer = false
    for (const go of gate.open) go()
    await settle()
    expect(filed()).toEqual([])
    expect(host.querySelector('[role="alert"]')).toBeNull()
  })

  it('stops when the list is closed, and leaves the rest here', async () => {
    file('a', 'b')
    const { calls, gate, show } = engine([chat('open'), chat('a'), chat('b')])
    show()
    await click(header())
    gate.closed = true
    await click(button('Archive 2 chats', await everywhere()))
    closeList()
    show()
    gate.open.shift()?.()
    await settle()
    expect(calls).toEqual(['archive a'])
    expect(filed()).toEqual(['b'])
  })

  it('does not file one again that is taken out during the undo', async () => {
    file('a', 'b')
    const { gate, show } = engine([chat('open'), chat('a'), chat('b')])
    show()
    await click(header())
    await click(button('Archive 2 chats', await everywhere()))
    await settle()
    gate.closed = true
    await click(button('Undo'))
    gate.open.shift()?.()
    await settle()
    await click(await menuEntry('a', 'Unarchive'))
    gate.closed = false
    gate.open.shift()?.()
    await settle()
    expect(filed()).toEqual(['b'])
  })

  it('files them again though the list is drawn anew during the undo', async () => {
    file('a', 'b')
    const { gate, show, there } = engine([chat('open'), chat('a'), chat('b')])
    show()
    await click(header())
    await click(button('Archive 2 chats', await everywhere()))
    await settle()
    gate.closed = true
    await click(button('Undo'))
    closeList()
    show()
    gate.closed = false
    gate.open.shift()?.()
    await settle()
    expect([...there.keys()]).toEqual([])
    expect(filed()).toEqual(['a', 'b'])
  })

  it('leaves an entry that an undo in another tab files again', async () => {
    const { show } = engine([chat('open'), chat('a')], ['a'])
    show()
    // The engine has not let go of it yet.
    await act(async () => {
      file('a')
      const newValue = localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY)
      const key = CHAT_LIST_ARRANGEMENT_KEY
      window.dispatchEvent(new StorageEvent('storage', { key, newValue }))
    })
    expect(filed()).toEqual(['a'])
  })

  it('leaves here what the engine refuses, and says how many', async () => {
    file('a', 'b')
    const { refuses, show } = engine([chat('open'), chat('a'), chat('b')])
    refuses.add('archive a')
    show()
    await click(header())
    await click(button('Archive 2 chats', await everywhere()))
    await settle()
    expect(filed()).toEqual(['a'])
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      '1 chat could not be archived everywhere, and is still archived in this browser: offline',
    )
  })

  it('says how many an undo could not bring back, and keeps them archived', async () => {
    file('a', 'b')
    const { refuses, show, there } = engine([
      chat('open'),
      chat('a'),
      chat('b'),
    ])
    refuses.add('unarchive b')
    show()
    await click(header())
    await click(button('Archive 2 chats', await everywhere()))
    await settle()
    await click(button('Undo'))
    await settle()
    expect([...there.keys()]).toEqual(['b'])
    expect(filed()).toEqual(['a'])
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      '1 chat could not be brought back, and is still archived everywhere.',
    )
  })

  it('can be put away, and stays away', async () => {
    file('a')
    const { calls, show } = engine([chat('open'), chat('a')])
    show()
    await click(header())
    button('Not now')?.focus()
    await click(button('Not now'))
    expect(line()).toBeUndefined()
    expect(document.activeElement).toBe(header())
    closeList()
    show()
    if (!row('a')) await click(header())
    expect(row('a')).not.toBeNull()
    expect(line()).toBeUndefined()
    expect([calls, filed()]).toEqual([[], ['a']])
  })
})
