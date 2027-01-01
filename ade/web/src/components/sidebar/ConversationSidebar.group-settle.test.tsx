// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { tellListFailure } from '@/lib/list-failure'
import { publishLiveDraft } from '@/lib/live-drafts'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import {
  blue,
  chat,
  click,
  engine,
  heading,
  ids,
  line,
  menuOf,
  red,
  row,
} from './groups/list-test-kit'
import { calls, pin, renderGroupList } from './groups/settle-test-kit'

let host: HTMLElement
let root: Root
const member = (id: string, extra: Partial<Conversation> = {}) =>
  chat(id, { chatGroup: red, ...extra })
const shelf = () => host.querySelector('[data-shelf="settled"]')
const groupMenu = () => menuOf(heading('Red'))
const undo = () => act(async () => currentUndo()?.undo())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('reduced-motion'),
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  calls.length = 0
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
  renderGroupList(root, [
    member('idle'),
    member('busy', { status: 'working' }),
    member('already', { settled: { at: 1 } }),
    chat('outside'),
  ])
  await click(heading('Red')?.querySelector('button'))
  await groupMenu()
  await click(line('Settle group'), 0)
  expect(calls).toEqual([
    ['idle', true],
    ['busy', true],
  ])
  expect(shelf()?.textContent).toBe('Settled2')
  expect(currentUndo()?.text).toBe('1 settled, 1 when done')
  expect(currentUndo()?.focus).toBe(true)
  await undo()
  expect(calls.slice(2)).toEqual([
    ['busy', false],
    ['idle', false],
  ])
  expect(currentUndo()).toBeNull()
  expect(shelf()?.textContent).toBe('Settled1')
})

it('keeps one heading as work ends and reopens the whole group from Settled', async () => {
  renderGroupList(root, [member('a'), member('b', { status: 'working' })])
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
  expect(calls.slice(2)).toEqual([
    ['a', false],
    ['b', false],
  ])
  expect(shelf()).toBeNull()
  expect(currentUndo()?.text).toBe('2 chats reopened')
  await undo()
  expect(shelf()?.textContent).toBe('Settled2')
})

it('only reopens chats under Settled despite a snooze and a kind filter', async () => {
  renderGroupList(root, [
    member('a', { settled: { at: 1 } }),
    member('b', { settled: { at: 2 } }),
    member('sleeping', { snoozed: { at: 3 } }),
    member('hidden', { kind: 'automation' }),
  ])
  await click(shelf())
  expect(
    heading('Red')?.querySelector('button')?.getAttribute('aria-label'),
  ).toBe('Red, settled, 2')
  await groupMenu()
  expect(line('Settle group')).toBeUndefined()
  await click(line('Reopen group'))
  expect(calls).toEqual([
    ['b', false],
    ['a', false],
  ])
  expect(shelf()).toBeNull()
  expect(host.querySelector('[data-shelf="snoozed"]')?.textContent).toBe(
    'Snoozed1',
  )
})

it('offers both actions on a partly settled group and leaves the pin alone', async () => {
  renderGroupList(root, [member('a', { settled: { at: 1 } }), member('b')], {
    pins: ['b'],
  })
  await groupMenu()
  expect(line('Settle group')).toBeDefined()
  await click(line('Reopen group'))
  expect(calls).toEqual([['a', false]])
  expect(shelf()).toBeNull()
  expect(pin).not.toHaveBeenCalled()
})

it('skips a chat reopened elsewhere before Undo', async () => {
  renderGroupList(root, [member('a'), member('b')])
  await groupMenu()
  await click(line('Settle group'))
  act(() => engine.show([member('a'), engine.shown[1]]))
  await undo()
  expect(calls.slice(2)).toEqual([['b', false]])
  expect(shelf()).toBeNull()
})

it('keeps two quick group actions separate for Undo', async () => {
  renderGroupList(root, [member('a'), chat('b', { chatGroup: blue })])
  await groupMenu()
  await click(line('Settle group'))
  await menuOf(heading('Blue'))
  await click(line('Settle group'))
  await undo()
  expect(ids()).toEqual(['b'])
  expect(currentUndo()?.text).toBe('Chat settled')
  await undo()
  expect(ids()).toEqual(['a', 'b'])
  expect(currentUndo()).toBeNull()
})

it('counts engine pins, requests below a chat, saved drafts and live typing', async () => {
  renderGroupList(
    root,
    [
      member('pin'),
      member('parent'),
      chat('child', { parentId: 'parent', needsYou: 'approval' }),
      member('asks', { needsYou: 'question' }),
      member('saved', { draftText: 'still writing' }),
      member('writing'),
      member('ready'),
    ],
    { pins: ['pin'], openId: 'writing' },
  )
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
  renderGroupList(root, [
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
  renderGroupList(root, [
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
  renderGroupList(root, [member('a'), member('b')], { available: false })
  await groupMenu()
  expect(line('Settle group')).toBeUndefined()
  expect(line('Reopen group')).toBeUndefined()
  await click(line('Pin group'))
  expect(pin.mock.calls).toEqual([
    ['a', {}],
    ['b', {}],
  ])
  expect(calls).toEqual([])
})

it('pins the one still at work in a group that was settled', async () => {
  renderGroupList(root, [
    member('done', { settled: { at: 1 } }),
    member('busy', { settled: { at: 1 }, status: 'working' }),
  ])
  await groupMenu()
  await click(line('Pin group'))
  expect(pin.mock.calls).toEqual([['busy', {}]])
})

it('unpins a settled chat that its pin keeps in the list', async () => {
  renderGroupList(
    root,
    [member('kept', { settled: { at: 1 } }), member('open')],
    { pins: ['kept'] },
  )
  await groupMenu()
  await click(line('Unpin group'))
  expect(pin.mock.calls).toEqual([['kept', null]])
})

it('also pins one at work that the kind filter hides', async () => {
  renderGroupList(root, [
    member('open'),
    member('hidden', {
      kind: 'automation',
      settled: { at: 1 },
      status: 'working',
    }),
    member('done', { kind: 'automation', settled: { at: 1 } }),
  ])
  await groupMenu()
  await click(line('Pin group'))
  expect(pin.mock.calls).toEqual([
    ['open', {}],
    ['hidden', {}],
  ])
})

it('leaves the chats of an archived project alone', async () => {
  localStorage.setItem(
    'iii-chat-arrangement',
    JSON.stringify({ archivedGroups: ['project:/old'] }),
  )
  renderGroupList(root, [
    member('here', { workingDir: '/new' }),
    member('there', { workingDir: '/old' }),
  ])
  await groupMenu()
  await click(line('Pin group'))
  expect(pin.mock.calls).toEqual([['here', {}]])
  await groupMenu()
  await click(line('Settle group'))
  expect(calls.map(([id]) => id)).not.toContain('there')
})

it('puts a valid tint behind the heading and rows, including the open row', () => {
  renderGroupList(
    root,
    [
      member('a', { chatGroup: { ...red, color: 'rose' } }),
      member('b', { chatGroup: { ...red, color: 'rose' } }),
      chat('c', { chatGroup: { ...red, id: 'other', color: 'unknown' } }),
    ],
    { openId: 'b' },
  )
  const tinted = host.querySelectorAll<HTMLElement>(
    '[data-place^="group:"][data-group-color]',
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
