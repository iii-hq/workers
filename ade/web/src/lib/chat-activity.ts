import type { Conversation, Message } from '@/types/chat'

/**
 * Session status covers model wait/reasoning/answering, function calls and
 * approvals, including subagents and sessions in other workspace panels. Never
 * infer liveness from old transcript flags, active observers or a connected
 * socket.
 */
export function hasWorkingConversation(
  conversations: readonly Pick<Conversation, 'status'>[],
  connected: boolean,
): boolean {
  return (
    connected && conversations.some((session) => session.status === 'working')
  )
}

/**
 * The `done` reason the harness projects when a turn ended on a
 * question or private form (`harness/src/session_status.rs`).
 */
export const AWAITING_ANSWER_REASON = 'awaiting answer'

/** Whether the session's last turn ended on a question the user has not answered. */
export function isAwaitingAnswer(
  conversation: Pick<Conversation, 'status' | 'statusReason'>,
): boolean {
  return (
    conversation.status === 'done' &&
    conversation.statusReason === AWAITING_ANSWER_REASON
  )
}

/**
 * Whether the session finished its turn and a live observer will notify it
 * (`harness::observers::waiting`): it waits on an observation, it is not
 * idle. A working, failed or question-asking chat says that instead.
 */
export function isWaitingOnObserver(
  conversation: Pick<Conversation, 'status' | 'statusReason' | 'waitingOn'>,
): boolean {
  return (
    !!conversation.waitingOn &&
    conversation.status !== 'working' &&
    conversation.status !== 'error' &&
    !isAwaitingAnswer(conversation)
  )
}

/** The words for a chat waiting on its observers (the sidebar row's). */
export function waitingOnObserverText(observers: number): string {
  return observers === 1
    ? 'Waiting on an observer'
    : `Waiting on ${observers} observers`
}

/** The function id of the agent's question card. */
const FORM_FUNCTION_ID = 'secrets::form::ask'

export function isQuestionCall(id: string): boolean {
  return id === 'harness::ask' || id === FORM_FUNCTION_ID
}

/** `details.status` of an ask the harness accepted and showed. */
const ASK_AWAITING_STATUS = 'awaiting_answer'

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** The details of an accepted question or form (`{ content, details:
 *  { status, question_id, … } }`), or `null`. */
function acceptedAskDetails(message: Message): Record<string, unknown> | null {
  if (message.role !== 'function-call') return null
  if (!isQuestionCall(message.functionId) || message.running) return null
  const { output } = message
  if (!isRecord(output) || 'error' in output) return null
  const details = Array.isArray(output.content) ? output.details : output
  if (!isRecord(details) || details.status !== ASK_AWAITING_STATUS) return null
  if (message.functionId === FORM_FUNCTION_ID) {
    const form = details.form
    if (
      !isRecord(form) ||
      form.v !== 1 ||
      typeof form.form_id !== 'string' ||
      !form.form_id ||
      form.form_id !== details.question_id ||
      typeof details.session_id !== 'string' ||
      !details.session_id ||
      (message.sessionId && message.sessionId !== details.session_id)
    ) {
      return null
    }
  }
  return details
}

function isAcceptedAsk(message: Message): boolean {
  return acceptedAskDetails(message) !== null
}

/** One question card in the transcript: its row and the harness's id for it. */
export interface QuestionCardRef {
  /** The function-call message the card renders in. */
  messageId: string
  /** `harness::ask` question id (`harness::ask::list` → `question_id`). */
  questionId: string
  /** Its position in the messages it was read from. */
  index: number
  /** The first question's header (`Colour`), when it has one. */
  header?: string
  /** The first question's text, or the call's description. */
  title: string
  /** How many questions the card asks. */
  questionCount: number
  /** The turn that asked (`details.turn_id`), when the card carries it. */
  turnId?: string
}

function firstQuestion(details: Record<string, unknown>) {
  const questions = Array.isArray(details.questions) ? details.questions : []
  const first = questions[0]
  return {
    count: questions.length,
    header:
      isRecord(first) && typeof first.header === 'string' && first.header
        ? first.header
        : undefined,
    question:
      isRecord(first) && typeof first.question === 'string' && first.question
        ? first.question
        : undefined,
  }
}

/** Every question card the agent showed in `messages`, oldest first. */
export function questionCardsIn(
  messages: readonly Message[],
): QuestionCardRef[] {
  const cards: QuestionCardRef[] = []
  messages.forEach((message, index) => {
    const details = acceptedAskDetails(message)
    if (details && typeof details.question_id === 'string') {
      const first = firstQuestion(details)
      const form =
        message.role === 'function-call' &&
        message.functionId === FORM_FUNCTION_ID &&
        isRecord(details.form)
          ? details.form
          : null
      const description =
        message.role === 'function-call' ? message.description : undefined
      cards.push({
        messageId: message.id,
        questionId: details.question_id,
        index,
        header: first.header,
        title: form
          ? typeof form.title === 'string' && form.title
            ? form.title
            : 'Private form'
          : (first.question ?? description ?? 'Question from the agent'),
        questionCount: Math.max(1, first.count),
        ...(typeof details.turn_id === 'string'
          ? { turnId: details.turn_id }
          : {}),
      })
    }
  })
  return cards
}

/**
 * Whether the transcript ends on the agent's question: the latest call is an
 * accepted question or form and nothing the person (or an observer) said came
 * after it. Only the model's closing words and reasoning may follow. The
 * card is up from here on, while the turn may still be winding down (an
 * agent such as claude-code finishes its own step after the ask), before
 * the harness projects `awaiting answer`.
 */
export function endsOnQuestion(messages: readonly Message[]): boolean {
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index]
    if (message.role === 'assistant' || message.role === 'thought') continue
    if (message.role === 'system' && message.kind !== 'observer-fired') continue
    return isAcceptedAsk(message)
  }
  return false
}

/** What the chat says while it waits on the person's answer (the sidebar
 *  row's words). */
export const WAITING_ON_ANSWER_LABEL = 'waiting for your answer'

/**
 * Whether the chat waits on the person's answer to a question card: the
 * harness says so (`isAwaitingAnswer`, as the sidebar shows it), or a
 * working turn already ends on the question it asked. Either way the chat
 * should say it waits for the person, not for a model.
 */
export function isWaitingOnAnswer(
  conversation: Pick<Conversation, 'status' | 'statusReason' | 'messages'>,
  working: boolean,
): boolean {
  return (
    isAwaitingAnswer(conversation) ||
    (working && endsOnQuestion(conversation.messages))
  )
}
