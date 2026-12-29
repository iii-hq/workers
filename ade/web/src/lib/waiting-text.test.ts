// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  keepLostFiles,
  keepWaitingText,
  keptOverReload,
  takeLostFiles,
  takeWaitingText,
} from './waiting-text'

const keep = (text: string, files = false) =>
  keepWaitingText('c', { text, files })
beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
})
afterEach(() => vi.restoreAllMocks())

describe('the text of a message that waits', () => {
  it('comes back once, in the order it was sent, and says that files are gone', () => {
    keep('A')
    keep('B', true)
    expect(takeWaitingText('other', undefined)).toBeNull()
    expect(takeWaitingText('c', undefined)).toEqual({
      text: 'A\n\nB',
      files: true,
    })
    expect(takeWaitingText('c', undefined)).toBeNull()
  })

  it('leaves out what the composer still has, and only that', () => {
    keep('A')
    keep('B')
    expect(takeWaitingText('c', 'B')?.text).toBe('A')
    keep('yes')
    expect(takeWaitingText('c', 'yesterday it worked')?.text).toBe('yes')
  })

  it('is kept in this tab when the browser has no room left', () => {
    const write = Storage.prototype.setItem
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (
      this: Storage,
      key,
      value,
    ) {
      if (this === localStorage) throw new Error('full')
      write.call(this, key, value)
    })
    keep('A')
    expect(localStorage).toHaveLength(0)
    expect(takeWaitingText('c', undefined)?.text).toBe('A')
    expect(takeWaitingText('c', undefined)).toBeNull()
  })

  it('keeps the order when the first place has room again', () => {
    const write = Storage.prototype.setItem
    const full = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(function (this: Storage, key, value) {
        if (this === localStorage) throw new Error('full')
        write.call(this, key, value)
      })
    keep('A')
    full.mockRestore()
    keep('B')
    expect(takeWaitingText('c', undefined)?.text).toBe('A\n\nB')
  })

  it('is nothing when what is stored is not ours', () => {
    localStorage.setItem('iii-waiting-text:c', '[null, {"text": 1}]')
    expect(takeWaitingText('c', undefined)).toBeNull()
    localStorage.setItem('iii-waiting-text:c', 'Not JSON')
    expect(takeWaitingText('c', undefined)).toBeNull()
  })
})

describe('the files of a message in a new chat', () => {
  const none = () => false

  it('are told by its draft when it has another id after the reload, once', () => {
    keepLostFiles('old', 'Look at this', true)
    expect(takeLostFiles('new', 'Look at this, please', none)).toBe(false)
    expect(takeLostFiles('new', 'Look at this', none)).toBe(true)
    expect(takeLostFiles('new', 'Look at this', none)).toBe(false)
  })

  it('are never told in another chat', () => {
    keepLostFiles('right', undefined, true)
    keepLostFiles('left', 'Look', true)
    // Only a file was sent, and the chat with notes in it opens first.
    expect(takeLostFiles('notes', 'My notes', none)).toBe(false)
    // The same text in another chat, while the one that sent it is there.
    expect(takeLostFiles('copy', 'Look', (id) => id === 'left')).toBe(false)
    expect(takeLostFiles('left', 'Look', none)).toBe(true)
    // The other one's is still there.
    expect(takeLostFiles('right', undefined, none)).toBe(true)
  })

  it('leave nothing behind for the next new chat', () => {
    // A file alone, then words after it: both wait, or are still written.
    keepLostFiles('old', undefined, true)
    keepLostFiles('old', 'and this', false)
    expect(takeLostFiles('new', 'and this', none)).toBe(true)
    expect(takeLostFiles('next', undefined, none)).toBe(false)
    // Without a file there is nothing to tell.
    keepLostFiles('old', 'Only words', false)
    expect(takeLostFiles('new', 'Only words', none)).toBe(false)
  })
})

describe('a message that waits', () => {
  it('is kept only when the page goes for good while it waits', async () => {
    const kept: string[] = []
    const hide = (persisted: boolean) =>
      window.dispatchEvent(Object.assign(new Event('pagehide'), { persisted }))
    let done = () => {}
    const wait = keptOverReload(
      new Promise<void>((resolve) => (done = resolve)),
      () => kept.push('kept'),
    )
    hide(true)
    expect(kept).toEqual([])
    hide(false)
    done()
    await wait
    hide(false)
    expect(kept).toEqual(['kept'])
  })
})
