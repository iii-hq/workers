import { DEFAULT_DIFF_PREFS, readDiffPrefs, withoutWhitespace, writeDiffPrefs } from '@iii-workers/editor-prefs'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mergeDiffOptions, restoredDiffOptions } from '../use-diff-options'

const stored = new Map<string, string>()
beforeEach(() => {
  stored.clear()
  vi.stubGlobal('window', {
    localStorage: {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => stored.set(key, value),
    },
    dispatchEvent: () => true,
  })
  return () => vi.unstubAllGlobals()
})

describe('a pane’s diff options', () => {
  it('shows a diff as before while nothing is chosen', () => {
    expect(mergeDiffOptions({}, readDiffPrefs())).toEqual({
      diffStyle: 'unified',
      wordWrap: true,
      wordDiffs: true,
      hideWhitespace: false,
      expandUnchanged: false,
    })
  })

  it('follows the setting, and what this pane chose about whitespace until that changes', () => {
    const prefs = { ...DEFAULT_DIFF_PREFS, diffLayout: 'split' as const, diffIgnoreWhitespace: true }
    expect(mergeDiffOptions({}, prefs)).toMatchObject({ diffStyle: 'split', hideWhitespace: true })
    const own = { hide: false, setting: true }
    expect(mergeDiffOptions({}, prefs, own)).toMatchObject({ hideWhitespace: false })
    // Hidden here once, and turned off in Settings since: nothing is hidden.
    const hidden = { hide: true, setting: true }
    const off = { ...prefs, diffIgnoreWhitespace: false }
    expect(mergeDiffOptions({}, off, hidden)).toMatchObject({ hideWhitespace: false })
  })

  it('makes an old pane’s split view the setting, once', () => {
    const old = { diffStyle: 'split' as const, wordWrap: false, hideWhitespace: false }
    expect(restoredDiffOptions(old)).toEqual({ wordWrap: false })
    expect(readDiffPrefs().diffLayout).toBe('split')

    writeDiffPrefs({ diffLayout: 'stacked' })
    restoredDiffOptions(old)
    expect(readDiffPrefs().diffLayout).toBe('stacked')
  })

  it('takes it over too where only other colours were chosen', () => {
    writeDiffPrefs({ diffColorScheme: 'blue-orange' })
    restoredDiffOptions({ diffStyle: 'split' })
    expect(readDiffPrefs()).toMatchObject({ diffLayout: 'split', diffColorScheme: 'blue-orange' })
  })

  it('hides nothing out of what an old pane stored', () => {
    expect(restoredDiffOptions({ hideWhitespace: true, wordDiffs: false })).toEqual({ wordDiffs: false })
  })
})

describe('the stored settings', () => {
  it('fall back field by field', () => {
    stored.set('iii::diff-prefs', '{"diffLayout":"sideways","diffColorScheme":"blue-orange"}')
    expect(readDiffPrefs()).toEqual({ ...DEFAULT_DIFF_PREFS, diffColorScheme: 'blue-orange' })
    for (const broken of ['', 'null', '7', '{'] as const) {
      stored.set('iii::diff-prefs', broken)
      expect(readDiffPrefs()).toEqual(DEFAULT_DIFF_PREFS)
    }
  })
})

it('ignores the whitespace git diff -w ignores, and no other', () => {
  expect(withoutWhitespace('\tfoo( a,\tb ) \r')).toBe('foo(a,b)')
  expect(withoutWhitespace('\uFEFFa\u00A0b')).toBe('\uFEFFa\u00A0b')
})
