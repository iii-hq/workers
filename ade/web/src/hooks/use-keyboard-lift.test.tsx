// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { useKeyboardLift } from './use-keyboard-lift'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

function Sheet() {
  const ref = useRef<HTMLDivElement>(null)
  useKeyboardLift(ref)
  return <div ref={ref} data-sheet="" />
}

/** A phone 664px high, and what is left of it above the keyboard. */
function phone(matches = true) {
  const viewport = Object.assign(new EventTarget(), {
    height: 664,
    offsetTop: 0,
    scale: 1,
  })
  vi.stubGlobal('visualViewport', viewport)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  vi.spyOn(document.documentElement, 'clientHeight', 'get').mockReturnValue(664)
  return (height: number, scale = 1) =>
    act(() => {
      Object.assign(viewport, { height, scale })
      viewport.dispatchEvent(new Event('resize'))
    })
}

let root: Root
const mount = () => {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  act(() => root.render(<Sheet />))
  return document.querySelector('[data-sheet]') as HTMLElement
}

afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  vi.restoreAllMocks()
})

it('rises by what the keyboard covers, and comes down with it', () => {
  const resize = phone()
  const sheet = mount()
  expect(sheet.style.bottom).toBe('')
  resize(364)
  expect(sheet.style.bottom).toBe('300px')
  expect(sheet.style.maxHeight).toBe('352px')
  resize(664)
  expect(sheet.style.bottom).toBe('')
  expect(sheet.style.maxHeight).toBe('')
})

it('stays where it is under a pinch zoom, and on a wide window', () => {
  let resize = phone()
  const zoomed = mount()
  resize(332, 2)
  expect(zoomed.style.bottom).toBe('')
  act(() => root.unmount())
  document.body.replaceChildren()

  resize = phone(false)
  const wide = mount()
  resize(364)
  expect(wide.style.bottom).toBe('')
})
