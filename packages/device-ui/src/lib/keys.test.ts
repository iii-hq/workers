import { describe, expect, it } from 'vitest'
import { type KeyPress, pressed } from './keys'

const NAMED = { Tab: 'tab' }
const press = (key: string, code: string, held: Partial<KeyPress> = {}) =>
  pressed({ key, code, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...held }, NAMED)

describe('pressed', () => {
  it('keeps Shift in a shortcut, so that redo is not undo', () => {
    expect(press('z', 'KeyZ', { metaKey: true })).toEqual({ keys: ['cmd', 'z'] })
    expect(press('z', 'KeyZ', { metaKey: true, shiftKey: true })).toEqual({ keys: ['cmd', 'shift', 'z'] })
    expect(press('Z', 'KeyZ', { ctrlKey: true, shiftKey: true })).toEqual({ keys: ['ctrl', 'shift', 'z'] })
    expect(press('Ç', 'KeyC', { altKey: true, shiftKey: true })).toEqual({ keys: ['alt', 'shift', 'c'] })
  })

  it('sends what Shift writes as text', () => {
    expect(press('Z', 'KeyZ', { shiftKey: true })).toEqual({ text: 'Z' })
    expect(press('?', 'Slash', { shiftKey: true })).toEqual({ text: '?' })
  })

  it('sends named keys by name, and leaves the others alone', () => {
    expect(press('Tab', 'Tab', { shiftKey: true })).toEqual({ keys: ['shift', 'tab'] })
    expect(press('Shift', 'ShiftLeft', { shiftKey: true })).toBeNull()
    expect(press('F5', 'F5')).toBeNull()
  })
})
