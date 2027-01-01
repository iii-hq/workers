// @vitest-environment jsdom

import type { Host, SelectProps } from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { placeLabels } from './find'
import { openWindow } from './open'
import { registerPalette, rowsFor } from './palette'
import { NOTHING, step, typed, written } from './versions'
import { WriteWindow } from './WriteWindow'

const copyText = vi.hoisted(() => vi.fn())
vi.mock('@iii-dev/console-ui/format', () => ({ copyText, errorMessage: (error: Error) => error.message }))
vi.mock('@iii-dev/console-ui', () => {
  type ButtonProps = ComponentProps<'button'> & { variant?: string; size?: string }
  const Box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Button: ({ variant: _, size: __, ...props }: ButtonProps) => <button {...props} />,
    Dialog: ({ open, children }: { open: boolean; children: ReactNode }) => (open ? <div>{children}</div> : null),
    DialogContent: Box,
    DialogDescription: Box,
    DialogTitle: Box,
    Select: ({ options, value, disabled, onChange, ...props }: SelectProps) => (
      <select
        aria-label={props['aria-label']}
        value={value ?? ''}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value)}
      >
        <option value="">{props.placeholder}</option>
        {options?.map((one) => (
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

const kind = (id: string, label: string, running = true) => ({
  id,
  label,
  worker: 'llm-router',
  running,
  defaults: null,
})
const KINDS = [
  { ...kind('commit', 'Commit message'), worker: 'ide' },
  kind('email', 'Email'),
  kind('ticket', 'Ticket', false),
  kind('message', 'Chat message'),
  kind('title', 'Title'),
]

let root: Root | undefined
afterEach(() => {
  act(() => root?.unmount())
  document.body.innerHTML = ''
})

type Answer = (payload: Record<string, unknown>) => unknown

async function show(
  answer: Answer,
  {
    places = [] as string[],
    hasStyle = false,
    styleByScope = {} as Record<string, boolean>,
    compose = vi.fn(),
    chat = 'c1' as string | null,
  } = {},
) {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  const page = document.body.appendChild(document.createElement('div'))
  const asked: Record<string, unknown>[] = []
  const saved = { places }
  const call = async (id: string, payload: Record<string, unknown>) => {
    if (id === 'router::kinds') return { kinds: KINDS }
    if (id === 'router::writing-places') {
      return { scopes: saved.places, has_style: hasStyle, scope_has_style: styleByScope }
    }
    if (id === 'harness::projects::list') return { projects: [{ id: 'p1', name: 'Atlas' }] }
    if (id !== 'router::draft') throw new Error(`Unexpected call to ${id}`)
    asked.push(payload)
    return answer(payload)
  }
  const host = { iii: { call }, chat: { compose } } as unknown as Host
  root = createRoot(page)
  await act(async () => root?.render(<WriteWindow host={host} conversationId={chat} />))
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
  return { page, asked, saved, button, click, set, field, choice, compose }
}

it('writes, changes the text and steps through every version, and never touches the note', async () => {
  const answers = ['A long mail', 'A mail', 'Another mail']
  const { asked, button, click, set, field } = await show(() => ({ text: answers.shift(), model: 'a::tiny' }))
  expect(button('Generate')?.disabled).toBe(true)
  await set(field('-note'), 'the meeting moves to 3 pm')
  await click('Generate')
  expect(asked[0]).toEqual({ kind: 'email', text: 'the meeting moves to 3 pm' })
  expect(field('-text')?.value).toBe('A long mail')
  await click('Shorter')
  expect(asked[1]).toMatchObject({ previous: 'A long mail', change: 'shorter' })
  await set(field('-text'), 'A mail, by me')
  await click('Undo')
  expect(field('-text')?.value).toBe('A long mail')
  // Written anew after Undo: what the person had changed is still there.
  await click('Try again')
  expect(field('-text')?.value).toBe('Another mail')
  await click('Undo')
  expect(field('-text')?.value).toBe('A mail, by me')
  await click('Redo')
  expect(field('-text')?.value).toBe('Another mail')
  expect(field('-note')?.value).toBe('the meeting moves to 3 pm')
})

it('rewrites a pasted text, then the edited draft, and keeps every version', async () => {
  const answers = ['Hello Ada', 'Morning Ada', 'Hi', 'Hello']
  const { asked, button, click, set, field } = await show(() => ({ text: answers.shift(), model: 'a::tiny' }), {
    hasStyle: true,
  })
  expect(button('In my style')?.disabled).toBe(true)
  await set(field('-note'), 'Good morning Ada')
  await click('In my style')
  expect(asked[0]).toEqual({ kind: 'email', text: 'Good morning Ada', change: 'style' })
  await set(field('-text'), 'Morning, Ada')
  await click('In my style')
  expect(asked[1]).toMatchObject({ previous: 'Morning, Ada', change: 'style' })
  await click('Undo')
  expect(field('-text')?.value).toBe('Morning, Ada')
  await click('Redo')
  expect(field('-text')?.value).toBe('Morning Ada')
  await click('Shorter')
  expect(asked[2]).toMatchObject({ previous: 'Morning Ada', change: 'shorter' })
  await click('Try again')
  expect(asked[3]).toMatchObject({ previous: 'Hi', change: 'again' })
  expect(field('-note')?.value).toBe('Good morning Ada')
})

it('explains a missing style and sends no earlier draft to a different place', async () => {
  const places = ['channel:app', 'repo:ada/app']
  const styleByScope = { 'channel:app': true, 'repo:ada/app': false }
  const answer = () => ({ text: 'Private', model: 'a::tiny' })
  const { page, asked, button, click, set, field, choice } = await show(answer, { places, styleByScope })
  await set(field('-note'), 'Hello')
  expect(button('In my style')?.disabled).toBe(true)
  expect(page.textContent).toContain('add your style, an example or a word')
  await click('Generate')
  await set(choice('Whose settings count'), 'channel:app')
  expect(button('In my style')?.disabled).toBe(false)
  expect(page.textContent).not.toContain('add your style')
  await click('In my style')
  expect(asked[1]).toEqual({ kind: 'email', text: 'Hello', scope: ['channel:app'], change: 'style' })
  await set(choice('Whose settings count'), 'repo:ada/app')
  expect(button('In my style')?.disabled).toBe(true)
})

it('sends no earlier text along for another kind, another place or another note', async () => {
  const places = ['channel:#design']
  const { asked, button, click, set, field, choice } = await show(() => ({ text: 'Private', model: 'a::tiny' }), {
    places,
  })
  await set(field('-note'), 'private')
  await click('Generate')
  expect(button('Try again')).toBeDefined()
  for (const change of [
    () => set(choice('Kind of text'), 'message'),
    () => set(choice('Whose settings count'), 'channel:#design'),
    () => set(field('-note'), 'something else'),
  ]) {
    await change()
    expect(button('Shorter')).toBeUndefined()
    await click('Generate')
    expect(asked.at(-1)).not.toHaveProperty('previous')
  }
  // The text before is still there, and it can only be changed with its own fields.
  await click('Undo')
  expect(field('-text')?.value).toBe('Private')
  expect(button('Generate')).toBeDefined()
})

it('keeps the kind and the place while it writes', async () => {
  const { choice, click, set, field } = await show(() => new Promise(() => {}), { places: ['channel:#design'] })
  await set(field('-note'), 'hello')
  await click('Generate')
  expect(choice('Kind of text')?.disabled).toBe(true)
  expect(choice('Whose settings count')?.disabled).toBe(true)
})

it('sends whose settings count, and the text it answers apart from the note', async () => {
  const places = ['channel:#design', 'project:p1']
  const { page, asked, click, set, field, choice } = await show(() => ({ text: 'Fine', model: 'a::tiny' }), { places })
  expect(page.textContent).toContain('Atlas · Project')
  await set(choice('Kind of text'), 'message')
  await set(choice('Whose settings count'), 'channel:#design')
  await set(field('-note'), 'no')
  await click('It answers somebody')
  await set(field('-answering'), 'Can you?')
  await click('Generate')
  expect(asked).toEqual([{ kind: 'message', text: 'no', answering: 'Can you?', scope: ['channel:#design'] }])
})

it('forgets a place whose settings are gone', async () => {
  const { asked, saved, click, set, field, choice } = await show(() => ({ text: 'Fine', model: 'a::tiny' }), {
    places: ['channel:#design'],
  })
  await set(choice('Whose settings count'), 'channel:#design')
  saved.places = []
  await act(async () => openWindow(null))
  await set(field('-note'), 'hello')
  await click('Generate')
  expect(asked[0]).not.toHaveProperty('scope')
})

it('drops an answer that comes after Stop', async () => {
  let finish: (value: unknown) => void = () => {}
  const answer = () =>
    new Promise((resolve) => {
      finish = resolve
    })
  const { click, set, field } = await show(answer)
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

it('keeps the field when the person empties it', async () => {
  const { button, click, set, field } = await show(() => ({ text: 'Hi', model: 'a::tiny' }))
  await set(field('-note'), 'hello')
  await click('Generate')
  await set(field('-text'), '')
  expect(field('-text')).not.toBeNull()
  expect(button('Copy')).toBeUndefined()
})

it('hands the text to the open chat without sending it', async () => {
  const compose = vi.fn().mockReturnValueOnce('unavailable').mockReturnValueOnce('composed')
  const { page, click, set, field } = await show(() => ({ text: 'Hi', model: 'a::tiny' }), { compose })
  await set(field('-note'), 'hello')
  await click('Generate')
  await click('Into the chat')
  expect(page.textContent).toContain('No chat is open')
  await click('Into the chat')
  expect(compose).toHaveBeenLastCalledWith({ text: 'Hi', sessionId: 'c1' })
  expect(field('-note')).toBeNull()
})

it('gives the text to no chat when none is open', async () => {
  const compose = vi.fn()
  const { page, click, set, field } = await show(() => ({ text: 'Hi', model: 'a::tiny' }), { compose, chat: null })
  await set(field('-note'), 'hello')
  await click('Generate')
  await click('Into the chat')
  expect(compose).not.toHaveBeenCalled()
  expect(page.textContent).toContain('No chat is open')
})

it('says that it copied only while that text is on screen', async () => {
  copyText.mockResolvedValue(true)
  const answers = ['Long', 'Short']
  const { page, click, set, field } = await show(() => ({ text: answers.shift(), model: 'a::tiny' }))
  await set(field('-note'), 'hello')
  await click('Generate')
  await click('Copy')
  expect(copyText).toHaveBeenCalledWith('Long')
  expect(page.querySelector('[role=status]')?.textContent).toBe('Copied')
  await click('Shorter')
  expect(page.querySelector('[role=status]')?.textContent).toBe('Written by a::tiny')
})

it('finds a kind by the words people use for it', () => {
  const titles = (query: string) => rowsFor(query, KINDS as never).map((row) => row.title)
  expect(titles('write')).toEqual(['Write a text', 'Write: Email', 'Write: Chat message'])
  expect(titles('slack')).toEqual(['Write: Chat message'])
  expect(titles('mail')).toEqual(['Write: Email'])
  expect(titles('jira')).toEqual([])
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

it('tells places with the same name apart', () => {
  const projects = [
    { id: 'p1', name: 'design' },
    { id: 'p2', name: 'design' },
  ]
  const labels = placeLabels(['account:design', 'channel:design', 'project:p1', 'project:p2'], projects)
  expect(labels.map(({ label }) => label)).toEqual([
    'design · Account',
    'design · Channel',
    'design · Project (project:p1)',
    'design · Project (project:p2)',
  ])
})

it('steps no further than the first and the last version', () => {
  const from = { kind: 'email', note: 'n', answering: '' }
  const version = (text: string) => ({ text, from, model: 'a::tiny' })
  expect(step(NOTHING, -1)).toEqual(NOTHING)
  expect(step(NOTHING, 1)).toEqual(NOTHING)
  const two = written(written(NOTHING, version('one')), version('two'))
  expect(step(step(two, -1), -1).at).toBe(0)
  expect(step(two, 1).at).toBe(1)
  expect(typed(step(two, -1), 'mine').all.map(({ text }) => text)).toEqual(['mine', 'two'])
})
