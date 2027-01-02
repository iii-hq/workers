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
// tell/held.rs card() with Ask::OtherProject, from a chat of iii's own harness.
const held = (body: string, more: object = {}) => ({
  v: 1,
  sender: {
    name: 'Checkout',
    session_id: 's2',
    folder: '/work/shop',
    folder_name: 'shop',
    where: 'this_computer',
    verified: true,
  },
  ...words(body),
  lines_total: body.split('\n').length,
  reason: 'other_project',
  reason_text:
    'It comes from another project or folder. If you deliver it, these two conversations can write to each other from now on.',
  expires_ms: null,
  asked_ms: 1_800_000_000_000,
  choices: [
    { id: 'deliver', kind: 'deliver', label: 'Deliver' },
    { id: 'decline', kind: 'decline', label: 'Decline' },
  ],
  ...more,
})

let root: Root
const calls = vi.fn()

/** The card: its row in the chat, and what the harness has for the open question by now. */
async function card(inChat: unknown, now: unknown = inChat, deliver_to = 'harness::tell'): Promise<HTMLElement> {
  const entry = {
    deliver_to,
    session_id: 's1',
    question_id: 'q1',
    state: 'open',
    turn_id: 'q1',
    about: { class: 'security', why: 'A message from another conversation' },
    questions: [
      {
        header: 'Message',
        question: 'Deliver the message from Checkout?',
        multi_select: false,
        options: [
          { label: 'Deliver', description: 'And let these two write to each other' },
          { label: 'Decline', description: 'The sender is told' },
        ],
        free_text: false,
      },
    ],
    held_message: now,
  }
  const host = {
    iii: {
      call: async (id: string, input: unknown) => {
        if (id === 'harness::ask::list')
          return { entries: [{ ...entry, held_message: typeof now === 'function' ? now() : now }] }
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
        turn_id: entry.turn_id,
        about: entry.about,
        questions: entry.questions,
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

const warning = 'Deliver also lets through anything else that waits between these two chats.'

it('offers and sends Deliver for a complete tell card without a waiting list', async () => {
  const box = await card(held('The price is a whole number now.\n\nWho changes the file?'))
  expect(box.textContent).toContain('From “Checkout” in shop')
  expect(box.textContent).toContain('It comes from another project or folder.')
  expect(box.textContent).toContain(warning)
  expect(box.textContent?.indexOf(warning)).toBeLessThan(box.textContent?.indexOf('Deliver this message?') ?? 0)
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
  [
    'characters nobody sees',
    held('Short⟦1 hidden character⟧', { chars_total: 6, hidden_chars: 1 }),
    "The message has characters that aren't shown.",
  ],
  ['a card of another shape', 'later', 'The whole message is not here.'],
])('can not be delivered with %s', async (_what, object, said) => {
  const box = await card(object)
  expect(box.textContent).toContain(said)
  expect(options(box)).not.toContain('Deliver')
  expect(box.textContent).not.toContain('Skip')
  expect(sendButton(box)?.disabled).toBe(true)
})

it('shows what else gets the same answer, as it stands now', async () => {
  const now = held('First', {
    behind: [
      { ...words('Second'), from_here: false },
      { ...words('My answer'), from_here: true, verified: true },
    ],
  })
  const box = await card(held('First'), now)
  expect(frames(box)).toEqual(['First', 'Second', 'My answer'])
  expect(box.textContent).not.toContain(warning)
  expect(box.textContent).toContain('2 more messages get the same answer:')
  expect(box.textContent).toContain('From this chat to “Checkout”')
  expect(options(box)).toEqual(['Deliver', 'Decline'])
})

it('can not be delivered while one of the others is not whole', async () => {
  const box = await card(held('First', { behind: [words('Sec', { complete: false, chars_total: 9_000 })] }))
  expect(options(box)).toEqual(['Decline'])
})

it('does not treat a malformed waiting list as an absent list', async () => {
  const box = await card(held('First', { behind: 'unknown' }))
  expect(options(box)).toEqual(['Decline'])
  expect(box.textContent).toContain('The waiting messages could not be read.')
})

it.each([
  ['is not verified', { name: 'Checkout', verified: false }],
  ['Claude Code could not find', { name: 'Checkout', where: 'unknown' }],
])('says that a sender only claims its name when it %s', async (_what, sender) => {
  const box = await card(held('Hello', { sender }))
  expect(box.textContent).toContain('Says it is from “Checkout”')
})

it('counts UTF-16 units and honours a truncated flag even when the lengths match', async () => {
  const box = await card(held('🌱', { truncated: true, chars_total: 2 }))
  expect(options(box)).toEqual(['Decline'])
  await act(async () => box.querySelector<HTMLInputElement>('input')?.click())
  await act(async () => sendButton(box)?.click())
  expect(calls).toHaveBeenCalledWith(
    'harness::ask::answer',
    expect.objectContaining({
      answers: [{ header: 'Message', choice: 'Decline' }],
    }),
  )
})

it('keeps a redacted folder and qualifies an unproven sender on every message', async () => {
  const box = await card(
    held('🌱', {
      sender: { name: 'Checkout', folder: '[private]', folder_name: 'Other', verified: false },
      behind: [words('Another message', { verified: false })],
    }),
  )
  expect(box.textContent).toContain('in [private]')
  expect(box.textContent).not.toContain('in Other')
  expect(box.textContent?.match(/Says it is from/g)).toHaveLength(2)
  expect(box.textContent).not.toContain('from Checkout?')
  expect(options(box)).toEqual(['Deliver', 'Decline'])
})

it('offers only Decline for a tell card cut at the 6,000 byte limit', async () => {
  const box = await card(held('a'.repeat(6000), { complete: false, chars_total: 6100, truncated: true }))
  expect(options(box)).toEqual(['Decline'])
  expect(box.textContent).toContain('6,000 of 6,100 characters')
  expect(box.textContent).not.toContain(warning)
})

it('does not suggest that a single Claude Code message opens delivery between chats', async () => {
  const message = held('One')
  const box = await card(message, message, 'claude-code')
  expect(options(box)).toEqual(['Deliver', 'Decline'])
  expect(box.textContent).not.toContain(warning)
})

it('requires a fresh choice when a second message appears during Send', async () => {
  const first = held('First')
  let current = first
  const box = await card(first, () => current, 'harness::tell')
  await act(async () => box.querySelector<HTMLInputElement>('input')?.click())
  current = held('First', { behind: [words('Second')] })
  await act(async () => sendButton(box)?.click())
  expect(frames(box)).toEqual(['First', 'Second'])
  expect(box.textContent).toContain('Read them and choose again')
  expect(box.textContent).not.toContain(warning)
  expect(box.querySelector<HTMLInputElement>('input')?.checked).toBe(false)
  expect(sendButton(box)?.disabled).toBe(true)
  expect(calls.mock.calls.some(([id]) => id === 'harness::ask::answer')).toBe(false)
})

it('clears a choice when focus brings back a different batch', async () => {
  const first = held('First', { behind: [] })
  let current = first
  const box = await card(first, () => current, 'harness::tell')
  const deliver = box.querySelector<HTMLInputElement>('input')
  await act(async () => deliver?.click())
  expect(sendButton(box)?.disabled).toBe(false)
  current = held('First', { behind: [words('Second')] })
  await act(async () => deliver?.focus())
  expect(frames(box)).toEqual(['First', 'Second'])
  expect(box.textContent).toContain('Deliver these messages?')
  expect(deliver?.checked).toBe(false)
  expect(sendButton(box)?.disabled).toBe(true)
  current = first
  await act(async () => deliver?.blur())
  await act(async () => deliver?.focus())
  expect(frames(box)).toEqual(['First'])
  expect(deliver?.checked).toBe(false)
  expect(sendButton(box)?.disabled).toBe(true)
})
