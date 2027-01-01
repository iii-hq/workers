import type { ExtensionIii } from '@iii-dev/console-ui'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { LiveStream } from '../lib/live-stream'
import { streamPress } from './stream-input'
import { keyboardMode } from './TypingField'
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
    expect(keyboardMode(event, 'b1', 2)).toEqual({ rev: 3, mode: 'email' })
    expect(keyboardMode(event, 'b1', 4)).toBeUndefined()
    expect(keyboardMode(event, 'b2', 0)).toBeUndefined()
    for (const field of [null, { by: 'agent', mode: 'text' }, { by: 'person', mode: 'none' }]) {
      expect(keyboardMode({ ...event, field }, 'b1', 2)?.mode).toBe('none')
    }
  })

  afterEach(() => vi.unstubAllGlobals())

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
