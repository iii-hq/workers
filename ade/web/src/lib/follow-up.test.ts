// @vitest-environment jsdom
import { afterEach, expect, it } from 'vitest'
import {
  isOppositeEvent,
  loadFollowUp,
  saveFollowUp,
  waitsForTurn,
} from './follow-up'

afterEach(() => localStorage.clear())

const enter = (modifiers: KeyboardEventInit) =>
  new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', ...modifiers })

it('a message joins the turn until the person picks the queue', () => {
  expect(loadFollowUp()).toBe('steer')
  saveFollowUp('queue')
  expect(loadFollowUp()).toBe('queue')
  localStorage.setItem('iii-follow-up', 'later')
  expect(loadFollowUp()).toBe('steer')
})

it.each([
  ['steer', false, false],
  ['steer', true, true],
  ['queue', false, true],
  ['queue', true, false],
] as const)('%s, opposite %s: waits %s', (followUp, opposite, waits) => {
  expect(waitsForTurn(followUp, opposite)).toBe(waits)
})

// Prevents: a person who sends with Cmd+Enter always getting the opposite.
it.each([
  ['enter', { metaKey: true }, true],
  ['enter', {}, false],
  ['enter', { metaKey: true, shiftKey: true }, false],
  ['mod-enter', { metaKey: true }, false],
  ['mod-enter', { metaKey: true, shiftKey: true }, true],
] as const)(
  '%s with %o does the opposite: %s',
  (sendKey, modifiers, expected) => {
    expect(isOppositeEvent(sendKey, enter(modifiers), 'mac')).toBe(expected)
  },
)
