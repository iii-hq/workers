// @vitest-environment jsdom
import { act, memo } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { DEFAULT_APPEARANCE, writeAppearance } from '../appearance-prefs'
import { useShownThemes } from './chosen'
import { chooseThemes, offerColors } from './colors'

const host = document.createElement('div')
let root: ReturnType<typeof createRoot>
const drawn: ReturnType<typeof useShownThemes>[] = []
/** Nobody above draws it again: only the hook can. */
const Shown = memo(function Shown() {
  const shown = useShownThemes('dark')
  drawn.push(shown)
  return <p>{`${shown.chosen.id} of ${shown.themes.length}`}</p>
})

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<Shown />))
})
afterEach(() => {
  act(() => {
    root.unmount()
    chooseThemes({ light: 'iii', dark: 'iii' })
    writeAppearance(DEFAULT_APPEARANCE)
  })
  host.remove()
  drawn.length = 0
  localStorage.clear()
  vi.unstubAllGlobals()
})

it('is drawn again for a choice, for what a worker brings and for what an agent shows', () => {
  const [count] = /\d+/.exec(host.textContent ?? '') ?? []
  act(() => chooseThemes({ dark: 'ocean' }))
  expect(host.textContent).toBe(`ocean of ${count}`)
  let off = () => {}
  act(() => {
    off = offerColors({
      id: 'looks/dusk',
      name: 'Dusk',
      dark: { colors: { background: '#101820' } },
    })
  })
  expect(host.textContent).toBe(`ocean of ${Number(count) + 1}`)
  act(() => void writeAppearance({ agentLook: { id: 'iris' } }))
  expect(host.textContent).toBe(`iris of ${Number(count) + 1}`)
  act(off)
  expect(host.textContent).toBe(`iris of ${count}`)
})

it('is the same object while nothing in it changes', () => {
  act(() => void writeAppearance({ chatWidth: 'wide' }))
  act(() => root.render(<Shown key="again" />))
  expect(new Set(drawn).size).toBe(1)
})
