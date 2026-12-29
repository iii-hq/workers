// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  backgroundNotices,
  dismissBackgroundNotice,
  noticeBackgroundStart,
  STARTED_MS,
} from './background-notices'
import { isBackgroundSendEvent, type SendKey } from './send-key'

const enter = (over: KeyboardEventInit = {}) =>
  new KeyboardEvent('keydown', { key: 'Enter', ...over })

describe('the key that starts in the background', () => {
  it.each<[SendKey, boolean, boolean]>([
    ['enter', true, true],
    ['alt-enter', true, true],
    ['shift-enter', true, true],
    // It is how this person sends.
    ['mod-enter', true, false],
    // Queue or steer, in a chat that has started.
    ['enter', false, false],
  ])('⌘↵ with %s as send key, new chat %s: %s', (sendKey, newChat, starts) => {
    const event = enter({ metaKey: true })
    expect(isBackgroundSendEvent(sendKey, event, newChat, 'mac')).toBe(starts)
  })

  it('⌘⌥↵ does it under every choice, a plain Enter under none', () => {
    const chord = enter({ metaKey: true, altKey: true })
    for (const key of ['enter', 'mod-enter', 'alt-enter'] as const) {
      expect(isBackgroundSendEvent(key, chord, false, 'mac')).toBe(true)
      expect(isBackgroundSendEvent(key, enter(), true, 'mac')).toBe(false)
    }
  })
})

describe('the notice', () => {
  afterEach(() => {
    for (const { chatId } of backgroundNotices())
      dismissBackgroundNotice(chatId)
    vi.useRealTimers()
  })

  it('goes by itself when the chat started, and stays when it did not', () => {
    vi.useFakeTimers()
    noticeBackgroundStart({ chatId: 'a', title: 'One' })
    noticeBackgroundStart({ chatId: 'b', title: 'Two', reason: 'disk full' })
    expect(backgroundNotices().map((n) => n.chatId)).toEqual(['a', 'b'])
    vi.advanceTimersByTime(STARTED_MS)
    expect(backgroundNotices().map((n) => n.chatId)).toEqual(['b'])
    vi.advanceTimersByTime(STARTED_MS * 100)
    expect(backgroundNotices().map((n) => n.chatId)).toEqual(['b'])
  })

  it('a second try of the same chat replaces its notice', () => {
    noticeBackgroundStart({ chatId: 'a', title: 'One', reason: 'disk full' })
    noticeBackgroundStart({ chatId: 'a', title: 'One' })
    expect(backgroundNotices()).toEqual([{ chatId: 'a', title: 'One' }])
  })
})
