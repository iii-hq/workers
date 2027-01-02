// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import {
  GENERAL_ANCHOR,
  generalSearchFields,
} from '../lib/general-settings-index'
import { AppearanceRows } from './AppearanceRows'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(() => {
  host = document.createElement('ul')
  document.body.append(host)
  root = createRoot(host)
  act(() =>
    root.render(
      <TooltipProvider delay={0}>
        <AppearanceRows />
      </TooltipProvider>,
    ),
  )
})

afterEach(() => {
  act(() => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
  })
  host.remove()
  localStorage.clear()
})

const reset = (label: string) =>
  host.querySelector<HTMLButtonElement>(`[aria-label="Reset ${label}"]`)

it('offers a reset only where something else is chosen', () => {
  expect(host.querySelectorAll('[aria-label^="Reset"]')).toHaveLength(0)
  act(() => writeAppearance({ chatWidth: 'wide', panelMs: 0 }))
  expect(reset('contrast')).toBeNull()
  expect(host.textContent).toContain('Off')

  act(() => reset('chat width')?.click())
  expect(readAppearance()).toEqual({ ...DEFAULT_APPEARANCE, panelMs: 0 })
  act(() => reset('panel animation')?.click())
  expect(readAppearance()).toEqual(DEFAULT_APPEARANCE)
})

it('is found by the settings search, each entry at its own row', () => {
  const anchors = generalSearchFields(false).map((field) => field.anchor)
  for (const anchor of [
    GENERAL_ANCHOR.contrast,
    GENERAL_ANCHOR.chatWidth,
    GENERAL_ANCHOR.panelSpeed,
    GENERAL_ANCHOR.menuOpacity,
    GENERAL_ANCHOR.math,
  ]) {
    expect(anchors).toContain(anchor)
    expect(host.querySelector(`#${anchor}`)).not.toBeNull()
  }
})

it('names the slider where the focus lands, and moves with the keyboard', () => {
  const slider = host.querySelector<HTMLInputElement>('input[type="range"]')
  expect(slider?.getAttribute('aria-label')).toBe('Panel animation')
  expect(slider?.getAttribute('aria-valuetext')).toBe('220 ms')
  const press = (key: string) =>
    act(() => {
      slider?.focus()
      slider?.dispatchEvent(
        new KeyboardEvent('keydown', { key, bubbles: true }),
      )
    })
  press('ArrowLeft')
  expect(readAppearance().panelMs).toBe(200)
  press('Home')
  expect(readAppearance().panelMs).toBe(0)
  expect(slider?.getAttribute('aria-valuetext')).toBe('Off')
})

it('says when quiet text can be hard to read, and forbids nothing', () => {
  expect(host.textContent).toContain('Solid')
  expect(host.textContent).not.toContain('hard to read')
  act(() => void writeAppearance({ menuOpacity: 40 }))
  expect(host.textContent).toContain('40 %')
  expect(host.textContent).toContain('quiet text can be hard to read')
  act(() => reset('menu opacity')?.click())
  expect(readAppearance().menuOpacity).toBe(100)
  expect(host.textContent).not.toContain('hard to read')
  // More contrast keeps them solid, so there is nothing to warn of.
  act(() => void writeAppearance({ menuOpacity: 40, contrast: 'more' }))
  expect(host.textContent).toContain('Menus are solid now')
  expect(host.textContent).not.toContain('hard to read')
})

it('draws formulas only once somebody turns them on', () => {
  const toggle = host.querySelector<HTMLElement>('[aria-label="Math formulas"]')
  expect(toggle?.getAttribute('aria-checked')).toBe('false')
  act(() => toggle?.click())
  expect(readAppearance().math).toBe(true)
  act(() => reset('math formulas')?.click())
  expect(readAppearance()).toEqual(DEFAULT_APPEARANCE)
})
