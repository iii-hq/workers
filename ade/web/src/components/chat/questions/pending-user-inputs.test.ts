import { describe, expect, it } from 'vitest'
import type { AskQuestion } from '@/lib/backend/ask-questions'
import type { AnswerDraft } from './answer-drafts'
import { askAnswer, askAnswers, pendingUserInput } from './pending-user-inputs'

const question = (over: Partial<AskQuestion> = {}): AskQuestion => ({
  header: 'Tree',
  question: 'Which tree?',
  multiSelect: false,
  freeText: true,
  options: [
    { label: 'Pear', recommended: false },
    { label: 'Plum', recommended: true },
  ],
  ...over,
})
const file = { id: 'f', name: 'plan.txt', size: 1, type: 'text/plain' }

describe('what an answer says to the harness', () => {
  it.each<[string, AskQuestion, AnswerDraft, unknown]>([
    ['nothing', question(), { customAnswer: '  ' }, null],
    [
      'words',
      question(),
      { customAnswer: ' a fig ' },
      { header: 'Tree', other: 'a fig' },
    ],
    [
      'a pick',
      question(),
      { selectedOptionValues: ['Plum'] },
      { header: 'Tree', choice: 'Plum' },
    ],
    [
      'several, without one the card does not have',
      question({ multiSelect: true }),
      { selectedOptionValues: ['Plum', 'Oak', 'Pear'] },
      { header: 'Tree', choices: ['Plum', 'Pear'] },
    ],
    [
      'nothing ticked, which the harness refuses',
      question({ multiSelect: true }),
      {},
      null,
    ],
    [
      'a label with a space at its end, to the letter',
      question({ options: [{ label: 'Pear ', recommended: false }] }),
      { selectedOptionValues: ['Pear '] },
      { header: 'Tree', choice: 'Pear ' },
    ],
    ['a file alone', question(), { files: [file] }, { header: 'Tree' }],
    [
      'no words where only options count',
      question({ freeText: false }),
      { customAnswer: 'a fig', files: [file] },
      null,
    ],
  ])('%s', (_what, asked, draft, said) => {
    expect(askAnswer(asked, draft)).toEqual(said)
  })

  it('needs every question answered', () => {
    const picked = { selectedOptionValues: ['Pear'] }
    expect(askAnswers([question(), question()], [picked])).toBeNull()
    expect(askAnswers([question()], [picked])).toHaveLength(1)
  })
})

it('says what the person should know beside the question', () => {
  const entry = {
    questionId: 'q1',
    questions: [question()],
    askedAt: 1,
    phase: 'waiting' as const,
    expired: true,
    kind: 'external_cost',
    why: 'It costs 20 a month.',
    blocks: ['KAN-1', 'KAN-2'],
    keepWorking: true,
    takesFiles: false,
    waitsOnAgent: false,
  }
  expect(pendingUserInput(entry, false)).toMatchObject({
    kind: 'external cost',
    dismissible: false,
    notes: [
      'It costs 20 a month.',
      'Blocks: KAN-1, KAN-2.',
      'Its deadline passed. You can still answer.',
      'The agent keeps working while it waits.',
    ],
  })
  expect(
    pendingUserInput({ ...entry, kind: 'scope' }, true).kind,
  ).toBeUndefined()
})
