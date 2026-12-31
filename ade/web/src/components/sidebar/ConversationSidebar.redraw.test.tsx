// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { linkReadingCopies, withLinkReadings } from '@/hooks/use-link-readings'
import { withNeedsYou } from '@/hooks/use-needs-you'
import {
  waitingCopies,
  withObserverWaiting,
} from '@/hooks/use-observer-waiting'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { noteChecks, resetKnownChecksForTests } from '@/lib/known-checks'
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

const badgesMade = vi.hoisted(() => vi.fn())
vi.mock('./LinkedItemBadges', async (original) => {
  const real = await original<typeof import('./LinkedItemBadges')>()
  return {
    linkedItemBadges: (...args: Parameters<typeof real.linkedItemBadges>) => {
      badgesMade(args[0].map((item) => item.key).join())
      return real.linkedItemBadges(...args)
    },
  }
})

import { ConversationSidebar } from './ConversationSidebar'
import { conversationBadges } from './conversation-badges'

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
  can: Partial<ComponentProps<typeof ConversationSidebar>> = {},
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
          badgesOf={conversationBadges}
          {...can}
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
  resetKnownChecksForTests()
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

it('draws only the row of the chat whose links changed', () => {
  const linked = (id: string, ...numbers: number[]) =>
    chat(id, {
      sessionMetadata: {
        linked_items: numbers.map((number) => ({
          id: `issue:acme.example/shop#${number}`,
          kind: 'issue',
          key: String(number),
        })),
      },
    })
  const [first, second] = [linked('chat-a', 1), linked('chat-b', 2)]
  render([first, second, ...chats])
  const badges = () =>
    [...host.querySelectorAll('[data-linked-badge]')].map((b) => b.textContent)
  expect(badges()).toEqual(['1', '2'])
  expect(badgesMade.mock.calls).toEqual([['1'], ['2']])
  // A reply streams into the first: it has the same links, read only once.
  render([{ ...first, updatedAt: 2 }, second, ...chats])
  expect(drawn).toEqual(['chat-a'])
  expect(badgesMade).toHaveBeenCalledTimes(2)
  render([linked('chat-a', 1, 3), second, ...chats])
  expect(drawn).toEqual(['chat-a'])
  expect(badges()).toEqual(['+2', '2'])
  expect(badgesMade.mock.calls.slice(2)).toEqual([['1,3']])
})

it('draws no row again when a count of checks changes, only its badge', () => {
  const chats = ['a', 'b'].map((id, at) =>
    chat(id, {
      sessionMetadata: {
        linked_items: [
          {
            id: `pull_request:github.com/acme/shop#${at + 1}`,
            kind: 'pull_request',
            provider: 'github',
            host: 'github.com',
            scope: 'acme/shop',
            key: String(at + 1),
            url: `https://github.com/acme/shop/pull/${at + 1}`,
            state: { category: 'open' },
          },
        ],
      },
    }),
  )
  render(chats)
  drawn.length = 0
  act(() =>
    noteChecks(
      { repo: 'acme/shop', number: 1 },
      { total: 22, passed: 13, failed: 0, running: 9 },
    ),
  )
  const texts = [...host.querySelectorAll('[data-linked-badge]')].map(
    (badge) => badge.textContent,
  )
  expect(texts.sort()).toEqual(['19/22', '2'])
  expect(drawn).toEqual([])
})

it('draws only the row whose linked item stands otherwise', () => {
  const linked = (id: string) =>
    chat(id, {
      sessionMetadata: { linked_items: [{ id: 'i', kind: 'issue', key: '1' }] },
    })
  const list = [linked('chat-a'), linked('chat-b'), ...chats]
  const read = (category: 'open' | 'closed') => [
    { id: 'i', state: { category } },
  ]
  const [a, b] = [read('open'), read('open')]
  const copies = linkReadingCopies()
  render(
    withLinkReadings(
      list,
      new Map([
        ['chat-a', a],
        ['chat-b', b],
      ]),
      copies,
    ),
  )
  const next = new Map([
    ['chat-a', read('closed')],
    ['chat-b', b],
  ])
  render(withLinkReadings(list, next, copies))
  expect(drawn).toEqual(['chat-a'])
  // Another chat's reply: the rows with readings are left alone.
  const [first, second, streaming, ...others] = list
  render(
    withLinkReadings(
      [first, second, { ...streaming, updatedAt: 2 }, ...others],
      next,
      copies,
    ),
  )
  expect(drawn).toEqual(['streaming'])
})

it('draws only that row where chats sleep, work and stand in groups', async () => {
  vi.useFakeTimers()
  setChatCapabilitiesForTests({ needsYou: true })
  localStorage.setItem('iii-chat-list-view', '{"workingSection":true}')
  localStorage.setItem(
    'iii-chat-groups-collapsed',
    '["open:snoozed","open:working"]',
  )
  const chatGroup = { id: 'g', name: 'Group', position: 0, revision: 1 }
  const placed = [
    ...chats.map((c) => (c.id === 'streaming' ? { ...c, chatGroup } : c)),
    chat('grouped', { chatGroup }),
    chat('sleeps', { snoozed: { at: 1, until: Date.now() + 9 * 60_000 } }),
    chat('works', { status: 'working' }),
  ]
  const can = {
    needsKnown: true,
    snooze: { available: true, snooze: () => {}, wake: () => {} },
    groups: {
      available: true,
      join: async () => ({}),
      create: async () => ({}),
      edit: async () => ({}),
      leave: () => {},
      move: () => {},
      ungroup: () => {},
      list: async () => [],
    },
  }
  render(placed, undefined, can)
  expect(new Set(drawn).size).toBe(25)
  const next = placed.map((c) =>
    c.id === 'streaming' ? { ...c, updatedAt: 2 } : c,
  )
  render(next, undefined, can)
  expect(drawn).toEqual(['streaming'])
  // The clock ticks: a label may change, no row is drawn for it.
  drawn.length = 0
  await act(async () => void (await vi.advanceTimersByTimeAsync(5 * 60_000)))
  expect(drawn).toEqual([])
  // One is due: that one.
  await act(async () => void (await vi.advanceTimersByTimeAsync(5 * 60_000)))
  expect(drawn).toEqual(['sleeps'])
  setChatCapabilitiesForTests(null)
  vi.useRealTimers()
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
