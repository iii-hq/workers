// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { withNeedsYou } from '@/hooks/use-needs-you'
import {
  waitingCopies,
  withObserverWaiting,
} from '@/hooks/use-observer-waiting'
import { PINNED_CONVERSATIONS_KEY } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'

const drawn = vi.hoisted(() => [] as string[])
vi.mock('./thread-row/SidebarThreadRow', async (original) => {
  const real = await original<typeof import('./thread-row/SidebarThreadRow')>()
  return {
    SidebarThreadRow: (props: Parameters<typeof real.SidebarThreadRow>[0]) => {
      drawn.push(props.thread.id)
      return real.SidebarThreadRow(props)
    },
  }
})

import { ConversationSidebar } from './ConversationSidebar'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  workingDir: `/work/${id}`,
  ...extra,
})

let root: Root
let host: HTMLElement

/** The list as its panel draws it: every handler is new each time. */
const render = (
  conversations: Conversation[],
  onSelect: (id: string) => void = () => {},
) => {
  drawn.length = 0
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          activeId={null}
          onSelect={(id) => onSelect(id)}
          onRename={() => {}}
          onRemove={() => {}}
          onSaveDetails={async () => {}}
          onDiscardDraft={() => {}}
          onDropFiles={() => {}}
        />
      </TooltipProvider>,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const chats = [
  chat('streaming', { status: 'working' }),
  chat('helper', { parentId: 'streaming', status: 'working' }),
  ...Array.from({ length: 20 }, (_, i) => chat(`chat-${i}`)),
]

it('draws only the row of the chat that changed', () => {
  render(chats)
  expect(drawn).toHaveLength(22)
  // What a streaming reply does: the chat is new, the others are the same.
  const [streaming, ...others] = chats
  render([{ ...streaming, updatedAt: 2 }, ...others])
  expect(drawn).toEqual(['streaming'])
  // Its sub-agent asks for approval: that row, and the count on its parent.
  render([
    { ...streaming, updatedAt: 2 },
    { ...others[0], needsYou: 'approval' },
    ...others.slice(1),
  ])
  expect(new Set(drawn)).toEqual(new Set(['streaming', 'helper']))
})

it('leaves the rows alone that wait on the reader or an observer', () => {
  const needs = new Map([['chat-1', 'approval' as const]])
  const waiting = new Map([['chat-2', { observers: 1, labels: ['the build'] }]])
  const copies = waitingCopies()
  const joined = (list: Conversation[]) =>
    withNeedsYou(withObserverWaiting(list, waiting, copies), needs)
  render(joined(chats))
  const [streaming, ...others] = chats
  render(joined([{ ...streaming, updatedAt: 2 }, ...others]))
  expect(drawn).toEqual(['streaming'])
})

it('runs the newest handler, though the row was not drawn again', () => {
  const [before, after] = [vi.fn(), vi.fn()]
  render(chats, before)
  render(chats, after)
  expect(drawn).toEqual([])
  const row = host.querySelector('[aria-label="open chat-3"]') as HTMLElement
  act(() => row.click())
  expect(before).not.toHaveBeenCalled()
  expect(after).toHaveBeenCalledExactlyOnceWith('chat-3')
})

it('saves where a pinned chat was dropped, on the row it left behind', async () => {
  // The rows part while it is dragged, so it is let go over its own row.
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["chat-1","chat-2"]')
  render(chats)
  const send = (type: string, id: string) =>
    act(async () => {
      const event = new Event(type, { bubbles: true, cancelable: true })
      Object.assign(event, { dataTransfer: { types: [], setData: () => {} } })
      host.querySelector(`[aria-label="open ${id}"]`)?.dispatchEvent(event)
      await new Promise((resolve) => setTimeout(resolve, 30))
      return event.defaultPrevented
    })
  const pins = () =>
    [...host.querySelectorAll('[data-pinned]')].map((row) =>
      row.getAttribute('data-conversation-id'),
    )
  await send('dragstart', 'chat-1')
  await send('dragenter', 'chat-2')
  expect(pins()).toEqual(['chat-2', 'chat-1'])
  // It is under the pointer now, which has not moved: that alone allows a drop.
  expect(await send('dragenter', 'chat-1')).toBe(true)
  await send('dragover', 'chat-1')
  await send('drop', 'chat-1')
  await send('dragend', 'chat-1')
  expect(pins()).toEqual(['chat-2', 'chat-1'])
})

it('reads where the rows are only while rows move, and lets them glide', async () => {
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  let reads = 0
  const glided: string[] = []
  const keyOf = (el: Element) => el.getAttribute('data-flip-key')
  // A row's place is its number in the list.
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
    function (this: Element) {
      const at = [...host.querySelectorAll('[data-flip-key]')].indexOf(this)
      if (at >= 0) reads += 1
      const top = Math.max(at, 0) * 40
      return { top, bottom: top + 40, left: 0, right: 200 } as DOMRect
    },
  )
  const animate = Element.prototype.animate
  Element.prototype.animate = function (this: Element) {
    glided.push(keyOf(this) ?? '')
    return {} as Animation
  }
  try {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["chat-1","chat-2"]')
    render(chats)
    const [streaming, ...others] = chats
    render([{ ...streaming, updatedAt: 2 }, ...others])
    expect(reads).toBe(0)

    const send = (type: string, id: string) =>
      act(async () => {
        const event = new Event(type, { bubbles: true, cancelable: true })
        Object.assign(event, { dataTransfer: { types: [], setData: () => {} } })
        host.querySelector(`[aria-label="open ${id}"]`)?.dispatchEvent(event)
        await new Promise((resolve) => setTimeout(resolve, 30))
      })
    await send('dragstart', 'chat-1')
    expect(reads).toBeGreaterThan(0)
    expect(glided).toEqual([])
    await send('dragenter', 'chat-2')
    expect(glided).toHaveLength(2)
  } finally {
    Element.prototype.animate = animate
    vi.restoreAllMocks()
  }
})
