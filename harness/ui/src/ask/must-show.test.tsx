import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import type { ComponentProps, ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { createAskRenderer } from './index'

vi.mock('@iii-dev/console-ui', () => ({
  Badge: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Button: ({ variant: _variant, size: _size, ...props }: ComponentProps<'button'> & { variant?: string; size?: string }) => (
    <button {...props} />
  ),
  Checkbox: (props: { label?: ReactNode; 'data-iii-must-show'?: string }) => (
    <label data-iii-must-show={props['data-iii-must-show']}>{props.label}</label>
  ),
  Input: (props: { 'data-iii-must-show'?: string }) => <input data-iii-must-show={props['data-iii-must-show']} />,
}))

const QUESTION = { header: 'Colour', question: 'Which one?', options: [{ label: 'Blue' }, { label: 'Green' }] }

const asking = (questions: (typeof QUESTION)[]) => ({
  id: 'm1',
  role: 'function-call',
  functionId: 'harness::ask',
  input: {},
  createdAt: 0,
  output: {
    content: [],
    details: {
      status: 'awaiting_answer',
      question_id: 'q1',
      session_id: 's1',
      turn_id: 't1',
      questions,
    },
  },
}) as unknown as FunctionCallMessage

const html = (host: Partial<Host>, questions = [QUESTION]) =>
  renderToStaticMarkup(createAskRenderer(host as Host).tryRender(asking(questions)) as ReactNode)
const marks = (markup: string) => markup.match(/<(\w+)[^>]*data-iii-must-show="question"/g)?.map((tag) => tag.split(/[< ]/)[1])

const iii = { browserId: 'b1', call: async () => null, on: () => () => {}, observe: () => () => {} }

// A style may draw the question differently, and a check can tell when it hides it.
it('marks a question to the person: the card, its options, every answer and both buttons', () => {
  const open = html({ iii, chat: { compose: () => 'sent' } } as unknown as Partial<Host>)
  expect(open).toContain('Something else')
  expect(marks(open)).toEqual(['form', 'div', 'label', 'label', 'label', 'button', 'button'])
})

it('marks Skip on each of several questions', () => {
  const two = [QUESTION, { ...QUESTION, header: 'Size' }]
  const open = html({ iii, chat: { compose: () => 'sent' } } as unknown as Partial<Host>, two)
  expect(open.match(/>Skip</g)).toHaveLength(2)
  const question = ['button', 'div', 'label', 'label', 'label']
  expect(marks(open)).toEqual(['form', ...question, ...question, 'button', 'button'])
})
