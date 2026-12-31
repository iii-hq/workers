// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'
import { limitLine } from './limit-line'
import { ThreadNow } from './ThreadNow'

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const press = vi.fn(async () => {})
const limit: LimitWaitEntry = {
  line: 'Usage limit reached. Carries on at 23:00',
  waits: true,
  untilMs: 1,
  actions: [
    { action: 'dont-wait', label: "Don't wait" },
    { action: 'try-now', label: 'Try now' },
  ],
  busy: false,
  error: null,
  press,
}
const show = (patch: Partial<LimitWaitEntry> = {}, readOnly = false) =>
  act(async () =>
    root.render(
      <ThreadNow
        attention={null}
        lines={[limitLine({ ...limit, ...patch }, readOnly)]}
      />,
    ),
  )
const buttons = () => [...host.querySelectorAll('button')]
const button = (name: string) =>
  buttons().find((one) => one.textContent === name)
const spoken = (role: string) =>
  host.querySelector(`[role="${role}"]`)?.textContent

it('says when the chat carries on, with what the person can do', async () => {
  await show()
  expect(spoken('status')).toBe('Usage limit reached. Carries on at 23:00')
  await act(async () => button('Try now')?.click())
  expect(press).toHaveBeenCalledExactlyOnceWith('try-now')

  // Until the harness has answered, a second press does nothing.
  button("Don't wait")?.focus()
  await show({ busy: true })
  expect(button('Try now')?.getAttribute('aria-disabled')).toBe('true')
  await act(async () => button('Try now')?.click())
  expect(press).toHaveBeenCalledOnce()

  // It answers: other buttons, and the keyboard keeps its place.
  await show({
    line: 'Usage limit reached. Back at 23:00',
    waits: false,
    actions: [{ action: 'carry-on', label: 'Carry on at 23:00' }],
    error: 'The harness did not answer.',
  })
  expect(document.activeElement).toBe(button('Carry on at 23:00'))
  expect(spoken('status')).toBe('Usage limit reached. Back at 23:00')
  expect(spoken('alert')).toBe('The harness did not answer.')
})

it('keeps the keyboard on what is left when the limit is back', async () => {
  await show()
  button('Try now')?.focus()
  await show({ actions: [{ action: 'try-now', label: 'Carry on' }] })
  expect(document.activeElement).toBe(button('Carry on'))
  // Also for somebody who is in another window meanwhile.
  await show()
  button('Try now')?.focus()
  await act(
    async () =>
      void button('Try now')?.dispatchEvent(
        new FocusEvent('focusout', { bubbles: true }),
      ),
  )
  await show({ actions: [{ action: 'try-now', label: 'Carry on' }] })
  expect(document.activeElement).toBe(button('Carry on'))
  // Whoever is somewhere else stays there.
  await show()
  button('Try now')?.focus()
  button('Try now')?.blur()
  await show({ actions: [{ action: 'try-now', label: 'Carry on' }] })
  expect(document.activeElement).toBe(document.body)
})

it('leaves the keyboard in the chat when the line goes', async () => {
  const chat = (line: boolean, patch: Partial<LimitWaitEntry> = {}) =>
    act(async () =>
      root.render(
        <section tabIndex={-1}>
          <ThreadNow
            attention={null}
            lines={line ? [limitLine({ ...limit, ...patch }, false)] : []}
          />
        </section>,
      ),
    )
  await chat(true)
  button('Try now')?.focus()
  await chat(false)
  expect(document.activeElement).toBe(host.querySelector('section'))
  // The line stays, with nothing left to press.
  await chat(true)
  button('Try now')?.focus()
  await chat(true, { actions: [] })
  expect(document.activeElement).toBe(host.querySelector('section'))
  // Not from somewhere else.
  await chat(true)
  ;(document.activeElement as HTMLElement).blur()
  await chat(false)
  expect(document.activeElement).toBe(document.body)
})

it('offers nothing where the chat is only read', async () => {
  await show({}, true)
  expect(spoken('status')).toContain('Carries on at 23:00')
  expect(buttons()).toEqual([])
})
