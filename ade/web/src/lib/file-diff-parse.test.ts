import { parseDiffFromFile, processFile } from '@pierre/diffs'
import { describe, expect, it } from 'vitest'
import {
  type ParsedFileDiff,
  parseFileDiff,
  patchByKeys,
} from './file-diff-parse'

const parse = (before: string, after: string, ignoreWhitespace = false) =>
  parseFileDiff(
    { name: 'a.ts', contents: before },
    { name: 'a.ts', contents: after },
    ignoreWhitespace,
  )

const lines = (count: number, line: (index: number) => string) =>
  Array.from({ length: count }, (_, index) => line(index)).join('')

/** Both files, put together again from nothing but the diff. */
function bothSides({
  fileDiff,
}: Pick<ParsedFileDiff, 'fileDiff'>): [string, string] {
  const { deletionLines, additionLines, hunks } = fileDiff
  let before = ''
  let after = ''
  let at = 0
  for (const hunk of hunks) {
    for (const part of hunk.hunkContent) {
      // What no hunk shows is the same on both sides.
      for (; at < part.additionLineIndex; at++) {
        before += additionLines[at]
        after += additionLines[at]
      }
      if (part.type === 'context') continue
      for (let i = 0; i < part.deletions; i++)
        before += deletionLines[part.deletionLineIndex + i]
      for (let i = 0; i < part.additions; i++)
        after += additionLines[part.additionLineIndex + i]
      at = part.additionLineIndex + part.additions
    }
  }
  const rest = additionLines.slice(at).join('')
  return [before + rest, after + rest]
}

const code = (index: number) =>
  index % 5 === 4 ? '}\n' : `  const value${index} = ${index}\n`

const large: [name: string, before: string, after: string][] = [
  ['every line rewritten', lines(6000, code), lines(6000, (i) => `new ${i}\n`)],
  [
    'every line re-indented',
    lines(6000, code),
    lines(6000, (i) => `  ${code(i)}`),
  ],
  [
    'every line end changed',
    lines(6000, code),
    lines(6000, code).replaceAll('\n', '\r\n'),
  ],
  [
    'sorted the other way round',
    lines(6000, (i) => `${i}\n`),
    lines(6000, (i) => `${5999 - i}\n`),
  ],
  [
    'made of the same few lines in another order',
    lines(6000, (i) => `${(i * 7919) % 13}\n`),
    lines(6000, (i) => `${(i * 6101) % 17}\n`),
  ],
  [
    'a rewritten middle, without a line end at the end',
    `same\n${lines(5000, code)}tail`,
    `same\n${lines(5000, (i) => `x${i}\n`)}tail`,
  ],
]

describe('parseFileDiff', () => {
  // Without a limit 6,000 such lines take ten seconds, and 20,000 minutes.
  it.each(large)(
    'stops comparing in full, and shows all of it, for %s',
    (_, before, after) => {
      const result = parse(before, after)
      expect(result.quick).toBe(false)
      const [old, current] = bothSides(result)
      expect(old === before).toBe(true)
      expect(current === after).toBe(true)
    },
  )

  it('gives up after so many changes, not after so much time', () => {
    const reversed = (count: number) =>
      parse(
        lines(count, (i) => `${i}\n`),
        lines(count, (i) => `${count - 1 - i}\n`),
      ).simplified
    // Two edits for each line but one: 3,000 is the limit.
    expect(reversed(1501)).toBeNull()
    expect(reversed(1502)).toBe('lines')
  })

  it('matches lines that both files have many times, past the first limit', () => {
    const flags = (on: (i: number) => boolean) =>
      lines(1100, (i) => `{\n  "id": ${i},\n  "enabled": ${on(i)}\n}\n`)
    const { fileDiff, ...result } = parse(
      flags((i) => i % 2 === 0),
      flags((i) => i % 2 === 0 || i % 40 !== 1),
    )
    expect(result).toMatchObject({ quick: false, simplified: null })
    const added = fileDiff.hunks.map((hunk) => hunk.additionLines)
    expect(added.reduce((a, b) => a + b)).toBe(522)
  })

  it('marks no words in many long lines, and still does in a few', () => {
    const row = (count: number, value: string) =>
      lines(count, () => `${value},`.repeat(490).concat('\n'))
    expect(parse(row(200, 'a'), row(200, 'b')).simplified).toBe('words')
    expect(parse(row(5, 'a'), row(5, 'b')).simplified).toBeNull()
    // Pierre marks none in a line this long, so there is nothing to give up.
    expect(
      parse(
        lines(200, (i) => `${'a'.repeat(1001)}${i}\n`),
        'b\n',
      ).simplified,
    ).toBeNull()
  })

  it.each([
    [999, '\n', 'words'],
    [999, '\r\n', 'words'],
    [1000, '\n', 'words'],
    [1000, '\r\n', 'words'],
    // Pierre marks no words in these, so there is nothing to give up.
    [1001, '\n', null],
    [1001, '\r\n', null],
  ])('counts %i characters without the line end %j', (length, end, said) => {
    const row = (mark: string) =>
      lines(100, () => `${mark.repeat(length)}${end}`)
    const { simplified, tokenizeMaxLineLength } = parse(row('a'), row('b'))
    expect(simplified).toBe(said)
    // The code colours have the same limit.
    expect(tokenizeMaxLineLength).toBe(said ? 200 : undefined)
  })

  it('leaves the code colours off long lines only where there are many', () => {
    const wide = (count: number) => lines(count, () => `${'a,'.repeat(490)}\n`)
    const limit = (text: string) =>
      parse(text, `${text}b\n`).tokenizeMaxLineLength
    expect(limit(wide(200))).toBe(200)
    expect(limit(wide(5))).toBeUndefined()
    expect(limit(lines(20_000, code))).toBeUndefined()
  })

  it('keeps an odd name, and both names of a renamed file', () => {
    const { fileDiff } = parseFileDiff(
      { name: 'a\tb.ts', contents: 'a\n' },
      { name: 'ü\n@@ .ts', contents: 'b\n' },
      false,
    )
    expect(fileDiff).toMatchObject({
      name: 'ü\n@@ .ts',
      prevName: 'a\tb.ts',
      type: 'rename-changed',
    })
  })
})

it('hides indents, line ends and trailing spaces in a large file when asked', () => {
  const before = lines(20_000, code)
  const after = lines(20_000, (i) =>
    i === 9000 ? 'new\n' : `\t${code(i).trim()}  \r\n`,
  )
  const { fileDiff } = parse(before, after, true)
  expect(fileDiff.hunks).toHaveLength(1)
  expect(fileDiff.hunks[0]).toMatchObject({
    additionLines: 1,
    deletionLines: 1,
  })
})

describe('hidden whitespace', () => {
  const changed = (before: string, after: string) => {
    const { fileDiff, hidden } = parse(before, after, true)
    return [
      fileDiff.hunks.reduce((n, h) => n + h.additionLines + h.deletionLines, 0),
      hidden,
    ]
  }

  it.each([
    ['an indent', 'a\n  b\n', 'a\n\tb\n'],
    ['a space inside a line', 'foo(a,b)\n', 'foo(a, b)\n'],
    ['line ends', 'a\nb\n', 'a\r\nb\r\n'],
    ['the last line end', 'a\nb', 'a\nb\n'],
  ])('leaves out %s and says so', (_, before, after) => {
    expect(changed(before, after)).toEqual([0, 'all'])
  })

  it.each([
    ['a hard space', 'a b\n', 'a\u00A0b\n', 2],
    ['a byte order mark', 'a\n', '\uFEFFa\n', 2],
    ['a new empty line', 'a\nb\n', 'a\n\nb\n', 1],
  ])('keeps %s', (_, before, after, count) => {
    expect(changed(before, after)).toEqual([count, null])
  })

  it('knows when other changes are left', () => {
    expect(changed('a\nb\nc\n', ' a\nb\nd\n')).toEqual([2, 'some'])
    expect(parse('a\n', ' a\n').hidden).toBeNull()
  })
})

describe('the way for large changes and the library’s own', () => {
  // Small random files, so every shape of a hunk comes up: at the start and
  // the end, close together and apart, one side empty, a lost line end.
  let seed = 1
  const random = (below: number) => {
    seed = (seed * 48271) % 2147483647
    return seed % below
  }
  const file = () => {
    const text = lines(
      random(30),
      () => `${random(3) ? random(4) : random(99)}\n`,
    )
    return random(3) ? text : text.slice(0, -1)
  }

  it('show both files completely, with as many changes', () => {
    for (let round = 0; round < 1500; round++) {
      const before = file()
      const after = random(2)
        ? file()
        : before.replace(/^2\n/gm, () =>
            random(2) ? '2\n' : `x${random(9)}\n`,
          )
      const sides = [
        { name: 'a', contents: before },
        { name: 'a', contents: after },
      ] as const
      const { patch } = patchByKeys(before, after, (line) => line, false)
      const fileDiff = processFile(patch, {
        oldFile: sides[0],
        newFile: sides[1],
        throwOnError: true,
      })
      if (!fileDiff) throw new Error('No diff')
      const own = parseDiffFromFile(...sides)
      const shape = (diff: typeof own) =>
        diff.hunks.map((hunk) => [
          hunk.deletionStart,
          hunk.deletionCount,
          hunk.additionStart,
          hunk.additionCount,
          hunk.noEOFCRAdditions,
          hunk.noEOFCRDeletions,
        ])
      const count = (diff: typeof own) =>
        diff.hunks.reduce((n, h) => n + h.additionLines + h.deletionLines, 0)
      expect(bothSides({ fileDiff })).toEqual([before, after])
      expect(count(fileDiff)).toBe(count(own))
      // Among equal lines each may pick another one; with one change they can't.
      if (count(own) < 2) expect(shape(fileDiff)).toEqual(shape(own))
    }
  })
})

describe('parseFileDiff and the library’s own diff', () => {
  const file = (seed: number, change: (i: number) => boolean) => {
    const before = Array.from(
      { length: 60 },
      (_, i) => `line ${(i * seed) % 41}`,
    )
    const after = before.flatMap((line, i) =>
      change(i) ? (i % 3 === 0 ? [] : [`new ${i}`, line]) : [line],
    )
    return [before, after] as const
  }
  const cases: [string, string, string][] = [
    ['a new file', '', 'a\nb\n'],
    ['a deleted file', 'a\nb\n', ''],
    ['the same text twice', 'a\n', 'a\n'],
    ['a lost line end', 'a\nb\n', 'a\nb'],
    [
      'a line that looks like a patch',
      '--- a\n+++ b\n',
      '@@ -1 +1 @@\n+++ b\n',
    ],
    ...[3, 7, 13].map((seed): [string, string, string] => {
      const [before, after] = file(seed, (i) => i % 9 === 0 || i % 14 === 1)
      return [
        `edits here and there (${seed})`,
        before.join('\n'),
        after.join('\n'),
      ]
    }),
  ]

  it.each(cases)('agree on %s', (_, before, after) => {
    const names = [
      { name: 'a.ts', contents: before },
      { name: 'a.ts', contents: after },
    ] as const
    const { fileDiff, simplified } = parseFileDiff(...names, false)
    expect(simplified).toBeNull()
    expect(fileDiff).toEqual({
      ...parseDiffFromFile(...names),
      cacheKey: undefined,
    })
  })
})
