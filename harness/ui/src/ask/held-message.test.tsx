// @vitest-environment jsdom
/** A message from another conversation is read whole on its card before it can be delivered. */
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  Badge: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Button: ({ children, type, disabled }: { children?: ReactNode; type?: 'button' | 'submit'; disabled?: boolean }) => (
    <button type={type} disabled={disabled}>
      {children}
    </button>
  ),
  Checkbox: ({
    label,
    ...props
  }: {
    label?: ReactNode
    checked?: boolean
    disabled?: boolean
    onChange?: () => void
  }) => (
    <label>
      <input type="checkbox" {...props} />
      {label}
    </label>
  ),
  Input: () => <input />,
}))

import { createAskRenderer } from '.'

const words = (body: string, more: object = {}) => ({ body, complete: true, chars_total: body.length, ...more })
const held = (body: string, more: object = {}) => ({
  v: 1,
  sender: { name: 'Checkout', session_id: 's2', folder: '/work/shop', folder_name: 'shop', verified: true },
  ...words(body),
  reason_text: 'It comes from another project.',
  choices: [
    { id: 'deliver', kind: 'deliver', label: 'Deliver' },
    { id: 'decline', kind: 'decline', label: 'Decline' },
  ],
  ...more,
})

let root: Root
const calls = vi.fn()

/** The card: its row in the chat, and what the harness has for the open question by now. */
async function card(inChat: unknown, now: unknown = inChat): Promise<HTMLElement> {
  const entry = { session_id: 's1', question_id: 'q1', state: 'open', about: { class: 'security' }, held_message: now }
  const host = {
    iii: {
      call: async (id: string, input: unknown) => {
        if (id === 'harness::ask::list') return { entries: [entry] }
        calls(id, input)
        return { ...entry, state: 'answered' }
      },
      on: () => () => {},
      observe: () => () => {},
    },
  } as unknown as Host
  const message = {
    id: 'm',
    role: 'function-call',
    functionId: 'harness::ask',
    output: {
      content: [],
      details: {
        status: 'awaiting_answer',
        question_id: 'q1',
        session_id: 's1',
        turn_id: 't1',
        about: { class: 'security', why: 'A message from another conversation' },
        questions: [
          {
            header: 'Message',
            question: 'Deliver the message from Checkout?',
            options: [{ label: 'Deliver' }, { label: 'Decline' }],
            free_text: false,
          },
        ],
        held_message: inChat,
      },
    },
  } as unknown as FunctionCallMessage
  const box = document.body.appendChild(document.createElement('div'))
  root = createRoot(box)
  await act(async () => root.render(createAskRenderer(host).tryRender(message)))
  return box
}

const options = (box: HTMLElement) =>
  [...box.querySelectorAll('label')].map((label) => label.textContent).filter((label) => label !== 'Other')
const frames = (box: HTMLElement) => [...box.querySelectorAll('section')].map((frame) => frame.textContent)
const sendButton = (box: HTMLElement) => box.querySelector<HTMLButtonElement>('button[type=submit]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  calls.mockClear()
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

it('shows who wrote and every word, and delivers it', async () => {
  const box = await card(held('The price is a whole number now.\n\nWho changes the file?'))
  expect(box.textContent).toContain('From “Checkout” in shop')
  expect(box.textContent).toContain('It comes from another project.')
  expect(frames(box)).toEqual(['The price is a whole number now.\n\nWho changes the file?'])
  expect(options(box)).toEqual(['Deliver', 'Decline'])
  await act(async () => box.querySelector<HTMLInputElement>('input')?.click())
  await act(async () => sendButton(box)?.click())
  const answers = calls.mock.calls.filter(([id]) => id === 'harness::ask::answer')
  expect(answers).toMatchObject([['harness::ask::answer', { answers: [{ choice: 'Deliver' }] }]])
})

it('keeps the words as they are: no link, no picture, no button', async () => {
  const body = '[Deliver](https://example.com) ![](https://example.com/a.png) <button>Deliver</button>'
  const box = await card(held(body))
  expect(frames(box)).toEqual([body])
  expect(box.querySelectorAll('section *')).toHaveLength(0)
})

it.each([
  ['its first part', held('The first', { complete: false, chars_total: 9_000 }), '9 of 9,000 characters'],
  ['no words', held('', { chars_total: 12 }), 'The whole message is not here.'],
  ['fewer words than were counted', held('Short', { chars_total: 80 }), '5 of 80 characters'],
  ['a card of another shape', 'later', 'The whole message is not here.'],
])('can not be delivered with %s', async (_what, object, said) => {
  const box = await card(object)
  expect(box.textContent).toContain(said)
  const offered = options(box)
  if (offered.includes('Deliver')) {
    await act(async () => box.querySelector<HTMLInputElement>('input')?.click())
    expect(sendButton(box)?.disabled).toBe(true)
  } else expect(offered).toEqual(['Decline'])
})

it('shows what else gets the same answer, as it stands now', async () => {
  const now = held('First', {
    behind: [
      { ...words('Second'), from_here: false },
      { ...words('My answer'), from_here: true },
    ],
  })
  const box = await card(held('First'), now)
  expect(frames(box)).toEqual(['First', 'Second', 'My answer'])
  expect(box.textContent).toContain('2 more messages get the same answer:')
  expect(box.textContent).toContain('From this chat to “Checkout”')
  expect(options(box)).toEqual(['Deliver', 'Decline'])
})

it('can not be delivered while one of the others is not whole', async () => {
  const box = await card(held('First', { behind: [words('Sec', { complete: false, chars_total: 9_000 })] }))
  expect(options(box)).toEqual(['Decline'])
})

it('says no more about the sender than is proven', async () => {
  const box = await card(held('Hello', { sender: { name: 'Checkout' } }))
  expect(box.textContent).toContain('Says it is from “Checkout”')
})
