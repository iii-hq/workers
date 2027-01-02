/**
 * A call that waits for a person reaches the page twice: from the transcript,
 * as part of the reply that makes it, and from the approval gate, which says
 * that it waits. Whichever comes second has to find the row of the first, or
 * the call stands there twice.
 *
 * A call id alone doesn't say which call it is: some models use the same ids
 * again in the next turn, and a chat shows its sub-agents' waiting calls too.
 * Where it isn't certain, the gate's row stays a row of its own: better two
 * rows than a question nobody sees.
 */

import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  belongsToEntry,
  carryLiveCall,
  entryIdOfMessage,
  isCallSettled,
  isEntryRow,
} from './entry-mapper'
import { heldCall } from './stored-records'

const isCall = (m: Message): m is FunctionCallMessage =>
  m.role === 'function-call'

/** One call among all sessions. */
export const callKey = (sessionId: string, functionCallId: string) =>
  `${sessionId}:${functionCallId}`

const isWaiting = (row: FunctionCallMessage) =>
  row.pendingApproval === true && !isCallSettled(row)

/** Whether a row is of the turn the gate names. Undefined where the row
 * doesn't say: the gate's own rows keep the turn, and the entries of a turn
 * carry it in their id (the harness's and acp-client's). */
const ofTurn = (row: FunctionCallMessage, turnId: string | undefined) => {
  if (!turnId) return undefined
  if (row.turnId) return row.turnId === turnId
  return row.id.startsWith('e_t_')
    ? row.id.startsWith(`e_${turnId}_`)
    : undefined
}

const sameId = (
  a: FunctionCallMessage,
  b: FunctionCallMessage,
  sessionId: string,
) =>
  a.functionCallId === b.functionCallId &&
  (a.sessionId ?? sessionId) === (b.sessionId ?? sessionId)

const sameWork = (row: FunctionCallMessage, call: FunctionCallMessage) =>
  row.functionId === call.functionId &&
  JSON.stringify(row.input) === JSON.stringify(call.input)

/**
 * The row the messages already have for a waiting call, whose `createdAt` is
 * the time the gate began to hold it. `over`: it has its result, the gate's
 * word came late. Undefined: no row yet. An id is unique within a turn, so a
 * call of another turn is another call. Where a row doesn't tell its turn, a
 * finished call from before a message that is older than the question counts
 * as one. So does an unfinished one from there that did something else: it was
 * cut off.
 */
export function placeOfWaitingCall(
  messages: Message[],
  call: FunctionCallMessage,
  sessionId: string,
): { at: number; over: boolean } | undefined {
  if (!call.functionCallId) return undefined
  let earlier = false
  for (let at = messages.length - 1; at >= 0; at--) {
    const m = messages[at]
    if (m.role === 'user' && m.createdAt <= call.createdAt) earlier = true
    if (!isCall(m) || !sameId(m, call, sessionId)) continue
    const sameTurn = ofTurn(m, call.turnId)
    if (sameTurn === false) return undefined
    if (isCallSettled(m))
      return earlier && !sameTurn ? undefined : { at, over: true }
    if (sameTurn || m.pendingApproval) return { at, over: false }
    // A row of the gate's own that was decided, as a sub-agent's call in its
    // parent's chat, never hears of its result.
    const decided = !isEntryRow(m)
    return (earlier || decided) && !sameWork(m, call)
      ? undefined
      : { at, over: false }
  }
  return undefined
}

/** The row of a call that doesn't wait. */
function rowOfCall(
  messages: Message[],
  call: FunctionCallMessage,
  sessionId: string,
): number | undefined {
  const rows = messages.flatMap((m, at) =>
    isCall(m) && sameId(m, call, sessionId) ? [{ m, at }] : [],
  )
  // A result that came before its call has a row of its own: it goes to the
  // row that has the same result, or to an open call of its turn.
  if (call.id === call.resultEntryId) {
    const same = rows.find(({ m }) => m.resultEntryId === call.id)
    const open = rows.find(
      ({ m }) =>
        !isCallSettled(m) &&
        call.id.startsWith(
          `${entryIdOfMessage(m.id).split('_', 3).join('_')}_`,
        ),
    )
    return (same ?? open)?.at
  }
  return rows.filter(({ m }) => ofTurn(m, call.turnId) !== false).at(-1)?.at
}

const replaceAt = (messages: Message[], at: number, row: Message) =>
  messages.map((m, i) => (i === at ? row : m))

/** Append the gate's row for a waiting call, or put its question on the row
 * the call has already. */
export function appendWaitingCall(
  messages: Message[],
  call: FunctionCallMessage,
  sessionId: string,
): Message[] {
  const place = placeOfWaitingCall(messages, call, sessionId)
  if (!place) return [...messages, call]
  const row = messages[place.at]
  if (place.over || !isCall(row)) return messages
  return replaceAt(messages, place.at, {
    ...row,
    running: false,
    pendingApproval: true,
    ...heldCall(call, row),
    sessionId: call.sessionId ?? row.sessionId,
    namespace: call.namespace,
    calledNamespace: row.calledNamespace ?? call.calledNamespace,
    filesystemAccess: call.filesystemAccess,
    pendingAt: call.pendingAt,
  })
}

/** Whether the page has a later result of the call than the window's row. */
export function isResultOutdated(
  row: FunctionCallMessage,
  page: FunctionCallMessage,
): boolean {
  return (
    page.resultRevision !== undefined &&
    page.resultRevision > (row.resultRevision ?? -1)
  )
}

/**
 * A transcript was read: what the window knows of its calls and the read
 * doesn't. No read says that a call waits, so a question stays; the chat asks
 * the gate after each read, and its list takes away what is decided.
 *
 * `joined`: the gate's own rows that have a row of the read now. A waiting one
 * joins only when that row takes over its question.
 */
export function keepCalls(
  read: Message[],
  window: Message[],
  sessionId: string,
): { messages: Message[]; joined: ReadonlySet<string> } {
  const inWindow = window.filter(isCall)
  const inRead = new Set(read.map((m) => entryIdOfMessage(m.id)))
  const messages = read.map((m) => {
    if (!isCall(m) || !m.functionCallId) return m
    const entryId = entryIdOfMessage(m.id)
    const known = inWindow.find(
      (l) => sameId(l, m, sessionId) && belongsToEntry(l.id, entryId),
    )
    return known ? keepOfRow(m, known) : m
  })
  const joined = new Set<string>()
  for (const own of inWindow) {
    if (!own.functionCallId || inRead.has(own.id)) continue
    if (isEntryRow(own)) continue
    const at = isWaiting(own)
      ? placeOfWaitingCall(messages, own, sessionId)?.at
      : rowOfCall(messages, own, sessionId)
    if (at === undefined) continue
    const row = messages[at]
    if (!isCall(row)) continue
    // A result alone can't stand in for a call the read left out.
    const bare = own.id === own.resultEntryId && row.unloaded === true
    if (row.brief && own.output !== undefined) {
      messages[at] = keepOfRow(row, own)
    } else if (!bare && (own.output !== undefined || !isCallSettled(row))) {
      messages[at] = carryLiveCall(row, own)
    } else {
      messages[at] = {
        ...row,
        calledNamespace: row.calledNamespace ?? own.calledNamespace,
      }
    }
    joined.add(own.id)
  }
  return { messages, joined }
}

/** The page and the window have a row for the same call. */
function keepOfRow(
  row: FunctionCallMessage,
  known: FunctionCallMessage,
): FunctionCallMessage {
  // Only the approval may have said that the call is for another machine.
  const m =
    known.calledNamespace && !row.calledNamespace
      ? { ...row, calledNamespace: known.calledNamespace }
      : row
  // An update brought the call whole while the read left its result out: the
  // window may have that result already.
  if (
    m.unloaded &&
    m.input !== undefined &&
    (!known.unloaded || m.brief) &&
    known.output !== undefined &&
    (!m.resultEntryId || m.resultEntryId === known.resultEntryId) &&
    !isResultOutdated(known, m)
  )
    return {
      ...m,
      output: known.output,
      brief: undefined,
      resultRevision: known.resultRevision ?? m.resultRevision,
      durationMs: known.durationMs,
      running: false,
      unloaded: false,
    }
  if (!isWaiting(known) || m.unloaded || isCallSettled(m)) return m
  return {
    ...m,
    pendingApproval: true,
    running: false,
    ...heldCall(known, m),
    sessionId: known.sessionId ?? m.sessionId,
    namespace: known.namespace,
    filesystemAccess: known.filesystemAccess,
    pendingAt: known.pendingAt,
  }
}

/**
 * The rows that ask although the gate's list doesn't name their call: decided
 * or stopped out of sight. `held` has the `callKey` of every call that waits,
 * and its turn: a row of another turn asks for a call that is over.
 */
export function rowsNoLongerHeld(
  messages: Message[],
  held: ReadonlyMap<string, string>,
  sessionId: string,
): FunctionCallMessage[] {
  return messages.filter((m): m is FunctionCallMessage => {
    if (!isCall(m) || !m.pendingApproval || !m.functionCallId) return false
    const key = callKey(m.sessionId ?? sessionId, m.functionCallId)
    return !held.has(key) || ofTurn(m, held.get(key)) === false
  })
}
