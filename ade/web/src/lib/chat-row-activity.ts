import {
  isAwaitingAnswer,
  isWaitingOnObserver,
  waitingOnObserverText,
} from '@/lib/chat-activity'
import { isLimited } from '@/lib/status-failure'
import type { Conversation } from '@/types/chat'

/**
 * What a chat is doing right now, one meaning per state. A chat's row says it
 * in a word (`chat-row-status`) and `DotMatrix` draws it: blue is the agent at
 * work, amber needs the reader, red is an error, green is a finished reply
 * nobody has read yet, grey waits or is at rest.
 */
export type RowActivity =
  /** Working: the model is thinking or writing (the default working phase). */
  | 'thinking'
  /** Working: the turn's function calls are running. */
  | 'functions'
  /** Working: building context or queueing the next step. */
  | 'preparing'
  /** Working: parked on function calls that have not come back. */
  | 'pending'
  /** Working: compacting the context window. */
  | 'compacting'
  /** Working: a stop was asked for and the turn is winding down. */
  | 'stopping'
  /** Held until the reader allows something (`Conversation.needsYou`). */
  | 'approval'
  /** The agent asked a question and waits on the reader. */
  | 'question'
  | 'form'
  /** It goes on once the reader has done something elsewhere (`needsYou`). */
  | 'action'
  /** Done: a live observer will notify it. */
  | 'observer'
  /** The last turn ended on a used-up usage limit: it can go on later. */
  | 'limited'
  /** At its usage limit, and it goes on by itself: nobody is needed. */
  | 'limit-wait'
  /** The last turn failed. */
  | 'error'
  /** Done: finished while the reader was elsewhere, not opened since. */
  | 'finished'
  /** Done: the reader stopped it. */
  | 'stopped'
  /** A sub-agent that is done for now. */
  | 'inactive'
  /** At rest. */
  | 'idle'

/** The harness's live phases (`harness/src/session_status.rs`, `turn_loop.rs`). */
function workingActivity(reason: string | undefined): RowActivity {
  if (!reason) return 'thinking'
  // `running tools` is the harness's current wording; `running functions`
  // is accepted ahead of the harness adopting it.
  if (reason === 'running functions' || reason === 'running tools') {
    return 'functions'
  }
  if (reason === 'waiting for pending calls') return 'pending'
  if (reason === 'compacting context') return 'compacting'
  if (reason === 'stopping') return 'stopping'
  if (reason === 'preparing context' || reason === 'queueing next step') {
    return 'preparing'
  }
  // "waiting for <model>" and anything an agent worker writes of its own.
  return 'thinking'
}

/**
 * The row's activity, strongest first: what the turn holds for (it still
 * reads as working), then a live turn, then an error, then a question that is
 * still open, then what only the reader can do elsewhere, then an observer's
 * pending notification, then a stop, then an
 * unread finish; otherwise at rest (a sub-agent reads as inactive). iii's own
 * agent goes on after a question, so there the turn comes first, unless it is
 * parked with nothing else to do.
 */
export function rowActivity(
  conversation: Pick<
    Conversation,
    | 'status'
    | 'statusReason'
    | 'statusFailure'
    | 'waitingOn'
    | 'needsYou'
    | 'carriesOn'
    | 'parentId'
  >,
  options: { depth?: number; finishedUnseen?: boolean } = {},
): RowActivity {
  const { status, statusReason, needsYou } = conversation
  if (needsYou === 'approval' || needsYou === 'form') return needsYou
  if (status === 'working') {
    // As soon as the agent says it: the sooner they know, the sooner it goes on.
    if (needsYou === 'action') return 'action'
    const activity = workingActivity(statusReason)
    const holds =
      needsYou === 'input' ||
      (needsYou === 'question' && activity === 'pending')
    return holds ? 'question' : activity
  }
  if (status === 'error') {
    if (conversation.carriesOn)
      return needsYou === 'action'
        ? 'action'
        : needsYou
          ? 'question'
          : 'limit-wait'
    return isLimited(conversation) ? 'limited' : 'error'
  }
  if (isAwaitingAnswer(conversation)) return 'question'
  if (needsYou) return needsYou === 'action' ? 'action' : 'question'
  if (isWaitingOnObserver(conversation)) return 'observer'
  if (status === 'done' && statusReason === 'stopped') return 'stopped'
  if (options.finishedUnseen) return 'finished'
  const child = (options.depth ?? 0) > 0 || !!conversation.parentId
  if (child && status === 'done') return 'inactive'
  return 'idle'
}

/**
 * What each activity means for where the chat stands in the list: `works` is at
 * work and needs nobody, `asks` waits on the person, `failed` ended in a way
 * they have to hear of, `rest` is none of these. Decided here alone, for the
 * Working section and for what ends a snooze.
 */
const STANCE_OF_ACTIVITY: Readonly<
  Record<RowActivity, 'works' | 'asks' | 'failed' | 'rest'>
> = {
  thinking: 'works',
  functions: 'works',
  preparing: 'works',
  pending: 'works',
  compacting: 'works',
  stopping: 'works',
  'limit-wait': 'works',
  approval: 'asks',
  question: 'asks',
  form: 'asks',
  action: 'asks',
  limited: 'failed',
  error: 'failed',
  observer: 'rest',
  finished: 'rest',
  stopped: 'rest',
  inactive: 'rest',
  idle: 'rest',
}

export function chatStance(conversation: Parameters<typeof rowActivity>[0]) {
  return STANCE_OF_ACTIVITY[rowActivity(conversation)]
}

/** What a chat does in full: its row's hover card and screen-reader label. */
export function rowActivityLabel(
  activity: RowActivity,
  conversation: Pick<Conversation, 'statusReason' | 'waitingOn'>,
): string {
  switch (activity) {
    case 'thinking':
      return 'Thinking'
    case 'functions':
      return 'Running functions'
    case 'preparing':
      return 'Preparing the next step'
    case 'pending':
      return 'Waiting on function calls'
    case 'compacting':
      return 'Compacting context'
    case 'stopping':
      return 'Stopping'
    case 'approval':
      return 'Needs your approval'
    case 'form':
      return 'Waiting for you to fill in a private form'
    case 'question':
      return 'Waiting for your answer'
    case 'action':
      return 'Needs you: it waits for something only you can do'
    case 'observer': {
      const waitingOn = conversation.waitingOn
      const head = waitingOnObserverText(waitingOn?.observers ?? 1)
      return waitingOn?.labels.length
        ? `${head}: ${waitingOn.labels.join(', ')}`
        : head
    }
    case 'limited':
      return conversation.statusReason
        ? `Limited: ${conversation.statusReason}`
        : 'Limited: the usage limit is reached'
    case 'limit-wait':
      return 'Usage limit reached. Carries on by itself'
    case 'error':
      return conversation.statusReason
        ? `Failed: ${conversation.statusReason}`
        : 'Failed'
    case 'finished':
      return 'Finished, not read yet'
    case 'stopped':
      return 'Stopped'
    case 'inactive':
      return 'Inactive'
    case 'idle':
      return 'Idle'
  }
}
