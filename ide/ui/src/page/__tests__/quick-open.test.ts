import { describe, expect, it } from 'vitest'
import {
  fuzzyMatchIndices,
  highlightSegments,
  inUseRows,
  isQuickOpenKey,
  normalizeQuickOpenQuery,
  QUICK_OPEN_SHORTCUT,
  quickOpenKeyLabel,
  quickOpenRow,
  rankQuickOpenRows,
  useScore,
  stepQuickOpenIndex,
  toQuickOpenRows,
} from '../quick-open'

const key = (overrides: Partial<Parameters<typeof isQuickOpenKey>[0]>) => ({
  key: 'p',
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...overrides,
})

describe('quick-open shortcut', () => {
  it('is Ctrl+P on a Mac and Alt+P elsewhere, never the browser print chord', () => {
    expect(QUICK_OPEN_SHORTCUT).toEqual({ mac: ['Ctrl+P'], other: ['Alt+P'] })
    expect(quickOpenKeyLabel('mac')).toBe('⌘P')
    expect(quickOpenKeyLabel('other')).toBe('Alt+P')
  })

  it('matches the chord for the platform only', () => {
    expect(isQuickOpenKey(key({ ctrlKey: true }), 'mac')).toBe(true)
    expect(isQuickOpenKey(key({ ctrlKey: true, key: 'P' }), 'mac')).toBe(true)
    expect(isQuickOpenKey(key({ metaKey: true }), 'mac')).toBe(true)
    expect(isQuickOpenKey(key({ metaKey: true, ctrlKey: true }), 'mac')).toBe(false)
    expect(isQuickOpenKey(key({ metaKey: true }), 'other')).toBe(false)
    expect(isQuickOpenKey(key({ ctrlKey: true, shiftKey: true }), 'mac')).toBe(false)
    expect(isQuickOpenKey(key({ altKey: true }), 'mac')).toBe(false)
    expect(isQuickOpenKey(key({ altKey: true }), 'other')).toBe(true)
    expect(isQuickOpenKey(key({ ctrlKey: true }), 'other')).toBe(false)
    expect(isQuickOpenKey(key({ ctrlKey: true, key: 'o' }), 'mac')).toBe(false)
  })
})

describe('normalizeQuickOpenQuery', () => {
  it('drops whitespace and lowercases', () => {
    expect(normalizeQuickOpenQuery('  Files Tab ')).toBe('filestab')
    expect(normalizeQuickOpenQuery('')).toBe('')
  })
})

describe('fuzzyMatchIndices', () => {
  it('prefers the query inside the file name', () => {
    expect(fuzzyMatchIndices('index', 'shell/ui/src/page/index.tsx')).toEqual([18, 19, 20, 21, 22])
  })

  it('then the query anywhere in the path', () => {
    expect(fuzzyMatchIndices('ui/src', 'shell/ui/src/page/index.tsx')).toEqual([6, 7, 8, 9, 10, 11])
  })

  it('then the first subsequence, the way the worker scores it', () => {
    expect(fuzzyMatchIndices('ptofolder', 'path/to/folder')).toEqual([0, 2, 6, 8, 9, 10, 11, 12, 13])
  })

  it('ignores case and whitespace in the query', () => {
    expect(fuzzyMatchIndices('Files Tab', 'ui/src/page/FilesTab.tsx')).toEqual([12, 13, 14, 15, 16, 17, 18, 19])
  })

  it('is empty for a listing and null when nothing matches', () => {
    expect(fuzzyMatchIndices('', 'a/b.ts')).toEqual([])
    expect(fuzzyMatchIndices('zzz', 'a/b.ts')).toBeNull()
  })

  it('counts code points so non-BMP names stay aligned', () => {
    expect(fuzzyMatchIndices('b', '\u{1F600}/b.ts')).toEqual([2])
  })
})

describe('highlightSegments', () => {
  it('merges adjacent hits into runs relative to an offset', () => {
    const indices = fuzzyMatchIndices('ptofolder', 'path/to/folder')
    expect(highlightSegments('folder', indices, 8)).toEqual([{ text: 'folder', hit: true }])
    expect(highlightSegments('path/to', indices, 0)).toEqual([
      { text: 'p', hit: true },
      { text: 'a', hit: false },
      { text: 't', hit: true },
      { text: 'h/t', hit: false },
      { text: 'o', hit: true },
    ])
  })

  it('is one plain run without indices', () => {
    expect(highlightSegments('abc', null)).toEqual([{ text: 'abc', hit: false }])
    expect(highlightSegments('', [0])).toEqual([])
  })
})

describe('rows', () => {
  it('splits name and folder and knows where the name starts', () => {
    const row = quickOpenRow('path/to/folder', 'ptofolder')
    expect(row).toMatchObject({ name: 'folder', dir: 'path/to', nameOffset: 8 })
    expect(quickOpenRow('README.md', 're')).toMatchObject({ dir: '', nameOffset: 0 })
  })

  it('marks a name in either spelling, and opens it as it is on the disk', () => {
    const [composed, decomposed] = ['\u{dc}bersicht.pdf', 'U\u{308}bersicht.pdf']
    for (const typed of [composed, decomposed, 'ubersicht.pdf']) {
      const row = quickOpenRow(`docs/${decomposed}`, typed)
      expect(row).toMatchObject({ rel: `docs/${decomposed}`, shown: `docs/${composed}`, name: composed, nameOffset: 5 })
      expect(row.indices).toEqual(Array.from(composed, (_, i) => 5 + i))
      const other = quickOpenRow('docs/a.pdf', typed)
      expect(fuzzyMatchIndices('\u{fc}ber', 'uber.pdf')).toBeNull()
      expect(fuzzyMatchIndices('uber', 'umbau/bericht/\u{dc}ber.pdf')).toEqual([14, 15, 16, 17])
      expect(rankQuickOpenRows([other, row], normalizeQuickOpenQuery(typed), {}, 0)[0]).toBe(row)
    }
  })

  it('keeps files only, root-relative, deduplicated, up to the limit', () => {
    const rows = toQuickOpenRows(
      '/repo',
      [
        { path: '/repo/src', kind: 'dir' },
        { path: '/repo/src/a.ts', kind: 'file' },
        { path: '/repo/src/a.ts', kind: 'file' },
        { path: '/repo/b.ts' },
        { path: '/repo/c.ts' },
      ],
      'ts',
      2,
    )
    expect(rows.map((row) => row.rel)).toEqual(['src/a.ts', 'b.ts'])
  })
})

describe('stepQuickOpenIndex', () => {
  it('wraps and enters from nothing at either end', () => {
    expect(stepQuickOpenIndex(-1, 1, 3)).toBe(0)
    expect(stepQuickOpenIndex(-1, -1, 3)).toBe(2)
    expect(stepQuickOpenIndex(2, 1, 3)).toBe(0)
    expect(stepQuickOpenIndex(0, -1, 3)).toBe(2)
    expect(stepQuickOpenIndex(0, 1, 0)).toBe(-1)
  })
})

describe('ranking by use', () => {
  const now = Date.UTC(2026, 9, 27)
  const day = 86_400_000
  const rows = ['docs/readme.md', 'src/app.ts', 'src/apply.ts', 'lib/zap.ts'].map((rel) => quickOpenRow(rel, ''))

  it('fades opens by age, halving each week', () => {
    expect(useScore({ count: 4, last: now }, now)).toBe(4)
    expect(useScore({ count: 4, last: now - 7 * day }, now)).toBeCloseTo(2)
    expect(useScore(undefined, now)).toBe(0)
  })

  it('pulls a name that starts with the query, then files in use, ahead of the fuzzy order', () => {
    const ranked = rankQuickOpenRows(rows, 'app', {}, now).map((row) => row.rel)
    expect(ranked.slice(0, 2)).toEqual(['src/app.ts', 'src/apply.ts'])
    const used = rankQuickOpenRows(rows, 'a', { 'lib/zap.ts': { count: 30, last: now } }, now).map((row) => row.rel)
    expect(used[0]).toBe('lib/zap.ts')
  })

  it('lists the files in use for an empty query, the one just left first', () => {
    const uses = { 'a.ts': { count: 1, last: now }, 'b.ts': { count: 9, last: now }, 'old.ts': { count: 1, last: now - 400 * day } }
    expect(inUseRows(uses, ['a.ts'], now, 5).map((row) => row.rel)).toEqual(['a.ts', 'b.ts'])
  })
})
