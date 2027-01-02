// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  keepWaitingText,
  keptOverReload,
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
