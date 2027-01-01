import type { ExtensionIii } from '@iii-dev/console-ui'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { LiveStream } from '../lib/live-stream'
import { streamPress } from './stream-input'
import { keyboardMode, takesKeyboard } from './TypingField'
import { compose, composition, input, keyRoute, paste, pictureInput } from './typing'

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

  it('knows which field takes only so many letters', () => {
    const limited = (field: object) =>
      keyboardMode({ session_id: 'b1', rev: 1, field: { by: 'person', mode: 'text', ...field } }, 'b1', 0)?.limited
    expect(limited({ max: 4, length: 1 })).toBe(true)
    expect(limited({ max: null })).toBe(false)
    expect(limited({})).toBe(false)
  })

  it('leaves out the rest of a word once a part of it failed, but follows it to another connection', () => {
    let place = 1
    const pictures = { ...recorder(), place: () => place }
    const video = { ...recorder(), place: () => 'video' }
    const write = composition(pictures)
    write(pictures, 'he')
    write(pictures, 'ha')
    write(video, 'hat')
    expect(pictures.sent).toEqual(['he', 'Backspace', 'a'])
    expect(video.sent).toEqual(['t'])
    const failed = composition(pictures)
    failed(pictures, 'x')
    place = 2
    failed(pictures, 'y')
    failed(video, 'y')
    expect(pictures.sent.slice(3)).toEqual(['x'])
    expect(video.sent).toEqual(['t'])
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

  const settled = () => new Promise((done) => setTimeout(done))

  /** A line whose first text fails only when told so. */
  function slow() {
    vi.stubGlobal('window', globalThis)
    let fail = () => {}
    const sent: unknown[] = []
    const call = async (_id: string, data: { text?: string; key?: string; x?: number }) => {
      sent.push(data.text ?? data.key ?? data.x)
      if (data.text === 'lost')
        await new Promise((_, reject) => {
          fail = () => reject(new Error('gone'))
        })
    }
    const pending = vi.fn()
    const run = (act: () => Promise<void>) => act().catch(() => {})
    const typing = pictureInput({ call } as unknown as ExtensionIii, 'b1', run, pending)
    typing.text('lost')
    void typing.flush()
    return { typing, sent, pending, fail: () => fail() }
  }

  it('types behind a click into what was clicked, also when the text before it failed', async () => {
    const { typing, sent, fail } = slow()
    typing.click(7, 7)
    typing.text('x')
    await settled()
    fail()
    await typing.flush()
    expect(sent).toEqual(['lost', 7, 'x'])
  })

  it('leaves out what was written before the failure was known, and is ready again', async () => {
    const { typing, sent, pending, fail } = slow()
    typing.text('x')
    await settled()
    fail()
    await settled()
    typing.text('y')
    await typing.flush()
    expect(sent).toEqual(['lost', 'y'])
    expect(pending).toHaveBeenLastCalledWith(false)
  })

  it('leaves out a word whose click failed before it was finished', async () => {
    vi.stubGlobal('window', globalThis)
    const sent: unknown[] = []
    const call = async (_id: string, data: { text?: string; x?: number }) => {
      sent.push(data.text ?? data.x)
      if (data.x) throw new Error('gone')
    }
    const run = (act: () => Promise<void>) => act().catch(() => {})
    const typing = pictureInput({ call } as unknown as ExtensionIii, 'b1', run, vi.fn())
    typing.click(7, 7)
    const write = composition(typing)
    await typing.flush()
    write(typing, 'word')
    await typing.flush()
    expect(sent).toEqual([7])
  })

  it('corrects no letter of before when a composed one failed', async () => {
    const { typing, sent, fail } = slow()
    const write = composition(typing)
    write(typing, 'x')
    await settled()
    fail()
    await settled()
    write(typing, 'y')
    await typing.flush()
    expect(sent).toEqual(['lost'])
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
