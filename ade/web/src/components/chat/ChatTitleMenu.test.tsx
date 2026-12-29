// @vitest-environment jsdom
import { act } from 'react'
import { expect, it, vi } from 'vitest'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
import { currentUndo } from '@/lib/undo-offers'
import {
  archive,
  chat,
  host,
  pin,
  render,
  select,
  settle,
  snooze,
} from './chat-title-kit'

const click = (element: Element | undefined | null, detail = 1) =>
  act(async () => {
    if (!element) throw new Error('missing control')
    element.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }))
    await vi.advanceTimersByTimeAsync(0)
  })
const title = () => host.querySelector('h2 button[aria-haspopup="menu"]')
const entries = () =>
  [...document.querySelectorAll('[role="menuitem"]')].filter(
    (item) => !item.closest('[data-closed]'),
  )
const item = (name: string) =>
  entries().find((entry) => entry.textContent?.startsWith(name))

it('keeps renaming in the title menu with the list a screen away', async () => {
  await render()
  expect(host.querySelector('[data-list-notice]')).toBeNull()
  expect(title()?.textContent).toBe('Parser')
  await click(title(), 0)
  expect(entries().map((entry) => entry.textContent)).toEqual([
    'Conversation details',
    'Pin',
    'Snooze',
    'Settle',
    'Archive',
  ])
  await click(item('Conversation details'))
  expect(
    document.querySelector<HTMLInputElement>('[name="conversation-title"]')
      ?.value,
  ).toBe('Parser')
})

it('uses the engine pins and offers Undo above the composer', async () => {
  const ids = ['Parser']
  await render(chat('Parser'), {
    pinning: { available: true, ids, now: () => ids, set: pin },
  })
  await click(title(), 0)
  expect(item('Settle')?.textContent).toBe('SettleUnpin it first')
  expect(item('Settle')?.getAttribute('aria-disabled')).toBe('true')
  await click(item('Unpin'))
  expect(pin).toHaveBeenCalledExactlyOnceWith('Parser', null)
  expect(host.querySelector('[data-notice-away]')?.textContent).toContain(
    'Chat unpinned',
  )
  await click(host.querySelector('[data-undo-notice] button'))
  expect(pin).toHaveBeenLastCalledWith('Parser', { above: undefined })
})

it('offers the row’s times and goes on to the next chat', async () => {
  await render()
  await click(title(), 0)
  await click(item('Snooze'))
  await act(async () => void (await vi.advanceTimersByTimeAsync(500)))
  expect(item('Custom…')).toBeDefined()
  await click(item('In 1 hour'), 0)
  expect(snooze).toHaveBeenCalledExactlyOnceWith('Parser', {
    until: expect.any(Number),
  })
  expect(currentUndo()?.focus).toBe(true)
  expect(select).toHaveBeenCalledWith('Next')
})

it('offers Wake in place of Snooze while the chat sleeps', async () => {
  await render(chat('Parser', { snoozed: { at: 1 } }))
  await click(title(), 0)
  expect(item('Snooze')).toBeUndefined()
  await click(item('Wake'))
  expect(snooze).toHaveBeenCalledExactlyOnceWith('Parser', null)
})

it.each([
  ['Settle', {}, true],
  ['Reopen', { settled: { at: 1 } }, false],
  ['Keep open', { settled: { at: 1 }, status: 'working' }, false],
] as const)('offers %s for the open chat', async (label, extra, to) => {
  await render(chat('Parser', extra))
  await click(title(), 0)
  await click(item(label))
  expect(settle).toHaveBeenCalledExactlyOnceWith('Parser', to)
})

it('honours work and approvals below the open chat before archiving', async () => {
  const main = chat('Parser')
  const conversations = [
    main,
    chat('Helper', { parentId: main.id, status: 'working' }),
  ]
  await render(main, { conversations })
  await click(title(), 0)
  expect(item('Archive')?.textContent).toBe('ArchiveStill working')
  expect(item('Archive')?.getAttribute('aria-disabled')).toBe('true')
  await render(main, {
    conversations,
    backend: {
      id: 'mock',
      listNeedsYou: async () => new Map([['Helper', 'approval']]),
    },
  })
  expect(item('Snooze')?.textContent).toBe('SnoozeNeeds your approval first')
  await click(item('Archive'))
  expect(archive).not.toHaveBeenCalled()
  const confirm = document.querySelector('[role="alertdialog"]')
  expect(confirm?.textContent).toContain('“Parser” asks')
  await click(
    [...(confirm?.querySelectorAll('button') ?? [])].find(
      (button) => button.textContent === 'Archive',
    ),
  )
  expect(archive).toHaveBeenCalledExactlyOnceWith('Parser', true)
})

it('takes a chat out of the engine archive', async () => {
  const active = chat('Parser')
  await render(active, {
    conversations: [],
    archivedConversations: {
      available: true,
      chats: [active],
      below: [],
      set: archive,
    },
  })
  await click(title(), 0)
  expect(entries().map((entry) => entry.textContent)).toEqual([
    'Conversation details',
    'Unarchive',
  ])
  await click(item('Unarchive'))
  expect(archive).toHaveBeenCalledExactlyOnceWith('Parser', false)
})

it('takes a locally filed chat out only in this browser', async () => {
  localStorage.setItem(
    CHAT_LIST_ARRANGEMENT_KEY,
    JSON.stringify({ archivedChats: ['Parser'] }),
  )
  await render()
  await click(title(), 0)
  expect(item('Pin')).toBeUndefined()
  expect(item('Settle')).toBeUndefined()
  expect(item('Snooze')).toBeUndefined()
  await click(item('Unarchive'))
  expect(archive).not.toHaveBeenCalled()
  expect(localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY)).not.toContain(
    'Parser',
  )
})

it('omits unsupported actions and still pins in the browser', async () => {
  await render(chat('Parser'), {
    pinning: undefined,
    snoozing: undefined,
    settling: undefined,
  })
  await click(title(), 0)
  expect(entries().map((entry) => entry.textContent)).toEqual([
    'Conversation details',
    'Pin',
    'Archive',
  ])
  await click(item('Pin'))
  expect(currentUndo()?.text).toBe('Chat pinned')
  expect(pin).not.toHaveBeenCalled()
})

it.each([
  { draft: true },
  { sessionMetadata: { side_chat_of: 'main', side_chat_keep: true } },
  { sessionMetadata: { read_only: true } },
])('keeps main-chat actions off %j', async (extra) => {
  await render(chat('Parser', extra))
  expect(title()).toBeNull()
})

it('opens the menu on a single mouse click', async () => {
  await render()
  await click(title())
  await act(async () => void (await vi.advanceTimersByTimeAsync(500)))
  expect(item('Conversation details')).toBeDefined()
})

it('opens the name directly on a double click without flashing the menu', async () => {
  await render()
  const button = title()
  await click(button)
  await act(async () => void (await vi.advanceTimersByTimeAsync(150)))
  expect(entries()).toHaveLength(0)
  await click(button, 2)
  await act(async () => {
    button?.dispatchEvent(
      new MouseEvent('dblclick', { bubbles: true, detail: 2 }),
    )
    await vi.advanceTimersByTimeAsync(500)
  })
  expect(entries()).toHaveLength(0)
  expect(document.querySelector('[name="conversation-title"]')).not.toBeNull()
})

it('still opens details directly from a sub-agent’s title', async () => {
  await render(chat('Helper', { parentId: 'Next' }))
  expect(title()).toBeNull()
  await click(host.querySelector('h2 button'))
  expect(
    document.querySelector<HTMLInputElement>('[name="conversation-title"]')
      ?.value,
  ).toBe('Helper')
})

it('acts on the chat whose title was pressed in each pane', async () => {
  await render(chat('Parser'), {}, 'Next')
  const [left, right] = host.querySelectorAll('h2 button[aria-haspopup="menu"]')
  await click(right, 0)
  await click(item('Pin'))
  expect(pin).toHaveBeenCalledExactlyOnceWith('Next', {})
  await click(left, 0)
  await click(item('Archive'))
  expect(archive).toHaveBeenCalledExactlyOnceWith('Parser', true)
})
