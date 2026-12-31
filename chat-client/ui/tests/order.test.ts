import { describe, expect, it } from 'vitest'
import type { Message } from '../src/api'
import { follows, merge, withEvent } from '../src/order'

const message = (id: string, seq: number, more: Partial<Message> = {}): Message => ({
  id,
  seq,
  conversation: 'c',
  person: { name: 'ana', display_name: 'Ana' },
  mine: false,
  at: 1_000 + seq,
  text: id,
  thread: null,
  files: [],
  mentions_me: false,
  agent: false,
  edited: false,
  deleted: false,
  happened: null,
  reactions: [],
  replies: null,
  sending: null,
  error: null,
  outbox_id: null,
  doubt: null,
  also: false,
  me: false,
  previews: [],
  forward: null,
  app: null,
  pinned: null,
  saved: false,
  reminder: null,
  ...more,
})
const ids = (messages: readonly Message[]) => messages.map((m) => m.id).join(' ')

describe('the messages on screen', () => {
  it('puts what waits last, in the order it was written', () => {
    const list = merge(
      [],
      [message('w2', 0, { at: 20 }), message('b', 2), message('w1', 0, { at: 10 }), message('a', 1)],
      [],
    )
    expect(ids(list)).toBe('a b w1 w2')
  })
  it('gives a waiting message its place once it was sent', () => {
    const list = merge([message('a', 1), message('w', 0)], [message('w', 3), message('b', 2)], [])
    expect(ids(list)).toBe('a b w')
  })
  it('is the same array when nothing changed', () => {
    const list = [message('a', 1)]
    expect(merge(list, [], ['x'])).toBe(list)
  })
  it('leaves replies, and messages after a page in the middle, out', () => {
    const talk = { messages: [message('a', 5)], moreAfter: false }
    const event = {
      type: 'messages' as const,
      conversation: 'c',
      gone: [],
      messages: [message('r', 6, { thread: 'a' }), message('b', 7)],
    }
    expect(ids(withEvent(talk, event).messages)).toBe('a b')
    expect(withEvent({ ...talk, moreAfter: true }, event)).toEqual({ ...talk, moreAfter: true })
  })
  it('does not bring back an old message that was edited above the page', () => {
    const talk = { messages: [message('a', 5)], moreAfter: false }
    const event = { type: 'messages' as const, conversation: 'c', gone: [], messages: [message('old', 2)] }
    expect(ids(withEvent(talk, event).messages)).toBe('a')
  })
  it('groups by person, time and day', () => {
    const at = new Date(2026, 0, 2, 12).getTime()
    expect(follows(message('a', 1, { at }), message('b', 2, { at: at + 60_000 }))).toBe(true)
    expect(follows(message('a', 1, { at }), message('b', 2, { at: at + 600_000 }))).toBe(false)
    expect(follows(message('a', 1, { at }), message('b', 2, { at, agent: true }))).toBe(false)
  })
})
