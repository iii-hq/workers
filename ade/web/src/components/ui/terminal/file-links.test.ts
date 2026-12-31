import { describe, expect, it, vi } from 'vitest'
import { createFileLinks, terminalFileTarget } from './file-links'

describe('the file a line of output names', () => {
  it.each([
    ['src/a.ts:12:3', { path: '/repo/src/a.ts', line: 12, column: 3 }],
    ['./src/a.ts:12', { path: '/repo/src/a.ts', line: 12 }],
    ['../other/b.rs', { path: '/other/b.rs' }],
    ['/etc/hosts:2', { path: '/etc/hosts', line: 2 }],
    [
      'file:///repo/a%20b.ts#L7C2',
      { path: '/repo/a b.ts', line: 7, column: 2 },
    ],
    ['file:///repo/a:7', { path: '/repo/a:7' }],
  ])('%s', (text, target) => {
    expect(terminalFileTarget(text, '/repo')).toEqual(target)
  })

  it('is none for an address, another machine, or a home nobody knows', () => {
    for (const text of [
      'https://example.com/a.ts',
      'file://elsewhere/repo/a.ts',
      '~/a.ts',
    ])
      expect(terminalFileTarget(text, '/repo'), text).toBeNull()
  })
})

describe('file links', () => {
  const setup = (there: string[]) => {
    const files = {
      folder: '/repo',
      exists: vi.fn(async (path: string) => there.includes(path)),
      open: vi.fn(),
    }
    const onKnown = vi.fn()
    return { files, onKnown, links: createFileLinks(() => files, onKnown) }
  }

  it('are words until the page has said that the file is there', async () => {
    const { files, onKnown, links } = setup(['/repo/a.ts'])
    expect(links.isKnown('a.ts')).toBe(false)
    expect(files.exists).not.toHaveBeenCalled()
    await links.hover(['nope/a.ts:3', 'a.ts'])
    expect(files.exists.mock.calls).toEqual([
      ['/repo/nope/a.ts'],
      ['/repo/a.ts'],
    ])
    expect(links.isKnown('a.ts')).toBe(true)
    expect(links.isKnown('nope/a.ts:3')).toBe(false)
    expect(onKnown).toHaveBeenCalledOnce()
    // The pointer has left.
    await links.hover([])
    expect(links.isKnown('a.ts')).toBe(false)
  })

  it('forget an answer that comes after the pointer has moved on', async () => {
    let answer = (_there: boolean) => {}
    const exists = () => new Promise<boolean>((resolve) => (answer = resolve))
    const links = createFileLinks(
      () => ({ folder: '/repo', exists, open: vi.fn() }),
      vi.fn(),
    )
    const late = links.hover(['a.ts'])
    const first = answer
    void links.hover([])
    first(true)
    await late
    expect(links.isKnown('a.ts')).toBe(false)
  })

  it('open at their line, and a page without files has none', async () => {
    const { files, links } = setup(['/repo/a.ts'])
    links.open('a.ts:4:2')
    expect(files.open).toHaveBeenCalledExactlyOnceWith({
      path: '/repo/a.ts',
      line: 4,
      column: 2,
    })
    const none = createFileLinks(() => undefined, vi.fn())
    expect(await none.check('a.ts')).toBe(false)
  })

  it('are none when the question fails', async () => {
    const links = createFileLinks(
      () => ({
        folder: '/repo',
        exists: () => Promise.reject(new Error('refused')),
        open: vi.fn(),
      }),
      vi.fn(),
    )
    expect(await links.check('.env')).toBe(false)
  })
})
