/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
import { describe, expect, it } from 'vitest'
import {
  carryDisplacedCustomAnswerIntoPrompt,
  derivePendingUserInputProgress,
} from './pendingUserInputProgress'

const singleSelectQuestion = {
  id: 'scope',
  header: 'Scope',
  question: 'What should the plan target first?',
  options: [
    {
      label: 'Orchestration-first',
      description: 'Focus on orchestration first',
    },
  ],
  multiSelect: false,
} as const

describe('pending user input question progress', () => {
  const questions = [
    singleSelectQuestion,
    {
      id: 'compat',
      header: 'Compat',
      question: 'How strict should compatibility be?',
      options: [
        {
          label: 'Keep current envelope',
          description: 'Preserve current wire format',
        },
      ],
      multiSelect: false,
    },
  ] as const

  it('derives the active question and advancement state', () => {
    expect(
      derivePendingUserInputProgress(
        questions,
        {
          scope: {
            selectedOptionValues: ['Orchestration-first'],
          },
        },
        0,
      ),
    ).toMatchObject({
      questionIndex: 0,
      activeQuestion: questions[0],
      selectedOptionValues: ['Orchestration-first'],
      customAnswer: '',
      resolvedAnswer: 'Orchestration-first',
      answeredQuestionCount: 1,
      isLastQuestion: false,
      isComplete: false,
      canAdvance: true,
    })
  })

  it('advances past an unselected optional single choice', () => {
    const optionalChoice = {
      id: 'extras',
      header: 'Extras',
      question: 'Include extras?',
      options: [
        { label: 'true', description: 'Yes', value: 'true' },
        { label: 'false', description: 'No', value: 'false' },
      ],
      allowCustomAnswer: false,
      required: false,
    } as const
    const mixed = [optionalChoice, singleSelectQuestion] as const

    expect(derivePendingUserInputProgress(mixed, {}, 0)).toMatchObject({
      canAdvance: true,
      isComplete: false,
    })
    expect(
      derivePendingUserInputProgress(
        mixed,
        { extras: { attachmentsBlocked: true } },
        0,
      ),
    ).toMatchObject({ canAdvance: false })
    expect(derivePendingUserInputProgress(mixed, {}, 1)).toMatchObject({
      canAdvance: false,
    })
    expect(
      derivePendingUserInputProgress(
        mixed,
        { scope: { selectedOptionValues: ['Orchestration-first'] } },
        1,
      ),
    ).toMatchObject({ canAdvance: true, isComplete: true })
  })
})

describe('carryDisplacedCustomAnswerIntoPrompt', () => {
  // regression: #12577 clicking a question option discarded typed text
  it('moves the typed answer into an empty thread draft', () => {
    expect(
      carryDisplacedCustomAnswerIntoPrompt('', 'also rename the flag '),
    ).toBe('also rename the flag')
  })

  it('appends the typed answer after an existing thread draft', () => {
    expect(
      carryDisplacedCustomAnswerIntoPrompt('first half\n', 'second half'),
    ).toBe('first half\n\nsecond half')
  })
})
