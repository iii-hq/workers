// @vitest-environment jsdom

import type { ExtensionIii } from '@iii-dev/console-ui'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Ask } from '../lib/questions'
import { UNREAD_MS } from './HandoffBar'
import { QuestionLayer } from './QuestionLayer'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ variant: _, size: __, ...props }: ComponentProps<'button'> & { variant?: string; size?: string }) => (
    <button {...props} />
  ),
  Card: (props: ComponentProps<'div'>) => <div {...props} />,
  ShadcnProgress: () => null,
}))

const ask = (kind: Ask['kind'], more: Partial<Ask> = {}): Ask => ({
  id: 'q1',
  site: 'shop.example',
  kind,
  ...more,
})
const one = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector) as T
const field = () => one<HTMLInputElement>('.br-ui-ask-input')
const button = (text: string) => [...document.querySelectorAll('button')].find((item) => item.textContent === text)!
const click = (name: string) => act(async () => button(name).click())
const pressEscape = () => act(async () => {
  document.activeElement?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
})
let now: number
const read = () => {
  now += UNREAD_MS + 1
}

let root: Root
let asks: Ask[]
let event: (payload: unknown) => void
let connection: (state: string) => void
const observe = vi.fn(() => vi.fn())
const call = vi.fn(async (_fn: string, _payload: Record<string, unknown>): Promise<unknown> => ({}))
const iii = {
  call,
  observe,
  browserId: 'console-a',
  on: (_fn: string, receive: typeof event) => {
    event = receive
    return () => {}
  },
  addConnectionStateListener: (listen: typeof connection) => {
    connection = listen
    listen('connected')
    return () => {}
  },
} as unknown as ExtensionIii
const tab = { session_id: 'tab', by: 'person' }
const answer = (secret_answer: unknown, ask_id = 'q1') => [
  'browser::ask::answer', { ...tab, ask_id, secret_answer },
]
const sent = () => call.mock.calls.filter(([fn]) => fn !== 'browser::ask::get')
const show = (...next: Ask[]) => {
  asks = next
  act(() => event({ session_id: 'tab', asks }))
  read()
}
const mount = () => act(async () => {
  root.render(<QuestionLayer iii={iii} sessionId="tab" />)
})

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  now = 0
  const clock = Date.now
  vi.spyOn(Date, 'now').mockImplementation(() => clock() + now)
  asks = []
  observe.mockClear()
  call.mockReset().mockImplementation(async (fn) => fn === 'browser::ask::get' ? { session_id: 'tab', asks } : { ok: true })
  document.body.innerHTML = '<textarea></textarea><div class="br-ui-browser"><button class="br-ui-vp">View</button><div id="root"></div></div>'
  root = createRoot(one('#root'))
  one('.br-ui-vp').focus()
})
afterEach(() => {
  act(() => root.unmount())
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('watches only this tab, reads on entry and returns focus after Escape', async () => {
  asks = [ask('confirm', { message: 'Continue?' })]
  await mount()
  expect(observe).toHaveBeenCalledWith(
    { function_id: 'browser::on-ask-event', args: { session_id: 'tab' } },
    expect.stringMatching(/^iii::browser-ui::asks::.+::console-a$/),
    { max_in_flight: 1 },
  )
  expect(call.mock.calls).toEqual([['browser::ask::get', tab]])
  const card = one('[role=alertdialog]')
  expect(document.getElementById(card.getAttribute('aria-labelledby')!)?.textContent).toContain('shop.example')
  expect(card.textContent).toContain('Continue?')
  expect(document.activeElement).toBe(button('Cancel'))
  read()
  await pressEscape()
  expect(sent()).toEqual([answer({ ok: false })])
  expect(document.activeElement).toBe(one('.br-ui-vp'))
})

it('shows the newest question and ignores both a stale read and a different tab', async () => {
  let finish!: (value: unknown) => void
  call.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
  await mount()
  show(ask('alert'), ask('leave', { id: 'q2' }))
  act(() => event({ session_id: 'other', asks: [] }))
  await act(async () => finish({ session_id: 'tab', asks: [] }))
  expect(document.activeElement).toBe(button('Stay'))
  // It showed only once the read was back, and takes no click in its first moment.
  await click('Leave')
  expect(sent()).toEqual([])
  read()
  await click('Leave')
  expect(document.activeElement).toBe(button('OK'))
  await click('OK')
  expect(sent()).toEqual([answer({ ok: true }, 'q2')])
  read()
  await pressEscape()
  expect(sent().at(-1)).toEqual(answer({ ok: true }))
})

it('an answer from another viewer removes both cards, even with one reply in flight', async () => {
  await mount()
  let other!: typeof event
  const second = { ...iii, browserId: 'console-b', on: (_id: string, receive: typeof event) => {
    other = receive
    return () => {}
  } } as ExtensionIii
  await act(async () => root.render(<><QuestionLayer iii={iii} sessionId="tab" /><QuestionLayer iii={second} sessionId="tab" /></>))
  show(ask('confirm'))
  act(() => other({ session_id: 'tab', asks }))
  expect(document.querySelectorAll('[role=alertdialog]')).toHaveLength(2)
  let finish!: (value: unknown) => void
  call.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
  await click('OK')
  show()
  act(() => other({ session_id: 'tab', asks: [] }))
  expect(document.querySelector('[role=alertdialog]')).toBeNull()
  show(ask('confirm', { id: 'q2', often: true }))
  await act(async () => finish({ ok: false }))
  await click('Stop these messages')
  expect(sent()).toEqual([answer({ ok: true }), answer({ ok: false, again: false }, 'q2')])
})

it('keeps a prompt out of errors, logs and the next question', async () => {
  await mount()
  const logs = (['log', 'error', 'warn', 'info', 'debug'] as const).map((key) => vi.spyOn(console, key))
  show(ask('prompt', { secret_value: 'default' }))
  const input = field()
  expect(input.value).toBe('default')
  expect(document.activeElement).toBe(input)
  input.value = 'private reply'
  call.mockRejectedValueOnce(new Error(input.value))
  await click('OK')
  expect(sent()).toEqual([answer({ ok: true, value: 'private reply' })])
  // It didn't get through: what they wrote is there to send again.
  expect(input.value).toBe('private reply')
  expect(one('[role=alert]').textContent).not.toContain('private reply')
  expect(JSON.stringify(logs.flatMap((log) => log.mock.calls))).not.toContain('private reply')
  show(ask('prompt', { id: 'next' }))
  expect(field().value).toBe('')
  // The next keys may still be meant for the answer that didn't get through.
  expect(document.activeElement).toBe(one('.br-ui-ask'))
  await click('Cancel')
  expect(sent().at(-1)).toEqual(answer({ ok: false }, 'next'))
})

it('keeps the next keys out of the page when a phone answers a prompt mid-edit', async () => {
  await mount()
  show(ask('prompt'))
  const old = field()
  old.value = 'unfinished'
  show()
  expect(old.value).toBe('')
  expect(document.activeElement).toBe(one('.br-ui-ask'))
  show(ask('prompt', { id: 'next' }))
  expect(document.activeElement).toBe(one('.br-ui-ask'))
  expect(sent()).toEqual([])
})

it('leaves the keyboard with someone typing outside the view', async () => {
  await mount()
  one('textarea').focus()
  show(ask('prompt'))
  expect(document.activeElement).toBe(one('textarea'))
  expect(one('[role=status]').textContent).toContain('shop.example')
})

it('checks the list again, discards replaced options and sends only the chosen ids', async () => {
  await mount()
  const original = ask('list', { options: [{ i: 45, text: 'First' }] })
  show(original)
  one<HTMLSelectElement>('select').value = '45'
  asks = [ask('list', { multiple: true, options: [
    { i: 23, text: 'Blue', group: 'Cool', selected: true },
    { i: 73, text: 'Red', disabled: true },
    { i: 18, text: 'Pink' },
  ] })]
  await click('OK')
  expect(sent()).toHaveLength(0)
  const list = one<HTMLSelectElement>('select')
  expect(list.options[0].text).toContain('Cool')
  expect(list.options[1].disabled).toBe(true)
  list.options[2].selected = true
  show(...asks)
  await click('OK')
  expect(sent()).toEqual([answer({ ok: true, picked: [23, 18] })])
})

it('uses the native date constraints and colour suggestions, including an empty date', async () => {
  await mount()
  show(ask('date', { type: 'time', min: '10:00', max: '15:00', step: '300', secret_value: '12:00' }))
  const time = field()
  expect([time.type, time.min, time.max, time.step, time.value]).toEqual(['time', '10:00', '15:00', '300', '12:00'])
  time.value = ''
  await click('OK')
  show(ask('color', { secret_value: '#abcdef', suggestions: ['#fedcba'] }))
  expect(field().type).toBe('color')
  expect(field().list?.options[0].value).toBe('#fedcba')
  field().value = '#112233'
  await click('OK')
  expect(sent()).toEqual([answer({ ok: true, value: '' }), answer({ ok: true, value: '#112233' })])
})

function pick(...files: File[]) {
  const input = one<HTMLInputElement>('input[type=file]')
  Object.defineProperty(input, 'files', { configurable: true, value: files })
  act(() => {
    input.dispatchEvent(new Event('change', { bubbles: true }))
  })
}
const waitForCalls = (count: number) => act(async () => {
  await vi.waitFor(() => expect(sent().length).toBe(count))
})

it('holds a folder choice, sends ordered pieces including empty files, then confirms', async () => {
  await mount()
  show(ask('file', { accept: ['.txt', '.pdf'], multiple: true, folder: true }))
  const input = one<HTMLInputElement>('input[type=file]')
  expect(input.accept).toBe('.txt,.pdf')
  expect(input.hasAttribute('webkitdirectory')).toBe(true)
  await click('Choose folder')
  const file = new File(['a'.repeat(512 * 1024), 'b'], 'x.txt')
  const empty = new File([], 'empty.txt')
  Object.defineProperty(file, 'webkitRelativePath', { value: 'docs/x.txt' })
  Object.defineProperty(empty, 'webkitRelativePath', { value: 'docs/empty.txt' })
  pick(file, empty)
  await waitForCalls(5)
  const piece = (n: number, name: string, size: number, at: number, data: string) => [
    'browser::ask::file', { ...tab, ask_id: 'q1', secret_file: { n, name, size, at, data } },
  ]
  expect(sent()).toEqual([
    answer({ holding: true }),
    piece(0, 'docs/x.txt', file.size, 0, btoa('a'.repeat(512 * 1024))),
    piece(0, 'docs/x.txt', file.size, 512 * 1024, 'Yg=='),
    piece(1, 'docs/empty.txt', 0, 0, ''),
    answer({ ok: true }),
  ])
})

it('cancels during a piece without sending the rest or confirming', async () => {
  await mount()
  show(ask('file'))
  let finish!: (value: unknown) => void
  call.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
  pick(new File(['a'.repeat(512 * 1024 + 1)], 'x'))
  await waitForCalls(1)
  expect(one('.br-ui-ask-progress').textContent).toContain('0%')
  await click('Cancel')
  await act(async () => finish({ ok: true }))
  expect(sent().map(([fn]) => fn)).toEqual(['browser::ask::file', 'browser::ask::answer'])
  expect(sent()[1]).toEqual(answer({ ok: false }))
})

it.each([true, false])('checks what still waits after reconnect before continuing files (same %s)', async (same) => {
  await mount()
  show(ask('file'))
  let finish!: (value: unknown) => void
  call.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
  pick(new File(['a'], 'x'))
  await waitForCalls(1)
  act(() => connection('disconnected'))
  await act(async () => finish({ ok: true }))
  let reread!: (value: unknown) => void
  call.mockImplementationOnce(() => new Promise((resolve) => { reread = resolve }))
  act(() => connection('connected'))
  expect(call.mock.calls.at(-1)).toEqual(['browser::ask::get', tab])
  expect(sent()).toHaveLength(1)
  await act(async () => reread({ session_id: 'tab', asks: same ? asks : [ask('file', { id: 'other' })] }))
  if (same) {
    await waitForCalls(3)
    expect(sent()[1]).toEqual(sent()[0])
    expect(sent()[2]).toEqual(answer({ ok: true }))
  } else {
    expect(sent()).toHaveLength(1)
    expect(button('Choose file')).toBeDefined()
  }
})

it('drops a file refused by the worker without displaying its name or contents', async () => {
  await mount()
  show(ask('file'))
  call.mockRejectedValueOnce(new Error('notes.txt YQ=='))
  pick(new File(['a'], 'notes.txt'))
  await waitForCalls(1)
  expect(one('[role=alert]').textContent).not.toMatch(/notes\.txt|YQ==/)
  expect(sent()[0][0]).toBe('browser::ask::file')
  expect(one<HTMLInputElement>('input[type=file]').value).toBe('')
})

it('cancels in the local file picker while offline without answering a replacement', async () => {
  await mount()
  show(ask('file'))
  await click('Choose file')
  act(() => connection('disconnected'))
  act(() => {
    one('input[type=file]').dispatchEvent(new Event('cancel'))
  })
  asks = [ask('file', { id: 'replacement' })]
  await act(async () => connection('connected'))
  expect(sent()).toEqual([answer({ holding: true })])
  expect(button('Choose file').disabled).toBe(false)
})
