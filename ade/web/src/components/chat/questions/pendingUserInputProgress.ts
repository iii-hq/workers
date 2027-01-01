/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
import {
  buildPendingUserInputAnswers,
  normalizeSelectedOptionValues,
  type PendingUserInputAnswer,
  type PendingUserInputDraftAnswer,
  type PendingUserInputQuestion,
  resolvePendingUserInputAnswer,
} from './pendingUserInput'

export interface PendingUserInputProgress<
  Q extends PendingUserInputQuestion = PendingUserInputQuestion,
> {
  questionIndex: number
  activeQuestion: Q | null
  activeDraft: PendingUserInputDraftAnswer | undefined
  selectedOptionValues: ReadonlyArray<string>
  customAnswer: string
  resolvedAnswer: PendingUserInputAnswer | null
  usingCustomAnswer: boolean
  answeredQuestionCount: number
  isLastQuestion: boolean
  isComplete: boolean
  canAdvance: boolean
}

const DISPLACED_ANSWER_SEPARATOR = '\n\n'

export function carryDisplacedCustomAnswerIntoPrompt(
  prompt: string,
  customAnswer: string | undefined,
): string {
  const displaced = customAnswer?.trim() ?? ''
  if (displaced.length === 0) {
    return prompt
  }
  if (prompt.trim().length === 0) {
    return displaced
  }
  return `${prompt.trimEnd()}${DISPLACED_ANSWER_SEPARATOR}${displaced}`
}

function countAnsweredPendingUserInputQuestions(
  questions: ReadonlyArray<PendingUserInputQuestion>,
  draftAnswers: Record<string, PendingUserInputDraftAnswer>,
): number {
  return questions.reduce((count, question) => {
    return resolvePendingUserInputAnswer(
      question,
      draftAnswers[question.id],
    ) !== null
      ? count + 1
      : count
  }, 0)
}

export function derivePendingUserInputProgress<
  Q extends PendingUserInputQuestion,
>(
  questions: ReadonlyArray<Q>,
  draftAnswers: Record<string, PendingUserInputDraftAnswer>,
  questionIndex: number,
): PendingUserInputProgress<Q> {
  const normalizedQuestionIndex =
    questions.length === 0
      ? 0
      : Math.max(0, Math.min(questionIndex, questions.length - 1))
  const activeQuestion = questions[normalizedQuestionIndex] ?? null
  const activeDraft = activeQuestion
    ? draftAnswers[activeQuestion.id]
    : undefined
  const resolvedAnswer = activeQuestion
    ? resolvePendingUserInputAnswer(activeQuestion, activeDraft)
    : null
  const customAnswer =
    activeQuestion?.allowCustomAnswer === false
      ? ''
      : (activeDraft?.customAnswer ?? '')
  const answeredQuestionCount = countAnsweredPendingUserInputQuestions(
    questions,
    draftAnswers,
  )
  const isLastQuestion =
    questions.length === 0
      ? true
      : normalizedQuestionIndex >= questions.length - 1

  return {
    questionIndex: normalizedQuestionIndex,
    activeQuestion,
    activeDraft,
    selectedOptionValues: activeQuestion
      ? normalizeSelectedOptionValues(
          activeQuestion,
          activeDraft?.selectedOptionValues,
        )
      : [],
    customAnswer,
    resolvedAnswer,
    usingCustomAnswer:
      (activeQuestion?.initialAnswer !== undefined
        ? customAnswer
        : customAnswer.trim()
      ).length > 0,
    answeredQuestionCount,
    isLastQuestion,
    isComplete: buildPendingUserInputAnswers(questions, draftAnswers) !== null,
    canAdvance:
      activeQuestion !== null &&
      buildPendingUserInputAnswers([activeQuestion], draftAnswers) !== null,
  }
}
