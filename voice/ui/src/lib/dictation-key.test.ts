import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  createDictationKeyGesture,
  DICTATION_KEY_HOLD_MS,
  type DictationKeyId,
  dictationKeyLabel,
  isDictationKey,
  parseDictationKey,
} from './dictation-key'

const key = (code: string, key: string, extra: Partial<KeyboardEventInit> = {}) => ({
  code,
  key,
  repeat: false,
  metaKey: false,
  ctrlKey: false,
  shiftKey: false,
  ...extra,
})
const rightOption = (extra: Partial<KeyboardEventInit> = {}) => key('AltRight', 'Alt', extra)

describe('isDictationKey', () => {
  it('matches the right Option key alone', () => {
    expect(isDictationKey(rightOption())).toBe(true)
    expect(isDictationKey(key('AltLeft', 'Alt'))).toBe(false)
    expect(isDictationKey(key('AltRight', 'AltGraph'))).toBe(false)
    expect(isDictationKey(rightOption({ ctrlKey: true }))).toBe(false)
    expect(isDictationKey(rightOption({ metaKey: true }))).toBe(false)
    expect(isDictationKey(key('Fn', 'Fn'))).toBe(false)
  })
})

describe('right Option gesture', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  const setup = () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn() }
    const gesture = createDictationKeyGesture(actions, {
      set: (fn, ms) => setTimeout(fn, ms) as unknown as number,
      clear: (id) => clearTimeout(id),
    })
    return { actions, gesture }
  }

  it('a quick tap toggles', () => {
    const { actions, gesture } = setup()
    gesture.keydown(rightOption())
    vi.advanceTimersByTime(100)
    gesture.keyup(rightOption())
    expect(actions.toggle).toHaveBeenCalledTimes(1)
    expect(actions.holdStart).not.toHaveBeenCalled()
  })

  it('holding talks until release', () => {
    const { actions, gesture } = setup()
    gesture.keydown(rightOption())
    gesture.keydown(rightOption({ repeat: true }))
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS)
    expect(actions.holdStart).toHaveBeenCalledTimes(1)
    gesture.keyup(rightOption())
    expect(actions.holdEnd).toHaveBeenCalledTimes(1)
    expect(actions.toggle).not.toHaveBeenCalled()
  })

  it('a ⌥ character or shortcut is not dictation', () => {
    const { actions, gesture } = setup()
    gesture.keydown(rightOption())
    gesture.keydown(key('KeyE', 'Dead'))
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS * 2)
    gesture.keyup(rightOption())
    expect(actions.toggle).not.toHaveBeenCalled()
    expect(actions.holdStart).not.toHaveBeenCalled()
  })

  it('losing focus mid-hold finishes the dictation', () => {
    const { actions, gesture } = setup()
    gesture.keydown(rightOption())
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS)
    gesture.blur()
    expect(actions.holdEnd).toHaveBeenCalledTimes(1)
    gesture.keyup(rightOption())
    expect(actions.holdEnd).toHaveBeenCalledTimes(1)
  })
})

describe('chosen dictation key', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('matches the chosen key alone, its own modifier flag included', () => {
    expect(isDictationKey(key('ControlRight', 'Control', { ctrlKey: true }), 'right_ctrl')).toBe(true)
    expect(isDictationKey(key('ShiftRight', 'Shift', { shiftKey: true }), 'right_shift')).toBe(true)
    expect(isDictationKey(key('MetaRight', 'Meta', { metaKey: true }), 'right_meta')).toBe(true)
    expect(isDictationKey(key('ControlLeft', 'Control', { ctrlKey: true }), 'right_ctrl')).toBe(false)
    expect(isDictationKey(key('ControlRight', 'Control', { ctrlKey: true, shiftKey: true }), 'right_ctrl')).toBe(false)
    expect(isDictationKey(rightOption(), 'right_ctrl')).toBe(false)
  })

  it('off matches nothing', () => {
    expect(isDictationKey(rightOption(), 'off')).toBe(false)
  })

  it('reads unknown stored values as the default', () => {
    expect(parseDictationKey('right_ctrl')).toBe('right_ctrl')
    expect(parseDictationKey('off')).toBe('off')
    expect(parseDictationKey('toString')).toBe('right_alt')
    expect(parseDictationKey(null)).toBe('right_alt')
  })

  it('names the key in the platform words', () => {
    expect(dictationKeyLabel('right_alt', true)).toBe('Right ⌥')
    expect(dictationKeyLabel('right_alt', false)).toBe('Right Alt')
    expect(dictationKeyLabel('right_meta', false)).toBe('Right Windows key')
  })

  it('follows a change of key without being rebuilt', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn() }
    let chosen: DictationKeyId = 'right_alt'
    const gesture = createDictationKeyGesture(actions, {
      set: (fn, ms) => setTimeout(fn, ms) as unknown as number,
      clear: (id) => clearTimeout(id),
    }, () => chosen)
    chosen = 'right_ctrl'
    gesture.keydown(rightOption())
    gesture.keyup(rightOption())
    expect(actions.toggle).not.toHaveBeenCalled()
    const ctrl = key('ControlRight', 'Control', { ctrlKey: true })
    gesture.keydown(ctrl)
    gesture.keyup(key('ControlRight', 'Control'))
    expect(actions.toggle).toHaveBeenCalledTimes(1)
    chosen = 'off'
    gesture.keydown(ctrl)
    gesture.keyup(ctrl)
    expect(actions.toggle).toHaveBeenCalledTimes(1)
  })

  const timers = {
    set: (fn: () => void, ms: number) => setTimeout(fn, ms) as unknown as number,
    clear: (id: number) => clearTimeout(id),
  }
  const ctrlDown = key('ControlRight', 'Control', { ctrlKey: true })
  const ctrlUp = key('ControlRight', 'Control')

  it('lets go of a held key when the choice changes mid-hold', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn() }
    let chosen: DictationKeyId = 'right_alt'
    const gesture = createDictationKeyGesture(actions, timers, () => chosen)
    gesture.keydown(rightOption())
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS)
    chosen = 'right_ctrl'
    gesture.keyup(rightOption())
    expect(actions.holdEnd).toHaveBeenCalledTimes(1)
  })

  it('a modifier click is not dictation', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn() }
    const gesture = createDictationKeyGesture(actions, timers, () => 'right_ctrl')
    gesture.keydown(ctrlDown)
    gesture.pointer()
    gesture.keyup(ctrlUp)
    expect(actions.toggle).not.toHaveBeenCalled()
  })

  it('a slow chord on a modifier throws its dictation away', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn(), holdCancel: vi.fn() }
    const gesture = createDictationKeyGesture(actions, timers, () => 'right_ctrl')
    gesture.keydown(ctrlDown)
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS)
    expect(actions.holdStart).toHaveBeenCalledTimes(1)
    gesture.keydown(key('KeyC', 'c', { ctrlKey: true }))
    gesture.keyup(ctrlUp)
    expect(actions.holdCancel).toHaveBeenCalledTimes(1)
    expect(actions.holdEnd).not.toHaveBeenCalled()
  })

  it('a click during a right Option hold throws its dictation away', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn(), holdCancel: vi.fn() }
    const gesture = createDictationKeyGesture(actions, timers)
    gesture.keydown(rightOption())
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS)
    gesture.pointer()
    gesture.keyup(rightOption())
    expect(actions.holdCancel).toHaveBeenCalledTimes(1)
    expect(actions.holdEnd).not.toHaveBeenCalled()
  })

  it('a press in progress starts nothing after teardown', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn() }
    const gesture = createDictationKeyGesture(actions, timers)
    gesture.keydown(rightOption())
    gesture.dispose()
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS * 2)
    gesture.keyup(rightOption())
    expect(actions.holdStart).not.toHaveBeenCalled()
    expect(actions.toggle).not.toHaveBeenCalled()
  })

  it('the right Option key keeps talking through another key', () => {
    const actions = { toggle: vi.fn(), holdStart: vi.fn(), holdEnd: vi.fn(), holdCancel: vi.fn() }
    const gesture = createDictationKeyGesture(actions, timers)
    gesture.keydown(rightOption())
    vi.advanceTimersByTime(DICTATION_KEY_HOLD_MS)
    gesture.keydown(key('KeyE', 'Dead'))
    gesture.keyup(rightOption())
    expect(actions.holdCancel).not.toHaveBeenCalled()
    expect(actions.holdEnd).toHaveBeenCalledTimes(1)
  })
})
