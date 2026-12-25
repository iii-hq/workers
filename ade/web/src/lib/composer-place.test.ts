// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { registerComposer } from './composer-insert'
import {
  connectStoredDrafts,
  type EditorPlace,
  holdComposerPlace,
  type PlaceKeeper,
  registerPlaceKeeper,
  type SavedPlace,
} from './composer-place'

const undo: Array<() => void> = []
afterEach(() => {
  for (const each of undo.splice(0)) each()
})

/** An editor that only knows where its one place is. */
function box(id: string, chatId: string, start: string) {
  const state = { text: start, alive: true, subject: null as string | null }
  const at = (index: number): EditorPlace => ({
    alive: () => state.alive,
    around: () => ({
      before: state.text.slice(0, index),
      after: state.text.slice(index),
      code: false,
    }),
    insert: (words) => {
      if (!state.alive) throw new Error('written into a dead editor')
      state.text = state.text.slice(0, index) + words + state.text.slice(index)
      return { text: () => words, replace: vi.fn(), release: vi.fn() }
    },
    saved: (): SavedPlace => {
      const around = {
        before: state.text.slice(0, index),
        after: state.text.slice(index),
      }
      return { text: state.text, start: around, end: around, behind: new Set() }
    },
    release: vi.fn(),
  })
  const keeper: PlaceKeeper = {
    chatId,
    element: () => null,
    hold: () => at(5),
    holdAt: (place) =>
      at(place ? place.start.before.length : state.text.length),
    text: () => state.text,
    subject: () => state.subject,
    focus: vi.fn(),
  }
  const off = [registerComposer(id, chatId), registerPlaceKeeper(id, keeper)]
  const leave = () => {
    for (const each of off.splice(0).reverse()) each()
  }
  undo.push(leave)
  return { state, keeper, leave }
}

it('moves to the editor that replaced the one it was marked in', () => {
  const { state, keeper } = box('b', 'one', 'Check now')
  const place = holdComposerPlace()
  state.alive = false
  const next = { ...state, alive: true }
  const old = keeper.holdAt
  keeper.holdAt = (saved) => {
    state.alive = true
    return old(saved)
  }
  expect(place?.around().before).toBe('Check')
  expect(place?.insert(' it')).toBe(true)
  expect(state.text).toBe('Check it now')
  expect(next.text).toBe('Check now')
})

it('says so when words waited in a chat that was deleted', () => {
  undo.push(
    connectStoredDrafts({
      text: () => null,
      write: vi.fn(),
    }),
  )
  const { state, leave } = box('b', 'one', '')
  const place = holdComposerPlace()
  const lost = vi.fn()
  state.subject = 'queued'
  expect(place?.insert('the log', { heard: 'the log', lost })).toBe(true)
  expect(state.text).toBe('')
  expect(lost).not.toHaveBeenCalled()
  leave()
  expect(lost).toHaveBeenCalledOnce()
})

it('says so when the editor refuses the words, and gives the place up', () => {
  const quiet = vi.spyOn(console, 'error').mockImplementation(() => {})
  const { keeper } = box('b', 'one', 'Check')
  const release = vi.fn()
  const hold = keeper.hold
  keeper.hold = () => ({
    ...(hold() as EditorPlace),
    insert: () => {
      throw new Error('out of range')
    },
    release,
  })
  const place = holdComposerPlace()
  expect(place?.insert('the log')).toBe(false)
  expect(release).toHaveBeenCalledOnce()
  quiet.mockRestore()
})
