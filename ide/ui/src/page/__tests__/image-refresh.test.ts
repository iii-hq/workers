import type { Host } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import type { EditorCacheEntry } from '../EditorPane'
import { refreshImage } from '../image-refresh'

vi.mock('@iii-dev/console-ui', () => ({}))

type Answer = { text: string } | { error: string }

function setup() {
  const asked: ((answer: Answer) => void)[] = []
  const call = () =>
    new Promise((resolve, reject) => {
      asked.push((answer) => {
        if ('error' in answer) reject(new Error(answer.error))
        else {
          const size = answer.text.length
          resolve({ path: '/w/a.png', size, offset: 0, length: size, content: btoa(answer.text), mtime: 1, eof: true })
        }
      })
    })
  const host = { iii: { call } } as unknown as Host
  const entry: EditorCacheEntry = { savedContent: '', draft: '', readOnly: 'binary', mode: null, size: 3, image: 'old' }
  const released: unknown[] = []
  const urls = { create: (blob: Blob) => `new:${blob.type}:${blob.size}`, release: (url?: string | null) => released.push(url) }
  const refresh = (open = () => true) => refreshImage(host, '/w/a.png', 'image/png', entry, urls, open)
  return { asked, entry, released, refresh }
}

describe('an open picture that is written again', () => {
  it('takes the place of the old one, which stays until then', async () => {
    const { asked, entry, released, refresh } = setup()
    const done = refresh()
    expect([entry.image, released]).toEqual(['old', []])
    asked[0]({ text: 'fresh' })
    expect(await done).toBe(true)
    expect([entry.image, entry.size, released]).toEqual(['new:image/png:5', 5, ['old']])
  })

  it('keeps the old one when there is no whole new one', async () => {
    const { asked, entry, released, refresh } = setup()
    for (const answer of [{ error: 'no such file' }, { text: '' }]) {
      const done = refresh()
      asked.pop()?.(answer)
      expect(await done).toBe(false)
    }
    expect([entry.image, released]).toEqual(['old', []])
  })

  it('goes by the last write, and by whether the picture is still open', async () => {
    const { asked, entry, refresh } = setup()
    const first = refresh()
    const second = refresh()
    asked[1]({ text: 'second' })
    asked[0]({ text: 'first' })
    expect(await Promise.all([first, second])).toEqual([false, true])
    expect(entry.image).toBe('new:image/png:6')
    const closed = refresh(() => false)
    asked[2]({ text: 'later' })
    expect(await closed).toBe(false)
    expect(entry.image).toBe('new:image/png:6')
  })
})
