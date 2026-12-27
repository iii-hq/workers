// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest'
import {
  keepWaitingText,
  keptOverReload,
  takeWaitingText,
} from './waiting-text'

const keep = (text: string, files = false) =>
  keepWaitingText('c', { text, files })
beforeEach(() => localStorage.clear())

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
