import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { AsSaid } from './as-said'

/** No DOM here: a field that types as a browser does. The chat's editor is checked in a real one. */
class Field {
  isConnected = true
  selectionStart = 0
  selectionEnd = 0
  constructor(public value: string) {}
  closest = () => null
  focus = () => { focused = this }
  setSelectionRange(from: number, to: number) { this.selectionStart = from; this.selectionEnd = to }
}
let focused: Field | null = null
const said = { text: 'Ask Mira.', raw: 'uh ask mira' }

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('window', globalThis)
  vi.stubGlobal('HTMLTextAreaElement', Field)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal('document', {
    execCommand: (_: string, __: boolean, text: string) => {
      const { value, selectionStart, selectionEnd } = focused!
      focused!.value = value.slice(0, selectionStart) + text + value.slice(selectionEnd)
      return true
    },
  })
})
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

const typedInto = (value: string) => {
  const field = new Field(value)
  const asSaid = new AsSaid()
  asSaid.begin(said, 'field', field as unknown as HTMLElement)
  return { field, asSaid }
}

it('swaps this dictation for its words and back, and leaves what was there alone', () => {
  const { field, asSaid } = typedInto('Ask Mira. Then: Ask Mira. ')
  asSaid.swap()
  expect(field.value).toBe('Ask Mira. Then: uh ask mira ')
  expect(asSaid.get()?.shown).toBe('raw')
  asSaid.swap()
  expect(field.value).toBe('Ask Mira. Then: Ask Mira. ')
  field.value = 'uh ask mira '
  vi.advanceTimersByTime(500)
  expect(asSaid.get()?.shown).toBe('raw')
})

it('is over once the text was edited, sent or followed by another dictation', () => {
  const { field, asSaid } = typedInto('Ask Mira. ')
  vi.advanceTimersByTime(5_000)
  expect(asSaid.get()).not.toBeNull()
  field.value = 'Ask Miro. '
  vi.advanceTimersByTime(500)
  expect(asSaid.get()).toBeNull()

  const sent = typedInto('Ask Mira. ')
  sent.field.value = ''
  sent.asSaid.swap()
  expect([sent.field.value, sent.asSaid.get()]).toEqual(['', null])

  const next = typedInto('Ask Mira. ')
  next.asSaid.end()
  vi.advanceTimersByTime(5_000)
  expect(next.asSaid.get()).toBeNull()
})

it('offers a copy where the text cannot be found again, for a while', () => {
  const editor = Object.assign(new Field('Ask Mira.'), { closest: () => ({}) })
  const asSaid = new AsSaid()
  asSaid.begin(said, 'field', editor as unknown as HTMLElement)
  expect(asSaid.get()?.element).toBeNull()
  asSaid.swap()
  expect(asSaid.get()?.shown).toBe('text')
  vi.advanceTimersByTime(15_000)
  expect(asSaid.get()).toBeNull()
})
