// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { DEFAULT_APPEARANCE, writeAppearance } from '@/lib/appearance-prefs'
import { usePanelsAtOnce } from './use-panels-at-once'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

afterEach(() => {
  act(() => void writeAppearance(DEFAULT_APPEARANCE))
  localStorage.clear()
  vi.unstubAllGlobals()
})

function read(lessMotion: boolean): { now: () => boolean | undefined } {
  vi.stubGlobal('matchMedia', () => ({
    matches: lessMotion,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  let latest: boolean | undefined
  function Probe() {
    latest = usePanelsAtOnce()
    return null
  }
  act(() => createRoot(document.createElement('div')).render(<Probe />))
  return { now: () => latest }
}

it('is true at speed 0, at once and only there', () => {
  const panels = read(false)
  expect(panels.now()).toBe(false)
  act(() => void writeAppearance({ panelMs: 0 }))
  expect(panels.now()).toBe(true)
  act(() => void writeAppearance({ panelMs: 20 }))
  expect(panels.now()).toBe(false)
})

it('is true on a device that asks for less motion, whatever is chosen', () => {
  act(() => void writeAppearance({ panelMs: 400 }))
  expect(read(true).now()).toBe(true)
})
