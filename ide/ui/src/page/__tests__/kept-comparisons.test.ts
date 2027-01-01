import { expect, it } from 'vitest'
import { keepComparisons, withKeptComparisons } from '../kept-comparisons'
import { compareTarget, EMPTY_TABS, fileTarget, openPinned, persistedTabs } from '../tabs'

const files = openPinned(EMPTY_TABS, fileTarget('a.ts'))
const open = openPinned(files, compareTarget('refs/heads/feat/x', 'refs/heads/main'))

it('brings a comparison back with its pane, in front if it was, and once', () => {
  keepComparisons('p1', '/repo', open)
  expect(persistedTabs(open)).toHaveLength(1)
  expect(withKeptComparisons('p2', '/repo', files)).toBe(files)
  expect(withKeptComparisons('p1', '/repo', files)).toEqual(open)
  expect(withKeptComparisons('p1', '/repo', files)).toBe(files)
})

it('not on another folder, which is another repository', () => {
  keepComparisons('p1', '/repo', open)
  expect(withKeptComparisons('p1', '/other', files)).toBe(files)
  expect(withKeptComparisons('p1', '/repo', files)).toBe(files)
})
