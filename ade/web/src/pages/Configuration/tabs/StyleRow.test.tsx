// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { styleKind } from '@/lib/style/style-kind'
import { colorKinds } from '@/lib/theme/colors'
import { StyleRow } from './StyleRow'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement
beforeEach(() => {
  host = document.body.appendChild(document.createElement('ul'))
  root = createRoot(host)
  act(() => root.render(<StyleRow />))
})
afterEach(() => {
  act(() => {
    root.unmount()
    styleKind.choose(null)
    colorKinds.dark.choose(null)
  })
  host.remove()
  localStorage.clear()
})

const cards = () => [
  ...host.querySelectorAll<HTMLElement>('[role="radiogroup"] [role="radio"]'),
]
const chosen = () =>
  cards().find((card) => card.getAttribute('aria-checked') === 'true')
    ?.textContent

it("starts with iii's own and switches with a click or the arrow keys", () => {
  expect(cards().map((card) => card.textContent)).toEqual([
    'iii',
    'Calm',
    'T3 Code',
  ])
  expect(chosen()).toBe('iii')
  act(() => cards()[1].click())
  expect(chosen()).toBe('Calm')
  expect(host.textContent).toContain('Fewer frames and lines.')
  act(() => {
    cards()[1].focus()
    cards()[1].dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
    )
  })
  expect(chosen()).toBe('T3 Code')
  expect(document.activeElement).toBe(cards()[2])
})

it('names what the person chose for itself, and lets it follow', () => {
  const style = {
    key: 'ade:woods',
    title: 'Woods',
    description: 'Green.',
    colors: { dark: 'ade:grove' },
  }
  let off = () => {}
  act(() => {
    off = styleKind.offer({ ...style, style })
    colorKinds.dark.choose('ade:ember')
    styleKind.choose(style.key)
  })
  expect(host.textContent).toContain(
    'You chose the dark theme yourself, so it stays.',
  )
  act(() =>
    [...host.querySelectorAll('button')]
      .find((button) => button.textContent === 'Use the style there, too')
      ?.click(),
  )
  expect(colorKinds.dark.view().wanted).toBe('ade:grove')
  expect(host.textContent).not.toContain('yourself')
  act(() => off())
  expect(host.textContent).toContain('ade:woods isn’t running.')
})
