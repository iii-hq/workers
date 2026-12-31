// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'
import { useHeldOrder } from './use-steady-order'

const chat = (id: string, updatedAt: number): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt,
})

let host: HTMLElement
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('ResizeObserver', undefined)
  vi.useFakeTimers()
  window.localStorage.setItem('iii-chat-grouping-chosen', '1')
  sortBy('activity')
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  window.localStorage.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const sortBy = (sort: string, grouping = 'none') =>
  window.localStorage.setItem(
    'iii-chat-list-view',
    JSON.stringify({ kinds: ['user'], sort, grouping }),
  )
const project = (id: string): ChatProject => ({
  id,
  name: id,
  color: 'teal',
  folders: [],
  created_at_ms: 0,
  updated_at_ms: 0,
})
const show = (
  conversations: Conversation[],
  activeId: string | null = null,
  props: Partial<Parameters<typeof ConversationSidebar>[0]> = {},
) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          activeId={activeId}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const titles = () =>
  [...host.querySelectorAll('[aria-label^="open "]')].map((row) =>
    row.getAttribute('aria-label')?.slice('open '.length),
  )
const row = (id: string) =>
  host.querySelector(`[aria-label="open ${id}"]`) as HTMLElement
const pointer = (type: string, on: HTMLElement, to?: HTMLElement) =>
  act(() => {
    on.dispatchEvent(
      new MouseEvent(type, { bubbles: true, relatedTarget: to ?? null }),
    )
  })
const pass = (ms: number) => act(() => vi.advanceTimersByTime(ms))

const before = [chat('a', 30), chat('b', 20), chat('c', 10)]
const after = [chat('a', 30), chat('b', 20), chat('c', 40)]

const inProject = (list: Conversation[]) =>
  list.map((c) => ({ ...c, projectId: c.id === 'c' ? 'two' : 'one' }))
const projects = { chatProjects: [project('one'), project('two')] }

describe('the order of the list while somebody picks a chat', () => {
  it('follows the activity at once when nobody is in the list', () => {
    show(before)
    show(after)
    expect(titles()).toEqual(['c', 'a', 'b'])
  })

  it('stays while the pointer is on its way, and follows when it left', () => {
    show(before)
    pointer('pointermove', row('b'))
    show(after)
    expect(titles()).toEqual(['a', 'b', 'c'])
    pass(4_000)
    pointer('pointermove', row('a'))
    pass(4_000)
    expect(titles()).toEqual(['a', 'b', 'c'])
    pointer('pointerout', row('a'), document.body)
    pass(300)
    expect(titles()).toEqual(['c', 'a', 'b'])
  })

  it('is not held for good by a pointer that lies still', () => {
    show(before)
    pointer('pointermove', row('b'))
    show(after)
    pass(5_100)
    expect(titles()).toEqual(['c', 'a', 'b'])
  })

  it('stays while the keyboard walks through it', () => {
    show(before)
    act(() => {
      row('b').dispatchEvent(
        new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }),
      )
    })
    show(after)
    expect(titles()).toEqual(['a', 'b', 'c'])
  })

  it('keeps the rows live, and lets a removed one go', () => {
    show(before)
    pointer('pointermove', row('b'))
    show([{ ...chat('a', 30), title: 'renamed' }, chat('c', 40)])
    expect(titles()).toEqual(['renamed', 'c'])
  })

  it('puts a chat that arrives below, where it stays when it is opened', () => {
    show(before)
    pointer('pointermove', row('b'))
    const more = [...before, chat('new', 50)]
    show(more)
    expect(titles()).toEqual(['a', 'b', 'c', 'new'])
    show(more, 'new')
    expect(titles()).toEqual(['a', 'b', 'c', 'new'])
    show(more, 'a')
    expect(titles()).toEqual(['a', 'b', 'c', 'new'])
  })

  it('puts one the person just made where it belongs', () => {
    show(before)
    pointer('pointermove', row('b'))
    show([...before, chat('new', 50)], 'new')
    expect(titles()).toEqual(['new', 'a', 'b', 'c'])
  })

  it('keeps the projects in place too', () => {
    sortBy('activity', 'project')
    show(inProject(before), null, projects)
    expect(titles()).toEqual(['a', 'b', 'c'])
    pointer('pointermove', row('b'))
    show(inProject(after), null, projects)
    expect(titles()).toEqual(['a', 'b', 'c'])
    pass(5_100)
    expect(titles()).toEqual(['c', 'a', 'b'])
  })

  it('puts the first pin on top at once, and leaves the projects', () => {
    sortBy('activity', 'project')
    show(inProject(before), null, projects)
    pointer('pointermove', row('b'))
    show(inProject(after), null, projects)
    act(() => row('b').querySelector<HTMLElement>('[data-row-pin]')?.click())
    expect(titles()).toEqual(['b', 'a', 'c'])
  })
})

describe('useHeldOrder', () => {
  const keyOf = (item: string) => item
  let shown: string[] = []
  function Order(props: { items: string[]; by: readonly unknown[] }) {
    shown = useHeldOrder(props.items, {
      held: true,
      by: props.by,
      keyOf,
      placed: (key) => key === 'made',
    })
    return null
  }
  const order = (items: string, by: unknown) =>
    act(() => root.render(<Order items={[...items.split(' ')]} by={[by]} />))

  it('shows another "Sort by" at once, and holds that order', () => {
    order('a b c', 'activity')
    order('c a b', 'activity')
    expect(shown).toEqual(['a', 'b', 'c'])
    order('b c a', 'title')
    expect(shown).toEqual(['b', 'c', 'a'])
    order('a b c', 'title')
    expect(shown).toEqual(['b', 'c', 'a'])
  })

  it('puts something new above all that the list has below it', () => {
    order('one two', 'activity')
    order('made two one', 'activity')
    expect(shown).toEqual(['made', 'one', 'two'])
  })
})
