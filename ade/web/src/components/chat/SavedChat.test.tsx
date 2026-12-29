// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { memoryIndexedDb } from '@/lib/saved-copy/memory-idb'
import { openSavedCopy, type SavedCopy } from '@/lib/saved-copy/store'
import { SavedChat, useSavedEnd } from './SavedChat'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

function Shown(props: { copy: SavedCopy | null; id: string | null }) {
  return <SavedChat end={useSavedEnd(props.copy, props.id)} />
}

let copy: SavedCopy
let root: Root
let box: HTMLElement
const said = (text: string) => [{ id: 'q', role: 'user', text, at: 1 }]
beforeEach(async () => {
  copy = openSavedCopy('garden', memoryIndexedDb().factory)
  await copy.writeList([{ session_id: 'a' }, { session_id: 'b' }], Date.now())
  await copy.writeChat(
    'a',
    [
      { id: 'q', role: 'user', text: 'Which day is it?', at: 1 },
      {
        id: 'r',
        role: 'assistant',
        text: 'It is **Sunday**.\n\n```js\ncode\n```',
        at: 2,
      },
    ],
    Date.now() - 5 * 60_000,
  )
  box = document.createElement('div')
  root = createRoot(box)
})
afterEach(async () => {
  await act(async () => root.unmount())
})
const show = (id: string | null, from: SavedCopy | null = copy) =>
  act(async () => root.render(<Shown copy={from} id={id} />))

it('shows what was said on the last visit, marked as saved', async () => {
  await show('a')
  expect(box.textContent).toContain('Which day is it?')
  expect(box.querySelector('strong')?.textContent).toBe('Sunday')
  expect(box.querySelector('[role="status"]')?.textContent).toContain(
    'saved 5m',
  )
})

it('has nothing to press, and nothing a screen reader reads out', async () => {
  await show('a')
  for (const each of box.querySelectorAll('button, a, [tabindex]'))
    expect(each.closest('[inert]')).not.toBeNull()
  expect(box.querySelector('[role="status"]')?.closest('[inert]')).toBeNull()
})

it('is the usual placeholder without a copy, and never another chat', async () => {
  for (const id of ['b', null]) {
    await show('a')
    await show(id)
    expect(box.textContent).toContain('Loading conversation')
    expect(box.textContent).not.toContain('Sunday')
  }
  await show('a')
  await show('a', null)
  expect(box.textContent).not.toContain('Sunday')
})

it('is read again when the chat is opened again', async () => {
  await show('a')
  await show('b')
  await copy.writeChat('a', said('Newer'), Date.now())
  await show('a')
  expect(box.textContent).toContain('Newer')
  expect(box.textContent).not.toContain('Sunday')

  // Turned off and on again: what was deleted meanwhile stays gone.
  await copy.deleteChats(['a'], Date.now())
  await show('a', null)
  await show('a')
  expect(box.textContent).not.toContain('Newer')
})
