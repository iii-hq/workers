// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createHeldKeys, HELD_MS } from './held-keys'

type Keys = Partial<
  Pick<KeyboardEvent, 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>
>
let heard: ReturnType<typeof vi.fn<() => void>>
let stop: () => void
const start = (platform: 'mac' | 'other') => {
  const held = createHeldKeys(window, platform)
  heard = vi.fn<() => void>()
  stop = held.subscribe(heard)
  return held
}
const press = (keys: Keys, target: EventTarget = window) =>
  target.dispatchEvent(new KeyboardEvent('keydown', { ...keys, bubbles: true }))

beforeEach(() => void vi.useFakeTimers())
afterEach(() => {
  stop()
  vi.useRealTimers()
  document.body.replaceChildren()
})

it('shows them after a moment, for these keys alone, until one is let go', () => {
  const held = start('other')
  press({ altKey: true })
  press({ altKey: true, shiftKey: true })
  vi.advanceTimersByTime(HELD_MS - 1)
  expect(held.isShown()).toBe(false)
  vi.advanceTimersByTime(1)
  expect(held.isShown()).toBe(true)
  press({ altKey: true, shiftKey: true, ctrlKey: true })
  expect(held.isShown()).toBe(false)
  expect(heard).toHaveBeenCalledTimes(2)
})

it('has the other keys on a Mac', () => {
  const held = start('mac')
  press({ altKey: true, shiftKey: true })
  vi.advanceTimersByTime(HELD_MS)
  expect(held.isShown()).toBe(false)
  press({ ctrlKey: true, shiftKey: true })
  vi.advanceTimersByTime(HELD_MS)
  expect(held.isShown()).toBe(true)
})

it('says nothing for a quick press, behind a dialog, or once the window is left', () => {
  const held = start('other')
  const both = { altKey: true, shiftKey: true }
  press(both)
  window.dispatchEvent(new KeyboardEvent('keyup'))
  vi.advanceTimersByTime(HELD_MS)
  const dialog = document.body.appendChild(document.createElement('div'))
  dialog.setAttribute('role', 'dialog')
  press(both, dialog)
  vi.advanceTimersByTime(HELD_MS)
  expect(heard).not.toHaveBeenCalled()
  press(both)
  vi.advanceTimersByTime(HELD_MS)
  window.dispatchEvent(new Event('blur'))
  expect(held.isShown()).toBe(false)
})
