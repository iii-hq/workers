import { describe, expect, it, vi } from 'vitest'
import { controlPlaneFixture } from './fixtures'
import type { AskQuestion, QuestionNeed } from '../../src/types'
import { decisionChatRequest, decisionKey, selectionFromSideChat } from './side-chat'

const question = controlPlaneFixture.items.find((item) => item.kind === 'question') as QuestionNeed

describe('decision side chat page mapping', () => {
  it('maps a question to the host contract', () => {
    const onUseAnswer = vi.fn()
    const record = controlPlaneFixture.questions.find((row) => row.questionId === question.questionId)
    expect(decisionChatRequest(question, record, onUseAnswer)).toEqual({
      key: decisionKey(question),
      sessionId: question.sessionId,
      kind: 'question',
      title: `Side chat · ${question.sessionTitle ?? question.title}`,
      sourceTitle: question.sessionTitle,
      createdAt: new Date(question.createdAt).toISOString(),
      card: question.card ? { key: question.card.key, title: question.card.title } : undefined,
      agent: question.entry.asked_by,
      why: question.entry.about.why,
      questionId: question.questionId,
      questions: question.entry.questions,
      board: record?.board
        ? {
            ticket: question.card?.key ?? record.ticketId ?? 'the board',
            createdAt: record.board.comment.created_at,
          }
        : undefined,
      onUseAnswer,
    })
  })

  it('maps an exact option label or arbitrary text into the decision draft', () => {
    const single = question.entry.questions[0]
    expect(selectionFromSideChat(single, `  ${single.options[1].label}  `)).toEqual({
      picked: [single.options[1].label],
      text: '',
    })
    expect(selectionFromSideChat(single, 'A different answer')).toEqual({
      picked: [],
      text: 'A different answer',
    })
    // A question that takes only its options keeps no text nobody can see.
    const fixed: AskQuestion = { ...single, free_text: false }
    expect(selectionFromSideChat(fixed, 'A different answer')).toEqual({ picked: [], text: '' })
    expect(selectionFromSideChat(fixed, single.options[0].label).picked).toEqual([single.options[0].label])
    // A label stored with space around it is picked as stored.
    const padded: AskQuestion = { ...fixed, options: [{ label: ' Yes ' }, { label: 'No' }] }
    expect(selectionFromSideChat(padded, 'Yes')).toEqual({ picked: [' Yes '], text: '' })
    const multi: AskQuestion = { ...single, multi_select: true }
    expect(selectionFromSideChat(multi, multi.options[0].label)).toEqual({
      picked: [multi.options[0].label],
      text: '',
    })
  })
})
