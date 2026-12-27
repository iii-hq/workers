// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
import {
  archive,
  button,
  chat,
  click,
  header,
  host,
  menuEntry,
  onArchiving,
  render,
  row,
} from './archive-list-kit'

describe('the Archived section', () => {
  it('holds the engine’s archive, the last one first, and then what was filed here', async () => {
    localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify({ archivedChats: ['filed', 'both'] }),
    )
    render([chat('open'), chat('filed')], {
      ...archive,
      chats: [chat('newest'), chat('both'), chat('older')],
    })
    expect(header()?.textContent).toBe('Archived4')
    expect(row('newest')).toBeNull()
    await click(header())
    const shown = [...host.querySelectorAll('[data-conversation-id]')].map(
      (r) => r.getAttribute('data-conversation-id'),
    )
    expect(shown).toEqual(['open', 'newest', 'both', 'older', 'filed'])
  })

  it('counts what was read, and reads on when asked', async () => {
    const load = vi.fn()
    render([chat('open')], {
      ...archive,
      chats: [chat('a')],
      hasMore: true,
      load,
    })
    expect(header()?.textContent).toBe('Archived1+')
    await click(header())
    await click(button('Show more archived chats'))
    expect(load).toHaveBeenCalledOnce()
  })

  it('says that it could not be read, and tries again', async () => {
    const load = vi.fn()
    render([chat('open')], { ...archive, failed: true, load })
    expect(header()?.textContent).toBe('Archived')
    await click(header())
    await click(button('Archived chats could not be read. Try again'))
    expect(load).toHaveBeenCalledOnce()
    expect(row('open')).not.toBeNull()
  })

  it('keeps the keyboard at its end once the last page is in', async () => {
    const open = [chat('open')]
    render(open, { ...archive, chats: [chat('a')], hasMore: true })
    await click(header())
    button('Show more archived chats')?.focus()
    await click(button('Show more archived chats'))
    render(open, { ...archive, chats: [chat('a'), chat('b')], hasMore: false })
    expect(document.activeElement?.textContent).toBe('No more archived chats')
  })

  it('shows a sub-agent under its chat, and says folded that it asks', async () => {
    render([chat('open')], {
      ...archive,
      chats: [chat('a')],
      below: [chat('helper', { parentId: 'a', needsYou: 'question' })],
    })
    expect(header()?.textContent).toContain('1 waits for you')
    expect(row('helper')).toBeNull()
    await click(header())
    expect(row('a')).not.toBeNull()
    expect(row('helper')).not.toBeNull()
  })

  it('does not say so of a side chat that has no row there', () => {
    render([chat('open')], {
      ...archive,
      chats: [chat('a')],
      below: [
        chat('side', {
          needsYou: 'question',
          sessionMetadata: { side_chat_of: 'not held' },
        }),
      ],
    })
    expect(header()?.textContent).toBe('Archived1')
  })

  it('says folded that a chat in it waits for the person', () => {
    render([chat('open')], {
      ...archive,
      chats: [chat('a', { needsYou: 'approval' }), chat('b')],
    })
    expect(header()?.textContent).toContain('1 waits for you')
  })
})

describe('a chat on its way into the archive', () => {
  const order = ['c', 'b', 'a']
  const three = (extra = {}) =>
    render([
      chat('a', { updatedAt: 1 }),
      chat('b', { updatedAt: 2, ...extra }),
      chat('c', { updatedAt: 3 }),
    ])

  it('is told with the list as it stood, and whether it got there', async () => {
    three()
    await click(await menuEntry('b'))
    expect(onArchiving).toHaveBeenCalledExactlyOnceWith(
      'b',
      expect.any(Promise),
      order,
    )
    const isThere = await onArchiving.mock.calls[0][1]
    expect(isThere()).toBe(true)
  })

  it('is told only once the person said yes to one that waits', async () => {
    three({ needsYou: 'question' })
    await click(await menuEntry('b'))
    expect(onArchiving).not.toHaveBeenCalled()
    await click(
      button(
        'Archive',
        document.querySelector('[role="alertdialog"]') ?? document,
      ),
    )
    expect(onArchiving).toHaveBeenCalledOnce()
    expect(onArchiving.mock.calls[0][2]).toEqual(order)
  })
})

describe('an archived chat', () => {
  it('can be found in a list that is not grouped', async () => {
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ grouping: 'none' }),
    )
    render([chat('open')], { ...archive, chats: [chat('away')] })
    expect(header()?.textContent).toBe('Archived1')
    await click(header())
    expect(row('away')).not.toBeNull()
  })

  it('says that words wait in it unsent', async () => {
    render([chat('open')], {
      ...archive,
      chats: [chat('away', { draftText: 'and then rename it' })],
    })
    await click(header())
    expect(row('away')?.getAttribute('aria-description')).toContain(
      'not sent: and then rename it',
    )
  })
})

describe('archiving from the list', () => {
  it('is not offered while the chat or its sub-agent works', async () => {
    render([
      chat('main'),
      chat('helper', { parentId: 'main', status: 'working' }),
    ])
    expect(button('archive main')).toBeUndefined()
    const entry = await menuEntry('main')
    expect(entry?.textContent).toBe('ArchiveStill working')
    expect(entry?.getAttribute('aria-disabled')).toBe('true')
  })

  it('counts work in its side chat, which has no row of its own', () => {
    const sessionMetadata = { side_chat_of: 'main' }
    render([chat('main'), chat('side', { status: 'working', sessionMetadata })])
    expect(row('side')).toBeNull()
    expect(button('archive main')).toBeUndefined()
  })

  it('does not guess before the engine has said what it can do', async () => {
    const asks = chat('asks', { status: 'working', needsYou: 'approval' })
    render([chat('works', { status: 'working' }), asks], {
      ...archive,
      available: undefined,
    })
    expect(button('archive works')).toBeUndefined()
    await click(button('archive asks'))
    expect(archive.set).not.toHaveBeenCalled()
    expect(document.querySelector('[role="alertdialog"]')).not.toBeNull()
  })

  it('asks first when the chat waits for the person', async () => {
    render([chat('main', { status: 'working', needsYou: 'approval' })])
    await click(button('archive main'))
    expect(archive.set).not.toHaveBeenCalled()
    const dialog = document.querySelector('[role="alertdialog"]')
    expect(dialog?.textContent).toContain('“main” asks for an answer')
    await click(button('Archive', dialog as Element))
    expect(archive.set).toHaveBeenCalledExactlyOnceWith('main', true)
  })

  it('says that a sub-agent on its own goes with its main chat', async () => {
    render([chat('alone', { parentId: 'further down' })])
    expect(button('archive alone')).toBeUndefined()
    const entry = await menuEntry('alone')
    expect(entry?.textContent).toBe('ArchiveGoes with its main chat')
  })

  it('lets one out again that this browser filed by itself', async () => {
    localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify({ archivedChats: ['alone'] }),
    )
    render([chat('alone', { parentId: 'further down' })])
    await click(header())
    await click(await menuEntry('alone', 'Unarchive'))
    expect(header()).toBeUndefined()
    expect(row('alone')).not.toBeNull()
    // The engine never had it, and would refuse.
    expect(archive.set).not.toHaveBeenCalled()
  })

  it('works as before where the engine keeps no archive', async () => {
    const set = vi.fn(async () => null)
    render([chat('main', { status: 'working' })], {
      ...archive,
      available: false,
      set,
    })
    await click(button('archive main'))
    expect(header()?.textContent).toBe('Archived1')
    expect(localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY)).toContain('main')
  })
})
