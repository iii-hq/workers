import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '@/types/chat'
import {
  endsOnQuestion,
  hasWorkingConversation,
  isWaitingOnAnswer,
  questionCardsIn,
} from './chat-activity'

describe('chat screen activity', () => {
  it('includes working sessions/subagents even when another panel is selected', () => {
    expect(
      hasWorkingConversation([{ status: 'done' }, { status: 'working' }], true),
    ).toBe(true)
  })

  it.each(['idle', 'done', 'error', undefined] as const)(
    'does not hold the screen for %s sessions',
    (status) => {
      expect(hasWorkingConversation([{ status }], true)).toBe(false)
    },
  )

  it('ignores old message flags, drafts and active observers', () => {
    const session = {
      status: 'done',
      draftText: 'unsent',
      messages: [
        { role: 'function-call', running: true, pendingApproval: true },
      ],
    } as Conversation
    expect(hasWorkingConversation([session], true)).toBe(false)
    expect(hasWorkingConversation([], true)).toBe(false)
  })

  it('releases on disconnect instead of trusting stale working status', () => {
    expect(hasWorkingConversation([{ status: 'working' }], false)).toBe(false)
  })
})

describe('waiting on the person’s answer', () => {
  const ask = (output: unknown, running = false) =>
    ({
      id: 'fc_ask',
      role: 'function-call',
      functionId: 'harness::ask',
      input: {},
      output,
      running,
      createdAt: 2,
    }) as Message
  const accepted = ask({
    content: [{ type: 'text', text: 'awaiting answer' }],
    details: { status: 'awaiting_answer', question_id: 'q1' },
  })
  const user = {
    id: 'u1',
    role: 'user',
    content: 'hi',
    createdAt: 1,
  } as Message
  const closing = {
    id: 'a1',
    role: 'assistant',
    content: 'I asked you a question above.',
    createdAt: 3,
  } as Message

  it('a transcript that ends on an accepted ask (even with the model’s closing words) ends on the question', () => {
    expect(endsOnQuestion([user, accepted])).toBe(true)
    expect(endsOnQuestion([user, accepted, closing])).toBe(true)
  })

  it('a transcript that ends on a card for a secret does too', () => {
    const secret = {
      ...accepted,
      functionId: 'harness::ask::secret',
    } as Message
    expect(endsOnQuestion([user, secret, closing])).toBe(true)
  })

  it('a question the agent goes on beside does not', () => {
    const besides = ask({
      content: [{ type: 'text', text: 'asked' }],
      details: {
        status: 'awaiting_answer',
        question_id: 'q2',
        keep_working: true,
      },
    })
    expect(endsOnQuestion([user, besides])).toBe(false)
    expect(endsOnQuestion([user, besides, closing])).toBe(false)
    const conversation = {
      status: 'working',
      messages: [user, besides, closing],
    } as Pick<Conversation, 'status' | 'statusReason' | 'messages'>
    expect(isWaitingOnAnswer(conversation, true)).toBe(false)
  })

  it('anything the person said after it, a refused or running ask, or another call does not', () => {
    expect(endsOnQuestion([accepted, { ...user, id: 'u2' }])).toBe(false)
    expect(endsOnQuestion([user, ask({ error: { kind: 'refused' } })])).toBe(
      false,
    )
    expect(endsOnQuestion([user, ask(undefined, true)])).toBe(false)
    expect(
      endsOnQuestion([
        accepted,
        {
          ...(accepted as object),
          id: 'fc2',
          functionId: 'shell::exec',
        } as Message,
      ]),
    ).toBe(false)
    expect(endsOnQuestion([])).toBe(false)
  })

  // The status line read "waiting for Sonnet 5… 2.3s" in the seconds the
  // turn still ran after the card was up.
  it('a working turn whose transcript ends on the question waits on the person', () => {
    const conversation = {
      status: 'working',
      statusReason: 'running tools',
      messages: [user, accepted],
    } as Conversation
    expect(isWaitingOnAnswer(conversation, true)).toBe(true)
  })

  it('so does a finished turn the harness marked awaiting answer, as the sidebar shows', () => {
    const conversation = {
      status: 'done',
      statusReason: 'awaiting answer',
      messages: [user, accepted],
    } as Conversation
    expect(isWaitingOnAnswer(conversation, false)).toBe(true)
  })

  it('a finished turn otherwise does not (stopped, or the person moved on)', () => {
    const conversation = {
      status: 'done',
      messages: [user, accepted],
    } as Conversation
    expect(isWaitingOnAnswer(conversation, false)).toBe(false)
  })
})

describe('question cards in the transcript', () => {
  const call = (id: string, output: unknown, extra: Partial<Message> = {}) =>
    ({
      id,
      role: 'function-call',
      functionId: 'harness::ask',
      input: {},
      output,
      createdAt: 1,
      ...extra,
    }) as Message
  const card = (questionId: string) => ({
    content: [{ type: 'text', text: 'awaiting answer' }],
    details: { status: 'awaiting_answer', question_id: questionId },
  })

  it('lists every accepted card, oldest first, with its question id', () => {
    const messages = [
      call('fc_1', card('q1')),
      { id: 'u', role: 'user', content: 'x', createdAt: 2 } as Message,
      // The bare details shape (no content envelope) counts too.
      call('fc_2', { status: 'awaiting_answer', question_id: 'q2' }),
    ]
    expect(questionCardsIn(messages)).toEqual([
      {
        messageId: 'fc_1',
        questionId: 'q1',
        index: 0,
        title: 'Question from the agent',
        questionCount: 1,
      },
      {
        messageId: 'fc_2',
        questionId: 'q2',
        index: 2,
        title: 'Question from the agent',
        questionCount: 1,
      },
    ])
  })

  it('lists a card for a secret by its label', () => {
    const [secret] = questionCardsIn([
      call(
        'fc_1',
        {
          content: [],
          details: {
            status: 'awaiting_answer',
            question_id: 'q1',
            secret: { label: 'npm token', reader: 'shell' },
          },
        },
        { functionId: 'harness::ask::secret' } as Partial<Message>,
      ),
    ])
    expect(secret).toMatchObject({
      questionId: 'q1',
      header: 'Secret',
      title: 'npm token',
      questionCount: 1,
    })
  })

  it('skips running, failed, rejected and other functions’ calls', () => {
    expect(
      questionCardsIn([
        call('running', card('q1'), { running: true } as Partial<Message>),
        call('failed', { error: 'boom' }),
        call('rejected', { details: { status: 'invalid' } }),
        call('no-id', { details: { status: 'awaiting_answer' } }),
        call('other', card('q5'), {
          functionId: 'harness::send',
        } as Partial<Message>),
      ]),
    ).toEqual([])
  })

  it('reads the first question as the card title, with its header and count', () => {
    const [card] = questionCardsIn([
      call('fc_1', {
        content: [{ type: 'text', text: 'awaiting answer' }],
        details: {
          status: 'awaiting_answer',
          question_id: 'q1',
          questions: [
            { header: 'Colour', question: 'Which colour?', options: [] },
            { header: 'Size', question: 'Which size?', options: [] },
          ],
        },
      }),
    ])
    expect(card).toMatchObject({
      header: 'Colour',
      title: 'Which colour?',
      questionCount: 2,
    })
  })
})
