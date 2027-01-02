// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { tellListFailure } from '@/lib/list-failure'
import type { SeenOrder } from '@/lib/list-order'
import { currentUndo } from '@/lib/undo-offers'
import { button, chat, click, host as kitHost } from './archive-list-kit'
import { ConversationSidebar } from './ConversationSidebar'

let root: Root
let host: HTMLElement
const onSelect = vi.fn()
const set = vi.fn(async (_id: string, archived: boolean) => ({ archived }))
const snooze = { available: true, snooze: vi.fn(), wake: vi.fn() }
const groups = {
  available: true,
  join: vi.fn(async () => ({})),
  create: vi.fn(async () => ({})),
  leave: vi.fn(),
  edit: vi.fn(async () => ({})),
  move: vi.fn(),
  ungroup: vi.fn(),
  list: vi.fn(async () => []),
}
type Props = Partial<ComponentProps<typeof ConversationSidebar>>
const five = () =>
  ['a', 'b', 'c', 'd', 'e'].map((id, i) => chat(id, { updatedAt: 9 - i }))
const render = (conversations = five(), props: Props = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          archive={{
            available: true,
            chats: [],
            below: [],
            hasMore: false,
            loading: false,
            failed: false,
            load: vi.fn(),
            set,
            bringBack: vi.fn(async () => []),
          }}
          snooze={snooze}
          groups={groups}
          activeId="a"
          onSelect={onSelect}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const row = (id: string) =>
  host.querySelector<HTMLElement>(`[data-conversation-id="${id}"]`)
const press = (id: string, keys: MouseEventInit = {}) =>
  act(async () => {
    row(id)?.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true, ...keys }),
    )
  })
const selected = () =>
  [...host.querySelectorAll<HTMLElement>('[data-selected]')]
    .map((el) => el.dataset.conversationId)
    .join('')
/** The menu of a row, opened by a right-click. */
async function menu(id: string) {
  await act(async () => {
    row(id)?.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
  })
  return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
}
const entry = (items: HTMLElement[], name: string) =>
  items.find((item) => item.textContent === name)

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  kitHost?.remove()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => {
    root.unmount()
    tellListFailure(null)
  })
  while (currentUndo()) currentUndo()?.undo()
  host.remove()
})

describe('picking several chats', () => {
  it('picks with Ctrl, a range with Shift, and opens none of them', async () => {
    await render()
    await press('c', { ctrlKey: true })
    expect(selected()).toBe('ac')
    await press('e', { shiftKey: true })
    expect(selected()).toBe('acde')
    await press('a', { ctrlKey: true })
    expect(selected()).toBe('cde')
    expect(onSelect).not.toHaveBeenCalled()
    const said = [...host.querySelectorAll('[role="status"]')]
    expect(said.map((el) => el.textContent).join()).toContain(
      '3 chats selected',
    )
    expect(row('c')?.getAttribute('aria-description')).toContain('selected')
  })

  it('ends with a plain click, which opens the chat, and with Escape', async () => {
    await render()
    await press('b', { shiftKey: true })
    await press('d')
    expect([selected(), onSelect.mock.calls]).toEqual(['', [['d']]])
    await press('b', { shiftKey: true })
    expect(selected()).toBe('ab')
    await act(async () => {
      row('b')?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
      )
    })
    expect(selected()).toBe('')
  })

  it('picks from the keyboard', async () => {
    await render()
    await act(async () => {
      row('c')?.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'Enter',
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      )
    })
    expect(selected()).toBe('abc')
    expect(onSelect).not.toHaveBeenCalled()
  })

  it('leaves sub-agents out, and chats that are gone from the list', async () => {
    const list = [...five(), chat('b-1', { parentId: 'b', status: 'working' })]
    await render(list)
    await press('b-1', { ctrlKey: true })
    expect(onSelect).toHaveBeenCalledExactlyOnceWith('b-1')
    await press('c', { shiftKey: true })
    expect(selected()).toBe('abc')
    await render(list.filter((c) => c.id !== 'b'))
    expect(selected()).toBe('ac')
  })

  it('shows one alone, until another chat is opened', async () => {
    await render(five(), { activeId: 'gone' })
    await press('c', { ctrlKey: true })
    expect(selected()).toBe('c')
    const names = (await menu('c')).map((item) => item.textContent)
    expect(names).toContain('Conversation details')
    await render(five(), { activeId: 'd' })
    expect(selected()).toBe('')
    await press('e', { ctrlKey: true })
    expect(selected()).toBe('de')
  })

  it('keeps the menu of a row that is not among them', async () => {
    await render()
    await press('b', { ctrlKey: true })
    const names = (await menu('e')).map((item) => item.textContent)
    expect(names).toContain('Conversation details')
  })
})

describe('what is done with all of them', () => {
  it('pins them in the order they had, and one Undo takes it back', async () => {
    await render()
    await press('c', { shiftKey: true })
    await click(entry(await menu('b'), 'Pin (3)'))
    const pins = () =>
      JSON.parse(localStorage.getItem('iii-chat-pinned') ?? '[]')
    expect(pins()).toEqual(['a', 'b', 'c'])
    expect(currentUndo()?.text).toBe('3 chats pinned')
    expect(selected()).toBe('')
    await press('b', { shiftKey: true })
    await click(entry(await menu('b'), 'Unpin (2)'))
    expect(pins()).toEqual(['c'])
    await act(async () => currentUndo()?.undo())
    expect(pins()).toEqual(['a', 'b', 'c'])
  })

  const dialog = () => document.querySelector('[role="alertdialog"]')
  /** a rests, b works, c waits, d rests. */
  const mixed = () => {
    const list = five()
    list[1] = chat('b', { updatedAt: 8, status: 'working' })
    list[2] = chat('c', { updatedAt: 7, needsYou: 'question' })
    return list
  }

  it('asks before any is archived, then archives all but the one at work', async () => {
    await render(mixed())
    await press('d', { shiftKey: true })
    await click(entry(await menu('a'), 'Archive (3)'))
    expect(set).not.toHaveBeenCalled()
    // Without the one at work, as the menu said.
    expect(dialog()?.textContent).toContain('Archive 3 chats?')
    expect(dialog()?.textContent).toContain('“c”')
    expect(dialog()?.textContent).not.toContain('“a”')
    await click(button('Archive', dialog() ?? document))
    expect(set.mock.calls.map(([id]) => id).sort()).toEqual(['a', 'c', 'd'])
    expect(host.textContent).toContain('Not archived: “b” still works')
    expect(currentUndo()?.text).toBe('3 chats archived')
    expect(selected()).toBe('')
  })

  it('archives none and keeps the selection when the person says no', async () => {
    await render(mixed())
    await press('d', { shiftKey: true })
    await click(entry(await menu('a'), 'Archive (3)'))
    await click(button('Cancel', dialog() ?? document))
    expect(set).not.toHaveBeenCalled()
    expect(selected()).toBe('abcd')
  })

  it('looks again at the click: one began to work, one asks by now', async () => {
    await render()
    await press('c', { shiftKey: true })
    const items = await menu('a')
    const list = mixed()
    await render(list)
    await click(entry(items, 'Archive (3)'))
    expect(set).not.toHaveBeenCalled()
    expect(dialog()?.textContent).toContain('“c”')
    await click(button('Archive', dialog() ?? document))
    expect(set.mock.calls.map(([id]) => id).sort()).toEqual(['a', 'c'])
  })

  it('brings archived chats back to the pins in their order', async () => {
    localStorage.setItem('iii-chat-pinned', JSON.stringify(['a', 'b', 'c']))
    await render()
    await press('b', { ctrlKey: true })
    await click(entry(await menu('b'), 'Archive (2)'))
    const pins = () =>
      JSON.parse(localStorage.getItem('iii-chat-pinned') ?? '[]')
    expect(pins()).toEqual(['c'])
    await act(async () => currentUndo()?.undo())
    expect(pins()).toEqual(['a', 'b', 'c'])
  })

  it('snoozes those awake and wakes those asleep', async () => {
    const list = five()
    list[1] = chat('b', { updatedAt: 8, snoozed: { at: 1 } })
    localStorage.setItem('iii-chat-groups-collapsed', '[]')
    await render(list, { activeId: 'c' })
    await press('a', { ctrlKey: true })
    const items = await menu('a')
    expect(items.map((item) => item.textContent)).toContain('Snooze (2)')
    expect(entry(items, 'Wake (1)')).toBeUndefined()
  })

  it('takes them out of their groups in one go', async () => {
    const red = { id: 'g', name: 'Red', position: 0, revision: 1 }
    const list = five().map((c) =>
      'ab'.includes(c.id) ? { ...c, chatGroup: red } : c,
    )
    await render(list)
    await press('b', { ctrlKey: true })
    await click(entry(await menu('b'), 'Remove from group (2)'))
    expect(groups.leave).toHaveBeenCalledExactlyOnceWith(
      ['a', 'b'],
      expect.any(Boolean),
    )
  })
})

describe('marking chats unread', () => {
  const chats = () => [
    chat('read', { status: 'done', updatedAt: 9 }),
    chat('unread', { status: 'done', updatedAt: 8 }),
    chat('stopped', { status: 'done', statusReason: 'stopped', updatedAt: 7 }),
    chat('works', { status: 'working', updatedAt: 6 }),
  ]

  it('is offered for a result that was read, and only there', async () => {
    const onMarkUnread = vi.fn()
    const finishedUnseen = new Set(['unread'])
    const offered: string[] = []
    for (const { id } of chats()) {
      await render(chats(), { activeId: 'read', onMarkUnread, finishedUnseen })
      const item = entry(await menu(id), 'Mark unread')
      if (item) {
        offered.push(id)
        await click(item)
      }
      await act(async () => root.unmount())
      root = createRoot(host)
    }
    expect(offered).toEqual(['read'])
    expect(onMarkUnread.mock.calls).toEqual([[['read']]])
  })

  it('counts them among several, and is absent where the engine has none', async () => {
    const onMarkUnread = vi.fn()
    const all = chats().map((c) => ({ ...c, status: 'done' as const }))
    const props = { activeId: 'read', finishedUnseen: new Set(['unread']) }
    await render(all, props)
    await press('works', { shiftKey: true })
    expect(
      (await menu('read')).some((i) => i.textContent?.includes('unread')),
    ).toBe(false)
    await act(async () => root.unmount())
    root = createRoot(host)
    await render(all, { ...props, onMarkUnread })
    await press('works', { shiftKey: true })
    const item = entry(await menu('read'), 'Mark unread (2)')
    if (!item) throw new Error('Mark unread is missing')
    await click(item)
    expect(onMarkUnread.mock.calls).toEqual([[['read', 'works']]])
    expect(selected()).toBe('')
  })
})

it('tells its order while it is there, and leaves it behind', async () => {
  const seenOrder: { current: SeenOrder } = {
    current: { read: null, last: null },
  }
  await render(five(), { seenOrder })
  expect(seenOrder.current.read?.()).toEqual(['a', 'b', 'c', 'd', 'e'])
  await render(five().slice(1), { seenOrder })
  expect(seenOrder.current.read?.()).toEqual(['b', 'c', 'd', 'e'])
  await act(async () => root.unmount())
  root = createRoot(host)
  expect(seenOrder.current).toEqual({
    read: null,
    last: ['b', 'c', 'd', 'e'],
  })
})

it('settles several and opens them again, but none that waits', async () => {
  const settle = {
    available: true,
    settle: vi.fn(),
    reopen: vi.fn(),
    isSettled: () => false,
    again: vi.fn(),
  }
  const list = five()
  list[1] = { ...list[1], needsYou: 'question' }
  list[2] = { ...list[2], status: 'working', settled: { at: 1 } }
  await render(list, { settle })
  await press('c', { shiftKey: true })
  await click(entry(await menu('a'), 'Settle (1)'))
  expect(settle.settle).toHaveBeenCalledExactlyOnceWith(
    ['a'],
    expect.objectContaining({
      order: ['a', 'b', 'c', 'd', 'e'],
      group: true,
    }),
  )
  expect(selected()).toBe('')
  await press('c', { shiftKey: true })
  await click(entry(await menu('a'), 'Reopen (1)'))
  expect(settle.reopen.mock.lastCall?.[0]).toEqual(['c'])
  await render(five())
  await press('b', { shiftKey: true })
  expect(entry(await menu('a'), 'Settle (2)')).toBeUndefined()
})

describe('deleting several', () => {
  it('hands them over together, and is not there without a way to', async () => {
    const onRemoveSeveral = vi.fn()
    await render(five(), { onRemoveSeveral })
    await press('b', { shiftKey: true })
    await act(async () => entry(await menu('b'), 'Delete (2)')?.click())
    expect(onRemoveSeveral).toHaveBeenCalledExactlyOnceWith(['a', 'b'])
    // Until the person has said yes they stay picked.
    expect(selected()).toBe('ab')
    await render(five())
    expect(entry(await menu('b'), 'Delete (2)')).toBeUndefined()
  })
})

describe('dragging down from a button of a row', () => {
  const HEIGHT = 40
  const pointer = (
    type: string,
    target: EventTarget | null | undefined,
    at: number,
    more: PointerEventInit = {},
  ) =>
    act(async () => {
      target?.dispatchEvent(
        new PointerEvent(type, {
          bubbles: true,
          cancelable: true,
          isPrimary: true,
          pointerId: 1,
          pointerType: 'mouse',
          button: 0,
          buttons: type === 'pointerup' ? 0 : 1,
          clientX: 100,
          clientY: at * HEIGHT + 20,
          ...more,
        }),
      )
    })
  /** jsdom lays nothing out: rows of one height, in a list as high as they are. */
  const layOut = () => {
    const ids = [...host.querySelectorAll('[data-conversation-id]')]
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: Element) {
        const row = ids.indexOf(this)
        return row === -1
          ? new DOMRect(0, 0, 200, ids.length * HEIGHT)
          : new DOMRect(0, row * HEIGHT, 200, HEIGHT)
      },
    )
  }
  afterEach(() => void vi.restoreAllMocks())
  const archived = () => set.mock.calls.map(([id]) => id)

  it('takes the chats in between along, and shows which', async () => {
    await render()
    layOut()
    await pointer('pointerdown', button('archive b'), 1)
    await pointer('pointermove', document, 3)
    expect(selected()).toBe('bcd')
    await pointer('pointermove', document, 2)
    expect(selected()).toBe('bc')
    expect(archived()).toEqual([])
    await pointer('pointerup', document, 2)
    expect(selected()).toBe('')
    expect(archived().sort()).toEqual(['b', 'c'])
    expect(currentUndo()?.text).toBe('2 chats archived')
  })

  it('settles them, where the rows have that button', async () => {
    const settle = {
      available: true,
      settle: vi.fn(),
      reopen: vi.fn(),
      isSettled: () => false,
      again: vi.fn(),
    }
    const list = five()
    list[1] = { ...list[1], needsYou: 'question' }
    list[2] = { ...list[2], status: 'working' }
    await render(list, { settle })
    layOut()
    expect(button('archive a')).toBeFalsy()
    await pointer('pointerdown', button('settle a'), 0)
    await pointer('pointermove', document, 3)
    // One at work settles once it is done; one that waits stays.
    expect(selected()).toBe('acd')
    await pointer('pointerup', document, 3)
    expect(settle.settle).toHaveBeenCalledExactlyOnceWith(
      ['a', 'c', 'd'],
      expect.objectContaining({ group: true }),
    )
    expect(archived()).toEqual([])
  })

  it('leaves out one that works, and one that waits for the person', async () => {
    const list = five()
    list[1] = { ...list[1], status: 'working' }
    list[2] = { ...list[2], needsYou: 'question' }
    await render(list)
    layOut()
    await pointer('pointerdown', button('archive a'), 0)
    await pointer('pointermove', document, 3)
    await pointer('pointerup', document, 3)
    expect(archived().sort()).toEqual(['a', 'd'])
  })

  it('does nothing when let go outside the list, or on Escape', async () => {
    await render()
    layOut()
    await pointer('pointerdown', button('archive a'), 0)
    await pointer('pointermove', document, 2)
    await pointer('pointermove', document, 2, { clientX: 500 })
    expect(selected()).toBe('')
    await pointer('pointerup', document, 2, { clientX: 500 })
    await pointer('pointerdown', button('archive a'), 0)
    await pointer('pointermove', document, 2)
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    })
    // Back over the button it began on: the browser makes that a click.
    await act(async () => {
      const from = button('archive a')
      const up = { bubbles: true, pointerId: 1, pointerType: 'mouse' }
      from?.dispatchEvent(new PointerEvent('pointerup', up))
      from?.dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 1 }))
    })
    expect(archived()).toEqual([])
  })

  it('leaves a plain press to the button, and a finger to scrolling', async () => {
    await render()
    layOut()
    await pointer('pointerdown', button('archive a'), 0)
    await pointer('pointerup', document, 0)
    expect(archived()).toEqual([])
    await click(button('archive a'))
    expect(archived()).toEqual(['a'])
    set.mockClear()
    await pointer('pointerdown', button('archive b'), 1, {
      pointerType: 'touch',
    })
    await pointer('pointermove', document, 3)
    await pointer('pointerup', document, 3)
    expect(archived()).toEqual([])
  })
})
