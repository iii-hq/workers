import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  Badge: (props: { children?: ReactNode }) => props.children,
  Button: (props: { children?: ReactNode }) => <button type="button">{props.children}</button>,
  Checkbox: () => <input type="checkbox" />,
  Input: () => <input />,
}))

import { type AnswersQuestions, createAskRenderer } from './index'

const message = {
  output: {
    content: [],
    details: {
      status: 'awaiting_answer',
      question_id: 'q1',
      session_id: 's-1',
      turn_id: 't-1',
      questions: [{ header: 'Tree', question: 'Which tree?', options: [{ label: 'Pear' }, { label: 'Plum' }] }],
    },
  },
} as unknown as FunctionCallMessage

const card = (chat: { answersQuestions?: AnswersQuestions }) =>
  renderToStaticMarkup(
    createAskRenderer({ chat: { compose: () => undefined, ...chat } } as unknown as Host).tryRender?.(message),
  )
const taking = (session: string, question: string) => ({
  answersQuestions: {
    takes: (s: string, q: string) => s === session && q === question,
    subscribe: () => () => {},
  },
})

describe('the question card beside a composer that takes the answer', () => {
  it('is a record: what is asked, its options not a second time, and nothing to press', () => {
    const html = card(taking('s-1', 'q1'))
    expect(html).toContain('Which tree?')
    expect(html).not.toContain('Plum')
    expect(html).toContain('Answer it above the message box.')
    expect(html).not.toMatch(/<input|<button/)
  })

  it.each([
    ['an older console', {}],
    ['a chat whose composer takes no answers', taking('another chat', 'q1')],
    ['a chat whose composer takes others, not this one (a permission request)', taking('s-1', 'q2')],
  ])('takes the answer itself in %s', (_where, chat) => {
    expect(card(chat)).toContain('<input type="checkbox"/>')
  })
})
