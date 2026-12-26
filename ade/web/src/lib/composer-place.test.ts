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

it('keeps a file at its words when the numbers behind the place grow', () => {
  const written = vi.fn()
  const drafts = { text: '8. Check now \n9. b' }
  undo.push(
    connectStoredDrafts({
      text: () => drafts.text,
      places: () => new Map([['a1', 13]]),
      write: written,
    }),
  )
  const { leave, keeper } = box('b', 'one', drafts.text)
  const hold = keeper.hold
  keeper.hold = () => {
    const at = hold()
    return (
      at && {
        ...at,
        saved: () => {
          const around = { before: '8. Check ', after: 'now \n9. b' }
          return {
            text: drafts.text,
            start: around,
            end: around,
            behind: new Set(['a1']),
          }
        },
      }
    )
  }
  const place = holdComposerPlace()
  leave()
  expect(place?.insert('one\ntwo ')).toBe(true)
  const [, text, places] = written.mock.calls[0]
  expect(text).toBe('8. Check one\n9. two now \n10. b')
  expect(text.slice(0, places.get('a1'))).toBe('8. Check one\n9. two now ')
})

it('keeps a file behind the text of a draft that was put together anew', () => {
  const written = vi.fn()
  undo.push(
    connectStoredDrafts({
      text: () => 'message',
      places: () => new Map([['a1', 9]]),
      write: written,
    }),
  )
  const { leave } = box('b', 'one', 'Check now')
  const place = holdComposerPlace()
  leave()
  expect(place?.insert(' the log')).toBe(true)
  expect(written.mock.calls[0].slice(1)).toEqual([
    'message the log',
    new Map([['a1', 7]]),
  ])
})

it('keeps words that waited apart from a message put back meanwhile', async () => {
  const written = vi.fn()
  undo.push(
    connectStoredDrafts({
      text: () => 'first',
      places: () => undefined,
      write: written,
    }),
  )
  const { state, leave } = box('b', 'one', '')
  const place = holdComposerPlace()
  state.subject = 'queued'
  expect(place?.insert('The log.')).toBe(true)
  leave()
  await vi.waitFor(() => expect(written).toHaveBeenCalledOnce())
  expect(written.mock.calls[0][1]).toBe('first The log.')
})

it.each([
  ['```\nnpm test\n```', '```\nnpm test\n```\nThe log.'],
  ['look:\n```\nnpm test', 'look:\n```\nnpm test The log.'],
])('writes below a code block that ends the draft (%j)', (text, want) => {
  const written = vi.fn()
  undo.push(
    connectStoredDrafts({
      text: () => text,
      places: () => undefined,
      write: written,
    }),
  )
  const { leave } = box('b', 'one', 'Check now')
  const place = holdComposerPlace()
  leave()
  expect(place?.insert(' The log.')).toBe(true)
  expect(written.mock.calls[0][1]).toBe(want)
})

it('leaves a file in front that a message put back moved there', () => {
  const written = vi.fn()
  const saved = { before: 'Check ', after: 'now see it ' }
  const text = 'message\n\nCheck now see it '
  undo.push(
    connectStoredDrafts({
      text: () => text,
      places: () => new Map([['a1', 9]]),
      write: written,
    }),
  )
  const { leave, keeper } = box('b', 'one', 'Check now see it ')
  const hold = keeper.hold
  keeper.hold = () => ({
    ...(hold() as EditorPlace),
    saved: () => ({
      text: 'Check now see it ',
      start: saved,
      end: saved,
      behind: new Set(['a1']),
    }),
  })
  const place = holdComposerPlace()
  leave()
  expect(place?.insert('the log ')).toBe(true)
  expect(written.mock.calls[0].slice(1)).toEqual([
    'message\n\nCheck the log now see it ',
    new Map([['a1', 9]]),
  ])
})

it('asks for the box in focus when what is near stands beside several', () => {
  const near = document.createElement('button')
  const boxes = ['a', 'b'].map((id) => {
    const element = document.createElement('div')
    element.tabIndex = 0
    document.body.append(element)
    const { keeper } = box(id, id, `Check ${id}`)
    keeper.element = () => element
    return element
  })
  document.body.append(near)
  boxes[1].focus()
  holdComposerPlace(near)?.insert(' it')
  const at = holdComposerPlace(near)
  expect(at?.around()).toMatchObject({ before: 'Check', after: ' it b' })
  document.body.innerHTML = ''
})

it('says so when words waited in a chat that was deleted', async () => {
  undo.push(
    connectStoredDrafts({
      text: () => null,
      places: () => undefined,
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
  await vi.waitFor(() => expect(lost).toHaveBeenCalledOnce())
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
