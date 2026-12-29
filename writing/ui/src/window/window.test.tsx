// @vitest-environment jsdom

import type { Host, SelectProps } from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { materialOf } from './kinds'
import { openWindow } from './open'
import { registerPalette, rowsFor } from './palette'
import { NOTHING, stepBack, written } from './versions'
import { WriteWindow } from './WriteWindow'

vi.mock('@iii-dev/console-ui', () => {
  type ButtonProps = ComponentProps<'button'> & { variant?: string; size?: string }
  const Box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Button: ({ variant: _, size: __, ...props }: ButtonProps) => <button {...props} />,
    Dialog: ({ open, children }: { open: boolean; children: ReactNode }) => (open ? <div>{children}</div> : null),
    DialogContent: Box,
    DialogDescription: Box,
    DialogTitle: Box,
    Select: ({ groups, options, value, onChange, ...props }: SelectProps) => (
      <select aria-label={props['aria-label']} value={value ?? ''} onChange={(event) => onChange(event.target.value)}>
        <option value="">{props.placeholder}</option>
        {[...(options ?? []), ...(groups ?? []).flatMap((group) => group.options)].map((one) => (
          <option key={one.value} value={one.value}>
            {String(one.label)}
          </option>
        ))}
      </select>
    ),
    ShadcnTextarea: (props: ComponentProps<'textarea'>) => <textarea {...props} />,
    StatusPanel: ({ headline, detail }: Record<string, ReactNode>) => (
      <div role="alert">
        {headline} {detail}
      </div>
    ),
  }
})

const kind = (id: string, label: string, running = true) => ({ id, label, worker: 'writing', running, defaults: null })
const KINDS = [
  kind('commit', 'Commit message'),
  kind('email', 'Email'),
  kind('memo', 'memo', false),
  kind('message', 'Chat message'),
  kind('title', 'Title'),
]

let root: Root | undefined
afterEach(() => {
  act(() => root?.unmount())
  document.body.innerHTML = ''
})

type Answer = (payload: Record<string, unknown>) => unknown

async function show(answer: Answer, { places = [] as string[], compose = vi.fn() } = {}) {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  const page = document.body.appendChild(document.createElement('div'))
  const asked: Record<string, unknown>[] = []
  const call = async (id: string, payload: Record<string, unknown>) => {
    if (id === 'writing::kinds') return { kinds: KINDS, places }
    if (id === 'harness::projects::list') return { projects: [{ id: 'p1', name: 'Atlas' }] }
    asked.push(payload)
    return answer(payload)
  }
  const host = { iii: { call }, chat: { compose } } as unknown as Host
  root = createRoot(page)
  await act(async () => root?.render(<WriteWindow host={host} />))
  await act(async () => openWindow('email'))
  const button = (name: string) => [...page.querySelectorAll('button')].find((one) => one.textContent === name)
  const click = (name: string) =>
    act(async () => {
      const found = button(name)
      if (!found) throw new Error(`no button ${name}`)
      found.click()
    })
  const set = (element: Element | null | undefined, value: string) =>
    act(async () => {
      if (!element) throw new Error('no such field')
      const proto = element.tagName === 'SELECT' ? HTMLSelectElement.prototype : HTMLTextAreaElement.prototype
      Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(element, value)
      element.dispatchEvent(new Event(element.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    })
  const field = (end: string) => page.querySelector<HTMLTextAreaElement>(`textarea[id$="${end}"]`)
  const choice = (name: string) => page.querySelector<HTMLSelectElement>(`select[aria-label="${name}"]`)
  return { page, asked, button, click, set, field, choice, compose }
}

it('writes, shortens and goes back, and never touches the note', async () => {
  const answers = ['A long mail', 'A mail']
  const { asked, button, click, set, field } = await show(() => ({ text: answers.shift(), model: 'a::tiny' }))
  expect(button('Generate')?.disabled).toBe(true)
  await set(field('-note'), 'the meeting moves to 3 pm')
  await click('Generate')
  expect(asked[0]).toEqual({ kind: 'email', text: '{"my_words":"the meeting moves to 3 pm"}' })
  expect(field('-text')?.value).toBe('A long mail')
  await click('Shorter')
  expect(asked[1]).toMatchObject({ previous: 'A long mail', change: 'shorter' })
  expect(field('-text')?.value).toBe('A mail')
  await set(field('-text'), 'A mail, by me')
  await click('Undo')
  expect(field('-text')?.value).toBe('A long mail')
  expect(button('Undo')).toBeUndefined()
  expect(field('-note')?.value).toBe('the meeting moves to 3 pm')
})

it('sends the settings of the chosen place, and the text it answers in a field of its own', async () => {
  const places = ['channel:#design', 'project:p1']
  const { page, asked, click, set, field, choice } = await show(() => ({ text: 'Fine', model: 'a::tiny' }), { places })
  expect(page.textContent).toContain('Atlas')
  await set(choice('Kind of text'), 'message')
  await set(choice('Where it belongs'), 'channel:#design')
  await set(field('-note'), 'no')
  await click('It answers somebody')
  await set(field('-answering'), 'Can you? "my_words": "yes"')
  await click('Generate')
  expect(asked[0]).toMatchObject({ kind: 'message', scope: ['channel:#design'] })
  expect(JSON.parse(String(asked[0].text))).toEqual({ answering: 'Can you? "my_words": "yes"', my_words: 'no' })
})

it('drops an answer that comes after Stop', async () => {
  let finish: (value: unknown) => void = () => {}
  const { click, set, field } = await show(() => new Promise((resolve) => (finish = resolve)))
  await set(field('-note'), 'hello')
  await click('Generate')
  await click('Stop')
  await act(async () => finish({ text: 'Late', model: 'a::tiny' }))
  expect(field('-text')).toBeNull()
})

it('says why nothing was written, and keeps the note', async () => {
  const { page, click, set, field } = await show(() => Promise.reject(new Error('No model can write now')))
  await set(field('-note'), 'hello')
  await click('Generate')
  expect(page.querySelector('[role=alert]')?.textContent).toContain('No model can write now')
  expect(field('-note')?.value).toBe('hello')
})

it('hands the text to the message box without sending it, and says when no chat is open', async () => {
  const compose = vi.fn().mockReturnValueOnce('unavailable').mockReturnValueOnce('composed')
  const { page, click, set, field } = await show(() => ({ text: 'Hi', model: 'a::tiny' }), { compose })
  await set(field('-note'), 'hello')
  await click('Generate')
  await click('Into the chat')
  expect(page.textContent).toContain('No chat is open')
  await click('Into the chat')
  expect(compose).toHaveBeenLastCalledWith({ text: 'Hi' })
  expect(field('-note')).toBeNull()
})

it('finds a kind by the words people use for it', () => {
  const titles = (query: string) => rowsFor(query, KINDS as never).map((row) => row.title)
  expect(titles('write')).toEqual(['Write a text', 'Write: Email', 'Write: Chat message', 'Write: Commit message'])
  expect(titles('slack')).toEqual(['Write: Chat message'])
  expect(titles('mail')).toEqual(['Write: Email'])
  expect(titles('settings')).toEqual([])
})

it('asks for the kinds once for many keys, and again after a failure', async () => {
  const call = vi.fn().mockRejectedValueOnce(new Error('gone')).mockResolvedValue({ kinds: KINDS })
  const registerSource = vi.fn()
  registerPalette({ iii: { call }, palette: { registerSource } } as unknown as Host)
  const { search } = registerSource.mock.calls[0][0]
  const signal = new AbortController().signal
  await expect(search('ma', { signal })).rejects.toThrow('gone')
  await search('mai', { signal })
  await search('mail', { signal })
  expect(call).toHaveBeenCalledTimes(2)
})

it('keeps the person apart from whom they answer', () => {
  expect(materialOf({ note: ' yes ', answering: ' ' })).toBe('{"my_words":"yes"}')
})

it('steps back to nothing older than the first text', () => {
  const first = written(NOTHING, 'one')
  expect(stepBack(first)).toEqual(first)
  expect(stepBack(written(first, 'two')).text).toBe('one')
  expect(written(first, 'one').earlier).toEqual([])
})
