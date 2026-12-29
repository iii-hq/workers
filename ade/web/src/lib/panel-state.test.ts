// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  forgetPanelStates,
  MAX_CHATS,
  readPanelState,
  writePanelState,
} from './panel-state'

const text = (value: unknown) => (typeof value === 'string' ? value : undefined)
const read = (chat: string | null, page = 'traces') =>
  readPanelState(page, chat, text)

beforeEach(() => {
  window.sessionStorage.clear()
  window.localStorage.clear()
})

describe('how a page stood', () => {
  it('is kept per chat and page', () => {
    writePanelState('traces', 'a', 'errors')
    writePanelState('traces', 'b', 'slow')
    writePanelState('traces', null, 'all')
    writePanelState('database', 'a', 'users')
    expect(['a', 'b', null].map((chat) => read(chat))).toEqual([
      'errors',
      'slow',
      'all',
    ])
    expect(read('a', 'database')).toBe('users')
    expect(read('c')).toBeUndefined()
  })

  it('is each window’s own, and a new window starts with the last one', () => {
    writePanelState('traces', 'a', 'mine')
    // Another window writes; the shared store has its value now.
    const key = window.localStorage.key(0) ?? ''
    window.localStorage.setItem(key, JSON.stringify({ at: 2, value: 'theirs' }))
    expect(read('a')).toBe('mine')
    window.sessionStorage.clear()
    expect(read('a')).toBe('theirs')
  })

  it('is ignored when it is damaged, another version’s or too long', () => {
    writePanelState('traces', 'a', { old: true })
    expect(read('a')).toBeUndefined()
    const key = window.localStorage.key(0) ?? ''
    window.sessionStorage.setItem(key, '{')
    window.localStorage.setItem(key, 'null')
    expect(read('a')).toBeUndefined()
    writePanelState('traces', 'a', 'short')
    writePanelState('traces', 'a', 'x'.repeat(17_000))
    expect(read('a')).toBeUndefined()
  })

  it('goes with a deleted chat, on every page', () => {
    for (const page of ['traces', 'database'])
      for (const chat of ['a', 'aa', 'x:a']) writePanelState(page, chat, chat)
    forgetPanelStates('a')
    expect(read('a')).toBeUndefined()
    expect(read('a', 'database')).toBeUndefined()
    expect(read('aa')).toBe('aa')
    expect(read('x:a')).toBe('x:a')
  })

  it('drops the chat that changed longest ago', () => {
    writePanelState('database', 'other page', 'x', 0)
    for (let at = 1; at <= MAX_CHATS; at += 1)
      writePanelState('traces', `chat-${at}`, 'x', at)
    writePanelState('traces', 'chat-1', 'y', 1_000)
    writePanelState('traces', 'new', 'x', 1_001)
    expect(read('chat-1')).toBe('y')
    expect(read('chat-2')).toBeUndefined()
    expect(read('chat-3')).toBe('x')
    expect(read('other page', 'database')).toBe('x')
  })

  it('never breaks the page when storage is full or blocked', () => {
    writePanelState('traces', 'a', 'older')
    const full = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(() => {
        throw new Error('QuotaExceededError')
      })
    expect(() => writePanelState('traces', 'a', 'x')).not.toThrow()
    full.mockRestore()
    expect(read('a')).toBeUndefined()
    vi.spyOn(window, 'sessionStorage', 'get').mockImplementation(() => {
      throw new Error('SecurityError')
    })
    expect(read('a')).toBeUndefined()
    expect(() => forgetPanelStates('a')).not.toThrow()
    vi.restoreAllMocks()
  })
})
