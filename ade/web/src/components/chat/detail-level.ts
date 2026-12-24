import { callState } from '@iii-dev/console-ui/row-words'
import { callFailed } from '@/components/function-call/call-failed'
import { reportsFailure } from '@/components/function-call/command-outcome'
import { firstRendered } from '@/components/function-call/renderer-registry'
import type { ChatDetail } from '@/lib/chat-detail'
import { harnessTurnOf } from '@/lib/turn-summary'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
  SystemMessage,
} from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import type { TurnVisualPhase } from './turn-visual-state'

/**
 * Which messages a chat shows at each detail level. Two rules stand above the
 * levels: what waits for the person (an approval, a question) and what went
 * wrong is never hidden. Hidden messages leave the list before it is grouped,
 * so they leave no gap and no empty group. One line per turn says how many
 * there are and brings them back.
 */

type Renderers = readonly FunctionCallRenderer[]

/** Calls that put something in front of the person to answer. */
const QUESTION_IDS = new Set([
  'harness::ask',
  'ade::working-directory::propose',
])

/** Edits have a card on display too, but they are steps, not results. */
const EDIT_IDS = new Set([
  'coder::create-file',
  'coder::update-file',
  'coder::delete-file',
])

/** Cards that ask for a sign-in, a secret or a yes, or tell how a deploy went. */
const asksOnItsCard = (functionId: string) =>
  functionId.startsWith('iii-cloud::')

/** What a worker put on display for a call: a `surface` is the card itself
 *  (a form, a report), a `card` sits in the row (a picture, a sub-agent). */
function displayOf(
  call: FunctionCallMessage,
  renderers: Renderers,
): 'surface' | 'card' | null {
  if (call.unloaded || EDIT_IDS.has(call.functionId)) return null
  const metadata = firstRendered(renderers, (renderer) =>
    renderer.isMatch(call.functionId)
      ? call.running
        ? (renderer.tryRenderRunning ?? renderer.tryRender)(call)
        : renderer.tryRender(call)
      : null,
  )?.renderer.metadata
  if (!metadata?.display) return null
  return metadata.displayAction === 'expand' ? 'surface' : 'card'
}

/**
 * A placeholder that cannot be judged before its result is read: it may have
 * failed without the flag saying so, or hold a card.
 */
export function needsResult(
  call: FunctionCallMessage,
  renderers: Renderers,
): boolean {
  if (!call.unloaded || call.failed || call.running || call.pendingApproval) {
    return false
  }
  if (reportsFailure(call.functionId)) return true
  return renderers.some(
    (renderer) =>
      renderer.metadata?.display === true && renderer.isMatch(call.functionId),
  )
}

interface CallFacts {
  failed: boolean
  display: 'surface' | 'card' | null
}

/** Reads each call once: a reply streaming in redraws the list many times a
 *  second, and a finished call no longer changes. */
export function callFactsReader(
  renderers: Renderers,
): (call: FunctionCallMessage) => CallFacts {
  const known = new WeakMap<FunctionCallMessage, CallFacts>()
  return (call) => {
    let facts = known.get(call)
    if (!facts) {
      facts = {
        failed: callFailed(call, renderers),
        display: displayOf(call, renderers),
      }
      known.set(call, facts)
    }
    return facts
  }
}

export interface DetailContext {
  factsOf: (call: FunctionCallMessage) => CallFacts
  /** The agent is still at work on the last turn. */
  turnActive: boolean
  /** Question cards that wait for an answer, by message id. */
  awaitingQuestionIds: ReadonlySet<string>
  /** Calls whose shell or monitor still runs, by function call id. */
  liveBackgroundCalls: ReadonlySet<string>
  /** Placeholders whose result was asked for. One that is still in the list
   *  could not be read: nobody knows how it ended, so it shows. */
  asked: ReadonlySet<FunctionCallMessage>
  /** Messages the reader asked for. A turn that holds one shows in full. */
  opened: ReadonlySet<string>
}

function showsCall(
  call: FunctionCallMessage,
  detail: ChatDetail,
  context: DetailContext,
): boolean {
  if (
    call.pendingApproval ||
    QUESTION_IDS.has(call.functionId) ||
    context.awaitingQuestionIds.has(call.id) ||
    context.asked.has(call)
  ) {
    return true
  }
  const facts = context.factsOf(call)
  if (facts.failed || facts.display === 'surface') return true
  if (detail === 'zen') {
    return facts.display === 'card' && asksOnItsCard(call.functionId)
  }
  if (facts.display === 'card') return true
  return (
    detail === 'hide-successful' &&
    (call.running === true ||
      (call.functionCallId !== undefined &&
        context.liveBackgroundCalls.has(call.functionCallId)))
  )
}

/** Zen keeps what explains the chat, not what the agent was handed. */
function showsNoticeInZen(message: SystemMessage): boolean {
  if (message.tone === 'warn' || message.tone === 'error') return true
  if (message.observer?.outcome === 'delivery_failed') return true
  switch (message.kind) {
    case 'compaction':
    case 'turn-failure':
    case 'harness-switch':
      return true
    case 'notice':
    case undefined:
      // The checklist strip above the composer shows the list itself.
      return !message.id.endsWith(':checklist')
    default:
      return false
  }
}

/** `/compact` runs beside the turns. */
const startsTurn = (message: Message) =>
  message.role === 'user' && !message.command

/** Not an observer's event or a validation nudge, which are for the agent. */
const isPrompt = (message: Message) =>
  message.role === 'user' && !message.notification && !message.validation

const isObserverRecord = (message: Message) =>
  message.role === 'system' && message.kind === 'observer-fired'

/** The messages of each turn, from the one that started it. */
function turnsOf(messages: readonly Message[]): Message[][] {
  const turns: Message[][] = []
  for (const message of messages) {
    const current = turns.at(-1)
    if (current && !startsTurn(message)) {
      current.push(message)
      continue
    }
    const turn = [message]
    // The record of an observer's event can land before the event itself.
    if (message.role === 'user' && message.notification) {
      while (current?.length && isObserverRecord(current[current.length - 1])) {
        turn.unshift(current.pop() as Message)
      }
      if (current?.length === 0) turns.pop()
    }
    turns.push(turn)
  }
  return turns
}

const isBlank = (message: AssistantMessage) =>
  !message.content.trim() && !message.pictures?.length

/** Whether a turn was cut short: it failed or was stopped, by its notice, by
 *  the reply that was cut off or by its last call. */
function wasCut(turn: readonly Message[]): boolean {
  const noted = turn.some(
    (m) =>
      (m.role === 'system' &&
        (m.kind === 'turn-failure' || m.id.endsWith('_stopped'))) ||
      (m.role === 'assistant' && m.stopReason === 'aborted'),
  )
  if (noted) return true
  const last = [...turn].reverse().find((m) => m.role === 'function-call')
  if (last?.role !== 'function-call' || last.unloaded) return false
  const state = callState(last)
  return state === 'stopped' || state === 'unanswered'
}

/**
 * The replies Zen shows: each turn's closing words. An update between calls is
 * a step, except the words that lead up to a question. A turn that was stopped
 * or failed has no closing words, so its last ones stand in. What is still
 * being written waits: until it ends, nothing says whether a call follows, and
 * text that goes away again is worse than text that comes a moment later. A
 * reply that was sent back for not keeping to the asked form is not final.
 */
function finalReplyIds(
  turns: readonly (readonly Message[])[],
  turnActive: boolean,
): Set<string> {
  const ids = new Set<string>()
  // A message sent mid-turn splits a harness turn: the part above it is not
  // over, so nothing in it stands in for closing words.
  const goesOnBelow = new Set<string>()
  // Right after such a message nothing below it is answered yet, so it cannot
  // be told from a new turn: the part above counts as at work too.
  let unanswered = turnActive
  for (let index = turns.length - 1; index >= 0; index--) {
    const active =
      unanswered && (index === turns.length - 1 || !wasCut(turns[index]))
    const next = turns[index + 1]?.[0]
    const sentBack = next?.role === 'user' && next.validation === true
    const harnessTurns = new Set<string>()
    let nextCall: FunctionCallMessage | null = null
    let answered = false
    let lastWords: string | null = null
    for (const message of [...turns[index]].reverse()) {
      if (message.role === 'function-call') nextCall = message
      const harnessTurn = harnessTurnOf(message.id)
      if (harnessTurn) harnessTurns.add(harnessTurn)
      if (message.role !== 'assistant' || isBlank(message)) continue
      if (!sentBack && !(active && message.streaming)) {
        const isStep =
          nextCall !== null || message.stopReason === 'function_call'
        if (!isStep || QUESTION_IDS.has(nextCall?.functionId ?? '')) {
          ids.add(message.id)
          answered = true
        } else if (!harnessTurn || !goesOnBelow.has(harnessTurn)) {
          lastWords ??= message.id
        }
      }
      nextCall = null
    }
    if (lastWords && !answered && !active) ids.add(lastWords)
    if (harnessTurns.size > 0) unanswered = false
    for (const id of harnessTurns) goesOnBelow.add(id)
  }
  return ids
}

/** The steps one turn hides, or shows again because the reader asked. */
export interface HiddenSteps {
  count: number
  open: boolean
  /** Every message of the turn: what opening and closing it names. */
  messageIds: readonly string[]
}

export interface DetailView {
  /** What the list draws, with one marker message per turn that hides steps. */
  messages: Message[]
  /** The turns' steps by marker message id. */
  steps: ReadonlyMap<string, HiddenSteps>
  /** Messages not in `messages`. */
  hiddenIds: ReadonlySet<string>
}

/**
 * A chat at one detail level. The marker stands at the top of its turn, so it
 * never splits a batch of calls and stays put as the turn grows.
 */
export function chatAtDetail(
  messages: Message[],
  detail: ChatDetail,
  context: DetailContext,
): DetailView {
  const steps = new Map<string, HiddenSteps>()
  const hiddenIds = new Set<string>()
  if (detail === 'all') return { messages, steps, hiddenIds }

  const zen = detail === 'zen'
  const turns = turnsOf(messages)
  const replies = zen ? finalReplyIds(turns, context.turnActive) : null
  const shows = (message: Message): boolean => {
    switch (message.role) {
      case 'function-call':
        return showsCall(message, detail, context)
      case 'user':
        return !zen || isPrompt(message)
      case 'assistant':
        return replies?.has(message.id) ?? true
      case 'thought':
        return !zen
      default:
        return !zen || showsNoticeInZen(message)
    }
  }

  const view: Message[] = []
  for (const turn of turns) {
    const hidden = turn.filter((message) => !shows(message))
    const open = turn.some((message) => context.opened.has(message.id))
    const count = hidden.filter(
      (message) =>
        // The reply being written is on its way, not hidden.
        message.role !== 'assistant' ||
        !(isBlank(message) || message.streaming),
    ).length
    if (!open) for (const message of hidden) hiddenIds.add(message.id)
    const drawn = turn.filter((message) => !hiddenIds.has(message.id))
    if (count > 0) {
      const marker: SystemMessage = {
        id: `${turn[0].id}:hidden-steps`,
        role: 'system',
        kind: 'notice',
        content: '',
        createdAt: hidden[0].createdAt,
      }
      steps.set(marker.id, {
        count,
        open,
        messageIds: turn.map((message) => message.id),
      })
      // Above an observer's event: it shares a batch with the calls it set off.
      drawn.splice(isPrompt(turn[0]) ? 1 : 0, 0, marker)
    }
    view.push(...drawn)
  }
  return { messages: view, steps, hiddenIds }
}

/**
 * What the waiting line says while the agent is busy with something hidden:
 * the row that would show it is not there. Null when a row does, or between
 * two steps, where the chat shows the line anyway.
 */
export function hiddenActivity(
  messages: readonly Message[],
  hiddenIds: ReadonlySet<string>,
  phase: TurnVisualPhase,
): string | null {
  const last = messages.at(-1)
  if (!last || !hiddenIds.has(last.id)) return null
  switch (phase) {
    case 'calling':
      return 'calling a function'
    case 'reasoning':
      return 'thinking'
    case 'answering':
      return 'writing the reply'
    default:
      return null
  }
}
