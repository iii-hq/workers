// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { applyThemePreference } from '@/hooks/use-theme'
import { applyAppearance, DEFAULT_APPEARANCE } from './appearance-prefs'
import { changeColorsAtOnce } from './at-once'

const root = document.documentElement
const still = () => root.hasAttribute('data-colors-at-once')
let waiting: (() => void)[] = []
const frame = () => {
  const now = waiting
  waiting = []
  for (const run of now) run()
}

beforeEach(() => {
  waiting = []
  vi.stubGlobal('requestAnimationFrame', (run: () => void) => waiting.push(run))
})

afterEach(() => {
  frame()
  frame()
  vi.unstubAllGlobals()
  localStorage.clear()
})

it('holds transitions back until the new colors have been drawn', () => {
  changeColorsAtOnce(() => expect(still()).toBe(true))
  frame()
  expect(still()).toBe(true)
  frame()
  expect(still()).toBe(false)
})

it('waits for the last of two changes', () => {
  changeColorsAtOnce(() => {})
  frame()
  changeColorsAtOnce(() => {})
  frame()
  expect(still()).toBe(true)
  frame()
  expect(still()).toBe(false)
})

it('does so for the theme and the contrast, not for a width', () => {
  applyThemePreference(root.dataset.theme === 'dark' ? 'light' : 'dark')
  expect(still()).toBe(true)
  frame()
  frame()

  applyAppearance({ ...DEFAULT_APPEARANCE, contrast: 'more' })
  expect(still()).toBe(true)
  frame()
  frame()

  applyAppearance({
    ...DEFAULT_APPEARANCE,
    contrast: 'more',
    chatWidth: 'wide',
  })
  expect(still()).toBe(false)
  applyAppearance(DEFAULT_APPEARANCE)
})
