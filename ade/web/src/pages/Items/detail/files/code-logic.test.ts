import { describe, expect, it, vi } from 'vitest'
import type { ChangedFile, OnLines, Talk } from '../../types'
import { isFolded, NO_FOLDS, withFold } from './folds'
import { linesOf, lineWords, oldTextOf, onOf, placeAgain } from './lines'
import { parsePatch, whyNoPatch } from './patch'
import { forDiff } from './review-drafts'
import { placeNotes, threadsByPath } from './threads'
import { createTicks } from './ticks'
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
const READ = { head_sha: 'aaa', version: 'v7' }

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

describe('the lines a comment is on', () => {
  const at = (
    start: number,
    side: 'additions' | 'deletions',
    end = start,
    endSide = side,
  ) => onOf(changed(), { start, side, end, endSide }, READ)?.on ?? null

  it('has the new line, the old one, or both', () => {
    const base = { path: 'src/a.ts', head_sha: 'aaa', version: 'v7' }
    expect(at(3, 'additions')).toEqual({ ...base, new_line: 3 })
    expect(at(2, 'deletions')).toEqual({ ...base, old_line: 2 })
    expect(at(4, 'additions')).toEqual({ ...base, old_line: 3, new_line: 4 })
  })

  it('takes several lines, dragged up or down, within one hunk only', () => {
    const range = { new_line: 3, start_new_line: 1 }
    expect(at(1, 'additions', 3)).toMatchObject(range)
    expect(at(3, 'additions', 1)).toMatchObject(range)
    expect(at(4, 'additions', 12)).toBeNull()
    expect(at(8, 'additions')).toBeNull()
  })

  it('takes all that is marked, also from one side to the other', () => {
    const mixed = at(2, 'deletions', 3, 'additions')
    expect(mixed).toEqual({
      path: 'src/a.ts',
      ...READ,
      start_old_line: 2,
      new_line: 3,
    })
    expect(mixed && lineWords(mixed)).toBe('old line 2 to line 3')
    // From an added line to one that is removed further down.
    const patch = '@@ -1,3 +1,3 @@\n+new\n one\n-two\n three'
    const range = {
      start: 1,
      side: 'additions',
      end: 2,
      endSide: 'deletions',
    } as const
    expect(onOf(changed({ patch }), range, READ)?.on).toEqual({
      path: 'src/a.ts',
      ...READ,
      start_new_line: 1,
      old_line: 2,
    })
  })
})

describe('a comment on an earlier commit', () => {
  const NEXT = { head_sha: 'bbb', version: 'v7' }
  const on = (start: number, end: number) => {
    const found = onOf(
      changed(),
      { start, end, side: 'additions', endSide: 'additions' },
      READ,
    )
    if (!found) throw new Error('Not in the diff')
    return found
  }

  it('is left out of what is sent, also when only the base is another', () => {
    const draft = (id: string, read: typeof READ) => ({
      id,
      body: id,
      on: { path: 'src/a.ts', new_line: 3, ...read },
    })
    const all = [
      draft('now', NEXT),
      draft('earlier', READ),
      draft('other base', { ...NEXT, version: 'v6' }),
    ]
    const { ready, old } = forDiff(all, NEXT)
    expect(ready.map(({ id }) => id)).toEqual(['now'])
    expect(old.map(({ id }) => id)).toEqual(['earlier', 'other base'])
    // One without a version isn't known to be of another diff.
    expect(forDiff(all, { head_sha: 'bbb' }).ready).toHaveLength(2)
  })

  it('goes on the same lines again only while they say the same', () => {
    const other = changed({ patch: PATCH.replace('two and a half', 'three') })
    expect(placeAgain(changed(), on(2, 3), NEXT)).toEqual({
      ...on(2, 3).on,
      head_sha: 'bbb',
    })
    expect(placeAgain(other, on(2, 3), NEXT)).toBeNull()
    expect(placeAgain(other, on(2, 2), NEXT)).not.toBeNull()
    // The same number, but it is no longer in the diff.
    const gone = changed({ patch: '@@ -20 +20 @@\n-a\n+b' })
    expect(placeAgain(gone, on(2, 2), NEXT)).toBeNull()
  })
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
    const { notes, lost } = placeNotes(files[0], parsePatch(files[0]), own, {
      comments: [],
    })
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

  it('starts with all of them where somebody has set it so', () => {
    const file = changed()
    expect(isFolded(NO_FOLDS, file, false, true)).toBe(true)
    // What was opened stays open, and "Unfold all" counts for later files too.
    const opened = withFold(NO_FOLDS, file.path, false)
    expect(isFolded(opened, file, false, true)).toBe(false)
    const all = { all: false, own: new Map() }
    expect(isFolded(all, changed({ path: 'later.ts' }), false, true)).toBe(
      false,
    )
  })
})

describe('ticks', () => {
  const setUp = () => {
    const done = vi.fn()
    const failed = vi.fn()
    const answers: { ok: () => void; no: (error: Error) => void }[] = []
    const send = vi.fn(
      () => new Promise<void>((ok, no) => answers.push({ ok, no })),
    )
    return { ticks: createTicks({ done, failed }), done, failed, answers, send }
  }

  it('sends one at a time, and the last press is what stays', async () => {
    const { ticks, done, answers, send } = setUp()
    ticks.press('a', true, send)
    ticks.press('a', false, send)
    ticks.press('a', true, send)
    ticks.press('a', false, send)
    ticks.press('b', true, send)
    expect(send.mock.calls).toEqual([[true], [true]])
    expect(ticks.read().get('a')).toBe(false)
    answers[0].ok()
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(3))
    expect(send).toHaveBeenLastCalledWith(false)
    answers[2].ok()
    await vi.waitFor(() => expect(done).toHaveBeenCalledWith('a', false))
    expect(done).toHaveBeenCalledTimes(1)
  })

  it('goes back after a failure, unless somebody has pressed again', async () => {
    const { ticks, failed, answers, send } = setUp()
    ticks.press('a', true, send)
    ticks.press('a', false, send)
    answers[0].no(new Error('first'))
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2))
    expect(failed).not.toHaveBeenCalled()
    answers[1].no(new Error('second'))
    await vi.waitFor(() => expect(failed).toHaveBeenCalledTimes(1))
    expect(ticks.read().has('a')).toBe(false)
  })
})
