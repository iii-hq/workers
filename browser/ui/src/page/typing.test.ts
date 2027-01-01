import type { ExtensionIii } from '@iii-dev/console-ui'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { LiveStream } from '../lib/live-stream'
import { streamPress } from './stream-input'
import { keyboardMode, takesKeyboard } from './TypingField'
import { compose, input, keyRoute, paste, pictureInput } from './typing'

function route(key: string, modifiers: Partial<KeyboardEvent> = {}) {
  return keyRoute({ key, getModifierState: () => false, ...modifiers } as KeyboardEvent)
}

function recorder() {
  const sent: string[] = []
  return { sent, text: (text: string) => sent.push(text), key: (key: string) => sent.push(key) }
}

describe('typing into a live tab', () => {
  it('takes what Option, AltGr and a dead key wrote, once', () => {
    const typing = recorder()
    for (const text of ['@', '#', '[']) {
      expect(route(text, { altKey: true })).toBe('shortcut')
      input(typing, { inputType: 'insertText', data: text } as InputEvent)
    }
    expect(route('@', { ctrlKey: true, altKey: true, getModifierState: () => true })).toBe('input')
    expect(route('Dead')).toBe('input')
    expect(route('Enter', { isComposing: true })).toBe('input')
    compose(typing, '', 'ê')
    input(typing, { inputType: 'insertCompositionText', data: 'ê' } as InputEvent)
    expect(typing.sent).toEqual(['@', '#', '[', 'ê'])
  })

  it('leaves console chords alone and reserves Shift+Escape', () => {
    expect(route('f', { ctrlKey: true })).toBe('shortcut')
    expect(route('l', { metaKey: true })).toBe('shortcut')
    expect(route('Escape', { shiftKey: true })).toBe('leave')
    for (const key of ['Enter', 'Tab', 'Escape', 'Backspace', 'ArrowLeft']) expect(route(key)).toBe('press')
  })

  it('pastes plain text as one edit', () => {
    const typing = recorder()
    const preventDefault = vi.fn()
    const clipboardData = {
      getData: (type: string) => (type === 'text/plain' ? 'one\ntwo' : ''),
    } as DataTransfer
    paste(typing, { clipboardData, preventDefault })
    expect(preventDefault).toHaveBeenCalledOnce()
    expect(typing.sent).toEqual(['one\ntwo'])
  })

  it('shows a phone composition as it grows and sends just the correction', () => {
    const typing = recorder()
    compose(typing, '', 'he')
    compose(typing, 'he', 'helo')
    compose(typing, 'helo', 'hello')
    compose(typing, 'hello', 'hello')
    compose(typing, 'e\u0301', '')
    input(typing, { inputType: 'deleteContentBackward', data: null } as InputEvent)
    input(typing, { inputType: 'insertLineBreak', data: null } as InputEvent)
    expect(typing.sent).toEqual(['he', 'lo', 'Backspace', 'lo', 'Backspace', 'Backspace', 'Enter'])
  })

  it('sends phone keys over video as a down and up pair', () => {
    const key = vi.fn()
    const stream = { key } as unknown as LiveStream
    streamPress(stream, 'Backspace')
    streamPress(stream, 'Enter')
    expect(key.mock.calls.map(([down, event, , text]) => [down, event.key, text])).toEqual([
      [true, 'Backspace', undefined],
      [false, 'Backspace', undefined],
      [true, 'Enter', '\r'],
      [false, 'Enter', undefined],
    ])
  })

  it('opens the touch keyboard for the person’s field in this tab only', () => {
    const event = { session_id: 'b1', rev: 3, field: { by: 'person', mode: 'email', secret_value: 'a' } }
    expect(keyboardMode(event, 'b1', 2)).toMatchObject({ rev: 3, mode: 'email' })
    expect(keyboardMode(event, 'b1', 4)).toBeUndefined()
    expect(keyboardMode(event, 'b2', 0)).toBeUndefined()
    for (const field of [null, { by: 'agent', mode: 'text' }, { by: 'person', mode: 'none' }]) {
      expect(keyboardMode({ ...event, field }, 'b1', 2)?.mode).toBe('none')
    }
  })

  it('opens it again for a tap on the field that has the focus already', () => {
    const field = { by: 'person', mode: 'email', rect: [10, 20, 100, 30] }
    const open = (change: object, point: { x: number; y: number } | null) =>
      takesKeyboard(keyboardMode({ session_id: 'b1', rev: 1, field: { ...field, ...change } }, 'b1', 0) ?? null, point)
    expect(open({}, { x: 10, y: 50 })).toBe(true)
    expect(open({}, { x: 111, y: 30 })).toBe(false)
    expect(open({}, null)).toBe(false)
    expect(open({ mode: 'none' }, { x: 20, y: 30 })).toBe(false)
    expect(open({ by: 'agent' }, { x: 20, y: 30 })).toBe(false)
    expect(open({ rect: undefined }, { x: 20, y: 30 })).toBe(false)
    expect(takesKeyboard(null, { x: 20, y: 30 })).toBe(false)
  })

  it('takes back only letters that a full field had taken', () => {
    const room = (field: object) =>
      keyboardMode({ session_id: 'b1', rev: 1, field: { by: 'person', mode: 'text', ...field } }, 'b1', 0)?.room
    expect(room({ max: 4, length: 1 })).toBe(3)
    expect(room({ max: 4, length: 4, selection: [1, 3] })).toBe(2)
    expect(room({ length: 4 })).toBe(Number.POSITIVE_INFINITY)
    const typing = recorder()
    compose(typing, '', 'abcdef', 4)
    compose(typing, 'abcdef', 'abcdeg', 4)
    expect(typing.sent).toEqual(['abcd'])
    compose(typing, 'abcdeg', 'abx', 4)
    expect(typing.sent).toEqual(['abcd', 'Backspace', 'Backspace', 'x'])
  })

  afterEach(() => vi.unstubAllGlobals())

  it('drops the keys behind a text that did not get through, and takes the next ones', async () => {
    vi.stubGlobal('window', globalThis)
    const call = vi.fn(async (_id: string, data: { text?: string }) => {
      if (data.text === 'x') throw new Error('gone')
    })
    const errors: unknown[] = []
    const run = (act: () => Promise<void>) => act().catch((error) => void errors.push(error))
    const typing = pictureInput({ call } as unknown as ExtensionIii, 'b1', run, vi.fn())
    typing.text('x')
    typing.key('Backspace')
    typing.key('Enter')
    await typing.flush()
    expect(call).toHaveBeenCalledOnce()
    expect(errors).toHaveLength(1)
    typing.text('y')
    typing.key('Enter')
    await typing.flush()
    expect(call.mock.calls.slice(1).map(([, data]) => data)).toEqual([
      expect.objectContaining({ text: 'y' }),
      expect.objectContaining({ key: 'Enter' }),
    ])
  })

  it('waits for the click, letters and each key, even over a slow connection', async () => {
    vi.stubGlobal('window', globalThis)
    let busy = false
    const call = vi.fn(async () => {
      expect(busy).toBe(false)
      busy = true
      await Promise.resolve()
      busy = false
    })
    const pending = vi.fn()
    const typing = pictureInput({ call } as unknown as ExtensionIii, 'b1', (act) => act(), pending)
    typing.click(1, 2)
    typing.text('ab')
    typing.text('c')
    typing.key('Backspace')
    typing.key('ArrowLeft')
    typing.text('@')
    typing.key('Enter')
    expect(pending).toHaveBeenLastCalledWith(true)
    await typing.flush()
    expect(pending).toHaveBeenLastCalledWith(false)
    const act = (data: object) => ['browser::act', { session_id: 'b1', by: 'person', ...data }]
    expect(call.mock.calls).toEqual([
      act({ action: 'click', x: 1, y: 2 }),
      act({ action: 'type', text: 'abc' }),
      act({ action: 'press', key: 'Backspace' }),
      act({ action: 'press', key: 'ArrowLeft' }),
      act({ action: 'type', text: '@' }),
      act({ action: 'press', key: 'Enter' }),
    ])
  })
})
