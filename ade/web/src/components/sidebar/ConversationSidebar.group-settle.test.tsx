// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { NO_PINNING } from '@/hooks/use-chat-pinning'
import { NO_SNOOZING } from '@/hooks/use-chat-placement'
import { tellListFailure } from '@/lib/list-failure'
import { publishLiveDraft } from '@/lib/live-drafts'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { useGroupActions } from '../chat/use-group-actions'
import { useSettleActions } from '../chat/use-settle-actions'
import { ConversationSidebar } from './ConversationSidebar'
import {
  chat,
  click,
  engine,
  grouping,
  heading,
  ids,
  line,
  menuOf,
  red,
  row,
} from './groups/list-test-kit'

let host: HTMLElement
let root: Root
let calls: [string, boolean][]
const pin = vi.fn(async () => ({}))
const member = (id: string, extra: Partial<Conversation> = {}) =>
  chat(id, { chatGroup: red, ...extra })
const shelf = () => host.querySelector('[data-shelf="settled"]')
const groupMenu = () => menuOf(heading('Red'))
const undo = () => act(async () => currentUndo()?.undo())

function render(
  initial: Conversation[],
  {
    available = true,
    pins = [],
    openId = null,
  }: { available?: boolean; pins?: string[]; openId?: string | null } = {},
) {
  const pinning = {
    ...NO_PINNING,
    available: true,
    ids: pins,
    now: () => pins,
    set: pin,
  }
  engine.shown = initial
  function List() {
    const [conversations, show] = useState(initial)
    engine.show = (next) => {
      engine.shown = next
      show(next)
    }
    const groups = useGroupActions(grouping, conversations)
    const settle = useSettleActions({
      settling: {
        available,
        now: (id) => engine.shown.find((c) => c.id === id)?.settled,
        set: async (id, to) => {
          calls.push([id, to])
          if (id === 'refused') return { error: new Error('offline') }
          engine.show(
            engine.shown.map((c) =>
              c.id === id ? { ...c, settled: to ? { at: 5 } : undefined } : c,
            ),
          )
          return {}
        },
      },
      snoozing: NO_SNOOZING,
      pinning,
      conversations,
      openId,
      onLeave: vi.fn(),
    })
    return (
      <ConversationSidebar
        conversations={conversations}
        groups={groups}
        settle={settle}
        pinning={pinning}
        activeId={openId}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
      />
    )
  }
  act(() =>
    root.render(
      <TooltipProvider>
        <List />
      </TooltipProvider>,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('reduced-motion'),
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  calls = []
  pin.mockClear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => {
    while (currentUndo()) currentUndo()?.undo()
    root.unmount()
    tellListFailure(null)
    publishLiveDraft('writing', undefined)
  })
  host.remove()
  localStorage.clear()
  vi.unstubAllGlobals()
})

it('settles a folded group with one Undo for working and idle chats', async () => {
  render([
    member('idle'),
    member('busy', { status: 'working' }),
    member('already', { settled: { at: 1 } }),
    chat('outside'),
  ])
  await click(heading('Red')?.querySelector('button'))
  await groupMenu()
  await click(line('Settle group'), 0)
  expect(calls).toEqual([['idle', true], ['busy', true]])
  expect(shelf()?.textContent).toBe('Settled2')
  expect(currentUndo()?.text).toBe('1 settled, 1 when done')
  expect(currentUndo()?.focus).toBe(true)
  await undo()
  expect(calls.slice(2)).toEqual([['busy', false], ['idle', false]])
  expect(currentUndo()).toBeNull()
  expect(shelf()?.textContent).toBe('Settled1')
})

it('keeps one heading as work ends and reopens the whole group from Settled', async () => {
  render([member('a'), member('b', { status: 'working' })])
  await groupMenu()
  await click(line('Settle group'))
  await click(shelf())
  expect(host.querySelectorAll('[data-chat-group-header]')).toHaveLength(1)
  act(() => engine.show(engine.shown.map((c) => ({ ...c, status: 'done' }))))
  expect(shelf()?.textContent).toBe('Settled2')
  expect(heading('Red')?.textContent).toBe('Red2')
  expect(ids()).toEqual(['a', 'b'])
  await groupMenu()
  expect(line('Pin group')).toBeUndefined()
  await click(line('Reopen group'))
  expect(calls.slice(2)).toEqual([['a', false], ['b', false]])
  expect(shelf()).toBeNull()
  expect(currentUndo()?.text).toBe('2 chats reopened')
  await undo()
  expect(shelf()?.textContent).toBe('Settled2')
})

it('counts engine pins, requests below a chat, saved drafts and live typing', async () => {
  render([
    member('pin'),
    member('parent'),
    chat('child', { parentId: 'parent', needsYou: 'approval' }),
    member('asks', { needsYou: 'question' }),
    member('saved', { draftText: 'still writing' }),
    member('writing'),
    member('ready'),
  ], { pins: ['pin'], openId: 'writing' })
  await groupMenu()
  act(() => publishLiveDraft('writing', 'do not hide this'))
  await click(line('Settle group'))
  expect(calls).toEqual([['ready', true]])
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    '5 stayed open (1 pinned, 2 waiting for you, 2 with drafts)',
  )
  expect(ids()).toContain('writing')
  await undo()
  expect(calls.slice(1)).toEqual([['ready', false]])
})

it('leaves a group of held chats alone without offering an undo', async () => {
  render([
    member('a', { draft: true, draftText: 'idea' }),
    member('b', { needsYou: 'approval' }),
  ])
  await groupMenu()
  await click(line('Settle group'))
  expect(calls).toEqual([])
  expect(currentUndo()).toBeNull()
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    '2 stayed open (1 with a draft, 1 waiting for you)',
  )
})

it('keeps the reasons when one call fails and only undoes what succeeded', async () => {
  render([
    member('refused', { status: 'working' }),
    member('a'),
    member('b', { asksBelow: 3 }),
  ])
  await groupMenu()
  await click(line('Settle group'))
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    '1 stayed open (1 waiting for you). 1 could not be settled (offline)',
  )
  expect(currentUndo()?.text).toBe('Chat settled')
  await undo()
  expect(calls.slice(2)).toEqual([['a', false]])
})

it('hides settling on an older engine and pins each member through the engine', async () => {
  render([member('a'), member('b')], { available: false })
  await groupMenu()
  expect(line('Settle group')).toBeUndefined()
  expect(line('Reopen group')).toBeUndefined()
  await click(line('Pin group'))
  expect(pin.mock.calls).toEqual([['a', {}], ['b', {}]])
  expect(calls).toEqual([])
})

it('puts a valid tint behind the heading and rows, including the open row', () => {
  render([
    member('a', { chatGroup: { ...red, color: 'rose' } }),
    member('b', { chatGroup: { ...red, color: 'rose' } }),
    chat('c', { chatGroup: { ...red, id: 'other', color: 'unknown' } }),
  ], { openId: 'b' })
  const tinted = host.querySelectorAll<HTMLElement>(
    '[data-chat-group][data-group-color]',
  )
  expect(tinted).toHaveLength(3)
  for (const item of tinted)
    expect(item.style.getPropertyValue('--group-tint')).toBe(
      'var(--color-project-rose-bottom)',
    )
  expect(tinted[0].contains(heading('Red') ?? null)).toBe(true)
  expect(tinted[2].hasAttribute('data-group-end')).toBe(true)
  expect(row('b')?.closest('[aria-current="page"]')).toBeTruthy()
})
