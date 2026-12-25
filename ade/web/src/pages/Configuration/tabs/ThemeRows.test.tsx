// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { ThemeRows } from './ThemeRows'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(() => {
  host = document.createElement('ul')
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<ThemeRows />))
})

afterEach(() => {
  act(() => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
  })
  host.remove()
  localStorage.clear()
})

const group = (name: string) =>
  host.querySelector<HTMLElement>(`[role="radiogroup"][aria-label="${name}"]`)
const chosen = (name: string) =>
  group(name)?.querySelector('[aria-checked="true"]')?.textContent

it("starts with iii's own look in both", () => {
  expect([chosen('Light theme'), chosen('Dark theme')]).toEqual(['iii', 'iii'])
})

it('chooses for one mode and leaves the other', () => {
  const cards = [...(group('Dark theme')?.querySelectorAll('button') ?? [])]
  act(() => cards.find((card) => card.textContent === 'Ember')?.click())
  expect(readAppearance()).toMatchObject({
    lightTheme: 'iii',
    darkTheme: 'ember',
  })
  expect(chosen('Dark theme')).toBe('Ember')
})

it('moves with the arrow keys, round at the ends, and keeps the focus', () => {
  const press = (key: string) =>
    act(() => {
      document.activeElement?.dispatchEvent(
        new KeyboardEvent('keydown', { key, bubbles: true }),
      )
    })
  act(() =>
    group('Light theme')?.querySelector<HTMLElement>('[tabindex="0"]')?.focus(),
  )
  press('ArrowRight')
  expect(chosen('Light theme')).toBe('Grove')
  press('ArrowLeft')
  press('ArrowLeft')
  expect(chosen('Light theme')).toBe('Iris')
  expect(document.activeElement?.textContent).toBe('Iris')
})

it("shows iii's own look for a theme that is gone", () => {
  act(() => void writeAppearance({ darkTheme: 'deleted-one' }))
  expect(chosen('Dark theme')).toBe('iii')
})
