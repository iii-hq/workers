import { describe, expect, it } from 'vitest'
import { findProsePaths, shortPathLabel } from './prose-paths'

/** What is found in a text: the matched words, and the label shown for each. */
const found = (value: string) =>
  findProsePaths(value).map(({ text, ref }) => [text, shortPathLabel(ref)])

describe('findProsePaths', () => {
  it('finds a whole path with a line, a range or a column', () => {
    expect(found('No name — /w/greet.txt:1-1 says hi')).toEqual([
      ['/w/greet.txt:1-1', 'greet.txt:1'],
    ])
    expect(found('(/w/src/a.ts:12-15), then /w/b.rs:3.')).toEqual([
      ['/w/src/a.ts:12-15', 'a.ts:12-15'],
      ['/w/b.rs:3', 'b.rs:3'],
    ])
    expect(found('/w/a.ts:12:5: error')).toEqual([['/w/a.ts:12:5', 'a.ts:12']])
    expect(findProsePaths('/w/a.ts:12:5')[0]?.ref.column).toBe(5)
  })

  it('takes a name as it stands', () => {
    expect(findProsePaths('/w/100%/c#/grün.cs:4')[0]?.ref).toEqual({
      path: '/w/100%/c#/grün.cs',
      range: { from: 4, to: 4 },
    })
  })

  it('leaves everything else alone', () => {
    for (const text of [
      '/w/a.ts',
      'src/a.ts:12',
      './src/a.ts:12',
      '~/w/a.ts:12',
      '/a.ts:12',
      '/api/users:12',
      'https://example.com/w/a.ts:12',
      'file:///w/a.ts:12',
      'example.com/w/a.ts:12',
      '/w/a.ts:0',
      '/w/a.ts:12.5',
      '/w/a.ts:12/x',
      '/w/a.ts:12abc',
      'and/or 10:30',
    ])
      expect(found(text)).toEqual([])
  })

  it('stays fast on a long text full of slashes', () => {
    const start = performance.now()
    findProsePaths(`${'/a'.repeat(50_000)} ${'(/a'.repeat(5_000)} /b:1`)
    expect(performance.now() - start).toBeLessThan(1_000)
  })
})
