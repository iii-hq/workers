// @vitest-environment jsdom
import { expect, it } from 'vitest'
import { claimEscape } from './claim-escape'

const press = (init: KeyboardEventInit) =>
  new KeyboardEvent('keydown', { cancelable: true, ...init })

it('claims an Escape once', () => {
  const event = press({ key: 'Escape' })
  expect(claimEscape(event)).toBe(true)
  expect(event.defaultPrevented).toBe(true)
  expect(claimEscape(event)).toBe(false)
})

it.each([
  ['another key', { key: 'Enter' }],
  ['a composition', { key: 'Escape', isComposing: true }],
  ['a composition in Safari', { key: 'Escape', keyCode: 229 }],
])('leaves %s alone', (_name, init) => {
  const event = press(init)
  expect(claimEscape(event)).toBe(false)
  expect(event.defaultPrevented).toBe(false)
})
