// @vitest-environment jsdom

import { readDiffPrefs, writeDiffPrefs } from '@iii-workers/editor-prefs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { followDiffColors } from '@/lib/diff-colors'
import { DiffsSection } from './DiffsSection'

let root: Root
let container: HTMLElement
let unfollow: () => void

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  unfollow = followDiffColors()
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await act(async () => root.render(<DiffsSection />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  unfollow()
  localStorage.clear()
  vi.unstubAllGlobals()
})

const control = (name: string) =>
  container.querySelector<HTMLElement>(`[aria-label="${name}"]`)

it('starts as diffs always looked', () => {
  expect(control('Diff layout')?.textContent).toContain('Stacked')
  expect(control('Diff colors')?.textContent).toContain('Red & green')
  expect(control('Hide whitespace changes')?.ariaChecked).toBe('false')
  expect(document.documentElement.dataset.diffColorScheme).toBeUndefined()
})

it('saves whether files start folded', async () => {
  const state = () => control('Default diff file state')?.textContent
  expect(state()).toContain('Expanded')
  await act(async () => control('Default diff file state')?.click())
  const choice = [
    ...document.querySelectorAll<HTMLElement>('[role=option]'),
  ].find(({ textContent }) => textContent === 'Collapsed')
  await act(async () => choice?.click())
  expect(readDiffPrefs().diffFilesCollapsed).toBe(true)
  expect(state()).toContain('Collapsed')
})

it('saves the whitespace switch for this device', async () => {
  await act(async () => control('Hide whitespace changes')?.click())
  expect(readDiffPrefs().diffIgnoreWhitespace).toBe(true)
})

it('follows a change made in a diff or in another tab, colours included', async () => {
  await act(async () => {
    writeDiffPrefs({ diffLayout: 'split', diffColorScheme: 'blue-orange' })
  })
  expect(control('Diff layout')?.textContent).toContain('Split')
  expect(document.documentElement.dataset.diffColorScheme).toBe('blue-orange')

  await act(async () => {
    localStorage.removeItem('iii::diff-prefs')
    window.dispatchEvent(
      new StorageEvent('storage', { key: 'iii::diff-prefs' }),
    )
  })
  expect(control('Diff layout')?.textContent).toContain('Stacked')
  expect(document.documentElement.dataset.diffColorScheme).toBeUndefined()
})

it('keeps a setting it doesn’t know, of a newer page', () => {
  localStorage.setItem('iii::diff-prefs', '{"newer":true}')
  writeDiffPrefs({ diffLayout: 'split' })
  expect(JSON.parse(localStorage.getItem('iii::diff-prefs') ?? '')).toEqual({
    newer: true,
    diffLayout: 'split',
  })
})
