import { describe, expect, it } from 'vitest'
import type { ChangedFile, OnLines, Talk } from '../../types'
import { isFolded, NO_FOLDS, withFold } from './folds'
import { linesOf, lineWords, oldTextOf } from './lines'
import { parsePatch, whyNoPatch } from './patch'
import { placeNotes, threadsByPath } from './threads'
import { treeRows } from './tree'

const PATCH = `@@ -1,4 +1,5 @@ start
 one
-two
+  two
+two and a half
 three
 four
@@ -10,2 +11,3 @@
 ten
+new
 eleven`

const changed = (more: Partial<ChangedFile> = {}): ChangedFile => ({
  path: 'src/a.ts',
  status: 'modified',
  additions: 3,
  deletions: 1,
  patch: PATCH,
  ...more,
})
const thread = (id: string, on: Partial<OnLines>): Talk => ({
  id,
  at: '2026-12-01T00:00:00Z',
  kind: 'thread',
  on: { path: 'src/a.ts', head_sha: 'aaa', ...on },
})

describe('a patch', () => {
  it('is the same with and without git’s lines above it', () => {
    const above = `diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n${PATCH}`
    expect(linesOf(parsePatch(changed({ patch: above })))).toEqual(
      linesOf(parsePatch(changed())),
    )
  })

  it('keeps a name that a patch can’t carry', () => {
    const diff = parsePatch(
      changed({ path: 'grün\tä.ts', was: 'alt "x".ts', status: 'renamed' }),
    )
    expect([diff.name, diff.prevName, diff.type]).toEqual([
      'grün\tä.ts',
      'alt "x".ts',
      'rename-changed',
    ])
  })

  it('hides whitespace changes and keeps every number', () => {
    const lines = linesOf(parsePatch(changed(), true))
    expect(lines.find(({ text }) => text.includes('two\n'))).toMatchObject({
      old: 2,
      new: 2,
    })
    expect(lines.filter((line) => line.old === undefined)).toHaveLength(2)
    expect(lines.at(-1)).toMatchObject({ old: 11, new: 13 })
  })

  it('gives the old file back from the new one', () => {
    const between = 'a\nb\nc\nd\ne\n'
    const now = `one\n  two\ntwo and a half\nthree\nfour\n${between}ten\nnew\neleven\nend`
    expect(oldTextOf(parsePatch(changed()), now)).toBe(
      `one\ntwo\nthree\nfour\n${between}ten\neleven\nend`,
    )
  })

  it.each([
    [{ no_patch: 'too_big' }, /too large to come/],
    [
      { no_patch: 'none', path: 'logo.png', additions: 0, deletions: 0 },
      /picture/,
    ],
    [
      { status: 'renamed', was: 'b.ts', additions: 0, deletions: 0 },
      /Moved from b\.ts/,
    ],
    [{ no_patch: 'none', additions: 0, deletions: 0 }, /mode/],
    [{ no_patch: 'none', additions: 90_000 }, /too large for the service/],
    // Not counted: nobody knows that nothing changed.
    [
      { no_patch: 'none', additions: undefined, deletions: undefined },
      /too large, or it is not text/,
    ],
    [
      { status: 'renamed', was: 'b.ts', additions: undefined },
      /too large, or it is not text/,
    ],
  ] as [Partial<ChangedFile>, RegExp][])(
    'says why it is missing: %o',
    (more, why) => {
      expect(whyNoPatch(changed({ patch: null, ...more }))).toMatch(why)
    },
  )
})

describe('where a conversation goes', () => {
  const files = [changed({ was: 'src/old.ts', status: 'renamed' })]
  const threads = [
    thread('new', { new_line: 3 }),
    thread('gone', { new_line: 3, outdated: true }),
    thread('outside', { new_line: 8 }),
    thread('before the move', { path: 'src/old.ts', old_line: 2 }),
    thread('whole file', {}),
  ]

  it('stands at its line, or in the list of those without one', () => {
    const own = threadsByPath(files, threads).get('src/a.ts') ?? []
    const { notes, lost } = placeNotes(parsePatch(files[0]), own)
    expect(
      notes.map(({ side, lineNumber, metadata }) => [
        side,
        lineNumber,
        metadata.threads.map(({ id }) => id),
      ]),
    ).toEqual([
      ['additions', 3, ['new']],
      ['deletions', 2, ['before the move']],
    ])
    expect(lost.map(({ id }) => id)).toEqual(['gone', 'outside', 'whole file'])
  })
})

it('names the lines of a conversation, also from one side to the other', () => {
  const on = { path: 'src/a.ts', head_sha: 'aaa' }
  expect(lineWords({ ...on, new_line: 3 })).toBe('line 3')
  expect(lineWords({ ...on, old_line: 3, start_old_line: 1 })).toBe(
    'old lines 1 to 3',
  )
  expect(lineWords({ ...on, start_old_line: 2, new_line: 3 })).toBe(
    'old line 2 to line 3',
  )
})

describe('the tree', () => {
  it('has the order of the diff and one row for folders with nothing else', () => {
    const files = ['a/b/one.ts', 'a/b/two.ts', 'c/x.ts', 'c/y/z.ts', 'root.ts']
    const rows = treeRows(
      files.map((path) => changed({ path })),
      new Set(['c/y/']),
    )
    expect(rows.map(({ name, depth }) => `${depth} ${name}`)).toEqual([
      '0 a/b',
      '1 one.ts',
      '1 two.ts',
      '0 c',
      '1 x.ts',
      '1 y',
      '0 root.ts',
    ])
  })
})

describe('folding', () => {
  it('starts with what is viewed or long, and the person decides', () => {
    const long = changed({ additions: 1600 })
    expect(isFolded(NO_FOLDS, changed(), false)).toBe(false)
    expect(isFolded(NO_FOLDS, changed(), true)).toBe(true)
    expect(isFolded(NO_FOLDS, long, false)).toBe(true)
    expect(isFolded(withFold(NO_FOLDS, long.path, false), long, false)).toBe(
      false,
    )
  })
})
