import { beforeEach, describe, expect, it } from 'vitest'
import {
  clearChatMessageFocus,
  getChatMessageFocus,
  requestChatMessageFocus,
  resetTraceLinksForTests,
  shouldDropChatFocus,
} from './trace-links'

beforeEach(resetTraceLinksForTests)

describe('chat message focus (traces → chat)', () => {
  it('carries the session and the harness turn id', () => {
    const event = requestChatMessageFocus({
      sessionId: 'console-1',
      turnId: 't_abc',
    })
    expect(getChatMessageFocus()).toBe(event)
    expect(event.sessionId).toBe('console-1')
    expect(event.turnId).toBe('t_abc')
  })

  it('carries an entry instead of a turn (a sub-agent row in the context pane)', () => {
    const event = requestChatMessageFocus({
      sessionId: 's_child',
      entryId: 'e_t_ebf9_toolu_f866',
    })
    expect(getChatMessageFocus()).toBe(event)
    expect(event).toMatchObject({
      sessionId: 's_child',
      turnId: '',
      entryId: 'e_t_ebf9_toolu_f866',
    })
    // A turn request names no entry.
    expect(
      requestChatMessageFocus({ sessionId: 's_child', turnId: 't_a' }),
    ).not.toHaveProperty('entryId')
  })

  it('a newer request replaces the pending one', () => {
    const first = requestChatMessageFocus({
      sessionId: 'console-1',
      turnId: 't_a',
    })
    const second = requestChatMessageFocus({
      sessionId: 'console-1',
      turnId: 't_b',
    })
    expect(second.id).toBe(first.id + 1)
    expect(getChatMessageFocus()).toBe(second)
  })

  it('clear is id-guarded and idempotent', () => {
    const first = requestChatMessageFocus({
      sessionId: 'console-1',
      turnId: 't_a',
    })
    const second = requestChatMessageFocus({
      sessionId: 'console-1',
      turnId: 't_b',
    })
    clearChatMessageFocus(first.id)
    expect(getChatMessageFocus()).toBe(second)
    clearChatMessageFocus(second.id)
    expect(getChatMessageFocus()).toBeUndefined()
    clearChatMessageFocus(second.id)
  })
})

describe('shouldDropChatFocus', () => {
  it('holds while the transcript is still hydrating', () => {
    expect(
      shouldDropChatFocus({ hydrated: false, working: false, anchored: false }),
    ).toBe(false)
  })

  it('holds while a turn is running — its rows may still produce the anchor', () => {
    expect(
      shouldDropChatFocus({ hydrated: true, working: true, anchored: false }),
    ).toBe(false)
  })

  it('never drops a resolved anchor', () => {
    expect(
      shouldDropChatFocus({ hydrated: true, working: false, anchored: true }),
    ).toBe(false)
  })

  it('drops when hydrated, idle, and anchorless', () => {
    expect(
      shouldDropChatFocus({ hydrated: true, working: false, anchored: false }),
    ).toBe(true)
    // Backends that never track hydration count as hydrated.
    expect(
      shouldDropChatFocus({
        hydrated: undefined,
        working: false,
        anchored: false,
      }),
    ).toBe(true)
  })
})
