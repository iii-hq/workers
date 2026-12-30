// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  type ComposerTypingGuard,
  useComposerTypingGuard,
} from './useComposerTypingGuard'

let root: Root
let guard: ComposerTypingGuard
let draws: number
const chatRef = { current: null as HTMLElement | null }
function Probe() {
  guard = useComposerTypingGuard(chatRef)
  draws += 1
  return null
}
const find = (selector: string) => {
  const found = document.querySelector(selector)
  if (!found) throw new Error(`no ${selector}`)
  return found
}
const fire = (selector: string, name: string, init: KeyboardEventInit = {}) =>
  act(async () => {
    const event = name.startsWith('key')
      ? new KeyboardEvent(name, { bubbles: true, ...init })
      : new Event(name, { bubbles: true })
    find(selector).dispatchEvent(event)
  })
const type = async () => {
  await fire('#field', 'focusin')
  await fire('#field', 'keydown', { key: 't' })
}
const arrive = (...ids: string[]) => act(async () => guard.onRequests(ids))
const pass = (ms: number) => act(async () => vi.advanceTimersByTime(ms))
const held = () => [...guard.held]

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  document.body.innerHTML = `
    <section data-chat-session-id="a"><footer>
      <div id="field" contenteditable="true">words</div><input id="file" type="file">
    </footer></section>
    <section data-chat-session-id="b"><footer>
      <div id="other" contenteditable="true"></div>
    </footer></section>`
  chatRef.current = document.querySelector('[data-chat-session-id="a"]')
  draws = 0
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('holds a question until the person pauses, and draws nothing at a letter', async () => {
  await type()
  await arrive('q')
  expect(held()).toEqual(['q'])
  await pass(1000)
  const before = draws
  await fire('#field', 'keydown', { key: 'x' })
  expect(draws).toBe(before)
  await pass(1400)
  expect(held()).toEqual(['q'])
  await pass(100)
  expect(held()).toEqual([])
  expect(guard.seen.has('q')).toBe(true)
})

// Prevents: the last letters of a message in the answer, in a chat just opened.
it('counts typing in a box that had the caret before anybody listened', async () => {
  await fire('#field', 'keydown', { key: 't' })
  await arrive('q')
  expect(held()).toEqual(['q'])
  await pass(1500)
  expect(held()).toEqual([])
})

it('is not kept up by typing in another chat, nor by the send key', async () => {
  await type()
  await fire('#other', 'keydown', { key: 'x' })
  await pass(1000)
  await fire('#field', 'keydown', { key: 'Enter' })
  await pass(500)
  await arrive('q')
  expect(held()).toEqual([])
})

it('lets go when told that the text is done with', async () => {
  await type()
  await arrive('q')
  await act(async () => guard.onSend())
  expect(held()).toEqual([])
  expect(guard.typingFor()).toBeLessThanOrEqual(0)
})

it('waits for a character and for a file dialog, however long they take', async () => {
  await type()
  await fire('#field', 'compositionstart')
  await arrive('q')
  await pass(9000)
  expect(held()).toEqual(['q'])
  await fire('#field', 'compositionend')
  await pass(1500)
  expect(held()).toEqual([])

  await type()
  await fire('#file', 'click')
  await fire('#field', 'focusout')
  await arrive('q2')
  await pass(9000)
  expect(held()).toEqual(['q2'])
  await fire('#file', 'cancel')
  await pass(1500)
  expect(held()).toEqual([])
})
