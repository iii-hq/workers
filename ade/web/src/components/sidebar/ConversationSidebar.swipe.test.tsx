// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { currentUndo } from '@/lib/undo-offers'
import {
  archive,
  button,
  chat,
  click,
  host,
  onArchiving,
  render,
  row,
} from './archive-list-kit'

/* A finger on the real list: what row-swipe/ does to a chat of it. */

let touchscreen: boolean
beforeEach(() => {
  touchscreen = true
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: touchscreen && query === '(hover: none)',
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
})

afterEach(() => {
  vi.restoreAllMocks()
})

async function swipe(title: string, px: number) {
  const send = (type: string, clientX: number) => {
    const event = new MouseEvent(type, { bubbles: true, clientX, clientY: 9 })
    Object.defineProperties(event, {
      pointerId: { value: 1 },
      pointerType: { value: 'touch' },
      isPrimary: { value: true },
    })
    row(title)?.dispatchEvent(event)
  }
  await act(async () => {
    send('pointerdown', 300)
    send('pointermove', 290)
  })
  await act(async () => send('pointermove', 290 - px))
  await act(async () => {
    // Longer than a flick.
    await new Promise((done) => setTimeout(done, 120))
    send('pointerup', 290 - px)
  })
}

it('archives a chat, with Undo as from its menu', async () => {
  render([chat('Alpha'), chat('Beta')])
  // There is no layout here, and long is by the row's width.
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300)
  await swipe('Alpha', 200)
  await vi.waitFor(() =>
    expect(archive.set).toHaveBeenCalledExactlyOnceWith('Alpha', true),
  )
  expect(currentUndo()?.text).toBe('Chat archived')
})

it('brings a chat back that the engine keeps, and says so', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300)
  render([chat('Alpha')], {
    ...archive,
    set: vi.fn(async () => ({ archived: false, error: new Error('offline') })),
  })
  await swipe('Alpha', 200)
  await vi.waitFor(() =>
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      'The chat was not archived: offline',
    ),
  )
  await vi.waitFor(
    () => expect(host.querySelector('[data-row-actions]')).toBeNull(),
    { timeout: 2000 },
  )
  expect(row('Alpha')).not.toBeNull()
})

it('leaves a chat archived that another device archived meanwhile', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300)
  const alpha = chat('Alpha')
  render([alpha, chat('Beta')])
  await swipe('Alpha', 200)
  // Its row goes into the folded section before the swipe is done.
  render([alpha, chat('Beta')], { ...archive, chats: [alpha] })
  expect(row('Alpha')).toBeNull()
  await act(async () => new Promise((done) => setTimeout(done, 400)))
  expect(archive.set).not.toHaveBeenCalled()
})

it('has no button to archive a chat that works', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300)
  render([chat('Alpha', { status: 'working' }), chat('Beta')])
  const buttons = () =>
    [...host.querySelectorAll('[data-row-actions] button')].map((b) =>
      b.getAttribute('aria-label'),
    )
  await swipe('Alpha', 80)
  expect(buttons()).toEqual([])
  await swipe('Beta', 80)
  expect(buttons()).toEqual(['archive Beta'])
})

const order = () =>
  [...host.querySelectorAll('[data-conversation-id]')].map((el) =>
    el.getAttribute('data-conversation-id'),
  )

async function backInPlace(before: ReturnType<typeof order>) {
  await vi.waitFor(
    () => {
      expect(row('Alpha')).not.toBeNull()
      expect(host.querySelector('[data-swiped], [data-row-actions]')).toBeNull()
      expect(order()).toEqual(before)
    },
    { timeout: 2500 },
  )
  expect(archive.set).not.toHaveBeenCalled()
  expect(onArchiving).not.toHaveBeenCalled()
}

it('returns a waiting chat to its place when the person cancels a long swipe', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300)
  render([chat('Alpha', { needsYou: 'question' }), chat('Beta')])
  const before = order()
  await swipe('Alpha', 200)
  expect(row('Alpha')?.closest('.row-swipe')?.getAttribute('data-armed')).toBe(
    'first',
  )
  await vi.waitFor(() =>
    expect(document.querySelector('[role="alertdialog"]')).not.toBeNull(),
  )
  const cancel = button('Cancel')
  expect(cancel).toBeDefined()
  await click(cancel)
  await backInPlace(before)
  expect(document.querySelector('[role="alertdialog"]')).toBeNull()
})

it('does not move a working chat, however long the swipe', async () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300)
  render([chat('Alpha', { status: 'working' }), chat('Beta')])
  const before = order()
  await swipe('Alpha', 200)
  expect(row('Alpha')?.closest('.row-swipe')?.hasAttribute('data-armed')).toBe(
    false,
  )
  await act(async () => new Promise((done) => setTimeout(done, 400)))
  await backInPlace(before)
})

it('changes nothing where a mouse is', () => {
  touchscreen = false
  render([chat('Alpha')])
  expect(host.querySelector('.row-swipe')).toBeNull()
})
