/** iii's stored questions in the shape T3 Code's question panel expects. */
import type {
  AskAnswer,
  AskEntry,
  AskQuestion,
} from '@/lib/backend/ask-questions'
import type { AnswerDraft } from './answer-drafts'
import {
  type PendingUserInputDraftAnswer,
  type PendingUserInputQuestion,
  resolvePendingUserInputAnswer,
} from './pendingUserInput'

interface PendingUserInputOption {
  label: string
  /** The label to the letter: the harness takes no other. */
  value: string
  description?: string
  /** Markdown. */
  preview?: string
  /** The agent's own choice. */
  recommended?: boolean
}

interface PanelQuestion extends PendingUserInputQuestion {
  header: string
  question: string
  options: readonly PendingUserInputOption[]
  multiSelect: boolean
}

export interface PendingUserInput {
  requestId: string
  dismissible: boolean
  questions: readonly PanelQuestion[]
  /** What it is about, when that is worth a word (`security`). */
  kind?: string
  /** What else the person should know, one line each. */
  notes: readonly string[]
}

/** A card's questions have no id of their own; their place is one. */
const questionIdAt = (index: number) => String(index)

/** `required`: the harness refuses an answer that says nothing. */
export function panelQuestion(
  question: AskQuestion,
  index: number,
): PanelQuestion {
  return {
    id: questionIdAt(index),
    header: question.header,
    question: question.question,
    options: question.options.map((option) => ({
      ...option,
      value: option.label,
    })),
    multiSelect: question.multiSelect,
    allowCustomAnswer: question.freeText,
    required: true,
  }
}

export function pendingUserInput(
  entry: AskEntry,
  dismissible: boolean,
): PendingUserInput {
  const { kind, why, ticket, blocks } = entry
  return {
    requestId: entry.questionId,
    dismissible,
    questions: entry.questions.map(panelQuestion),
    // `scope` is the default and says nothing.
    ...(kind === 'scope' ? {} : { kind: kind.replaceAll('_', ' ') }),
    notes: [
      why,
      ticket && `Card: ${ticket}.`,
      blocks.length > 0 && `Blocks: ${blocks.join(', ')}.`,
      entry.expired && 'Its deadline passed. You can still answer.',
      entry.keepWorking && 'The agent keeps working while it waits.',
    ].flatMap((note) => note || []),
  }
}

const panelAnswer = (draft: AnswerDraft): PendingUserInputDraftAnswer => ({
  ...draft,
  attachmentCount: draft.files?.length ?? 0,
})

export function panelAnswers(
  answers: readonly AnswerDraft[],
): Record<string, PendingUserInputDraftAnswer> {
  return Object.fromEntries(
    answers.map((draft, index) => [questionIdAt(index), panelAnswer(draft)]),
  )
}

/**
 * One question's answer as the harness takes it, or `null` while it has none.
 * Its files are added when it is sent (`answer-files.ts`).
 */
export function askAnswer(
  question: AskQuestion,
  draft: AnswerDraft = {},
): AskAnswer | null {
  const { header } = question
  const answer = resolvePendingUserInputAnswer(
    panelQuestion(question, 0),
    panelAnswer(draft),
  )
  if (answer === null) return null
  if (question.freeText && draft.customAnswer?.trim()) {
    return { header, other: draft.customAnswer.trim() }
  }
  if (typeof answer !== 'string') return { header, choices: [...answer] }
  return answer ? { header, choice: answer } : { header }
}

/** Every question's answer in order, or `null` while one is missing. */
export function askAnswers(
  questions: readonly AskQuestion[],
  drafts: readonly AnswerDraft[],
): AskAnswer[] | null {
  const answers = questions.map((question, at) =>
    askAnswer(question, drafts[at]),
  )
  return answers.every((answer) => answer !== null) ? answers : null
}
