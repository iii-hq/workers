import { expect, it } from 'vitest'
import type { Conversation } from '../src/api'
import type { State } from '../src/model'
import { VIEWS } from '../src/views'

it('threads are listed with what is new in them, on a machine that is not in only once there is one', () => {
  const state = (mine: unknown[], stage = 'ready') => ({ mine, status: { stage, locked: 0 } }) as unknown as State
  const threads = VIEWS.find((view) => view.id === 'threads')
  expect(threads?.when(state([]))).toBe(true)
  expect(threads?.when(state([], 'new_machine'))).toBe(false)
  const thread = (unread: number, muted = false) => ({ muted, message: { replies: { unread } } })
  expect(threads?.when(state([thread(0)]))).toBe(true)
  expect(threads?.count(state([thread(2), thread(1), thread(4, true)]))).toBe(3)
})

it('over the list: unread conversations, drafts while there are some, and what waits in Activity and Later', () => {
  const c = (unread: number, more: Partial<Conversation> = {}) => ({ member: true, muted: false, unread, ...more })
  const state = (conversations: unknown[], more: Partial<State> = {}) =>
    ({
      mine: [],
      status: { stage: 'ready' },
      activity: 0,
      due: 0,
      begun: [],
      scheduled: [],
      conversations,
      ...more,
    }) as unknown as State
  const shown = (s: State) => VIEWS.filter((view) => view.when(s)).map((view) => `${view.id} ${view.count(s)}`)
  expect(shown(state([c(0), c(4, { muted: true })]))).toEqual(['unreads 0', 'threads 0', 'activity 0', 'later 0'])
  expect(shown(state([c(3), c(1), c(2, { member: false })], { activity: 7, due: 1 }))).toEqual([
    'unreads 2',
    'threads 0',
    'activity 7',
    'later 1',
  ])
  const written = { begun: [{}], scheduled: [{}, {}] } as unknown as Partial<State>
  expect(shown(state([], written)).at(-1)).toBe('drafts 3')
})
