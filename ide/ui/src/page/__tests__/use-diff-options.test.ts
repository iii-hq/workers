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

  it('follows the setting, and keeps what this pane chose about whitespace', () => {
    const prefs = { ...DEFAULT_DIFF_PREFS, diffLayout: 'split' as const, diffIgnoreWhitespace: true }
    expect(mergeDiffOptions({}, prefs)).toMatchObject({ diffStyle: 'split', hideWhitespace: true })
    expect(mergeDiffOptions({ hideWhitespace: false }, prefs)).toMatchObject({ hideWhitespace: false })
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

  it('keeps "whitespace shown" where a pane chose it', () => {
    expect(restoredDiffOptions({ hideWhitespace: false })).toEqual({ hideWhitespace: false })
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
