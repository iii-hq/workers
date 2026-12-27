import { isErrorOutput } from '@/components/function-call/FunctionCallCard'
import { SEND_MESSAGE_ID } from '@/lib/sessions/entry-mapper'
import type { FunctionCallMessage, Message } from '@/types/chat'

/** The tool with which another harness's agent calls any function by its id. */
const GENERAL_TOOL = 'iii_call'

interface CallInput {
  function?: unknown
  message?: unknown
  payload?: { message?: unknown } | null
}

/**
 * The text a `harness::message` call of another harness sends, whose agent
 * calls it as an MCP tool: by a name that ends in the id
 * (`iii-chat::harness::message`), or through a tool that names it. `undefined`
 * for any other call, also one that passes the same text on, such as a mail.
 */
function toolText(call: FunctionCallMessage): unknown {
  const input = call.input as CallInput | null | undefined
  if (call.functionId.endsWith(`::${SEND_MESSAGE_ID}`)) return input?.message
  return input?.function === SEND_MESSAGE_ID
    ? input.payload?.message
    : undefined
}

/**
 * Whether `call` is another harness's call of `tool` whose arguments a page of
 * history left out: only its name is known.
 */
function isElided(call: FunctionCallMessage, tool: string): boolean {
  return (
    call.unloaded === true &&
    call.input === undefined &&
    call.functionId.endsWith(`::${tool}`)
  )
}

/**
 * The transcript with each message sent by `harness::message` in the place of
 * the call that sent it. The message is stored after the whole reply that made
 * the call, so a question asked in the same reply would stand above the draft
 * it is about.
 *
 * A call that waits for an approval or failed stays, and so does one that sent
 * nothing yet. A tool of another harness has an id of its own and can answer
 * that the call still waits: there, only its text on show tells. Where a page
 * of history left the texts out, a turn's calls and messages pair by their
 * order, and only when there are as many of one as of the other: with a call
 * that sent nothing, nobody can tell which one it was. Nor can they in a turn
 * with a call that may have sent one through a general tool.
 */
export function withSentInPlace(messages: Message[]): Message[] {
  if (!messages.some((m) => m.role === 'assistant' && m.sent)) return messages
  const out: (Message | null)[] = []
  // Latest first: ids and texts can come again in a later turn.
  const calls: { at: number; call: FunctionCallMessage }[] = []
  // Of the turn being read: calls without their text, messages without a call.
  let textless: number[] = []
  let unpaired: number[] = []
  let unnamed = false
  const pairByOrder = () => {
    if (
      !unnamed &&
      textless.length === unpaired.length &&
      textless.every((at, i) => at < unpaired[i])
    ) {
      for (const [i, at] of textless.entries()) {
        out[at] = out[unpaired[i]]
        out[unpaired[i]] = null
      }
    }
    textless = []
    unpaired = []
    unnamed = false
  }
  for (const m of messages) {
    if (m.role === 'user') pairByOrder()
    if (m.role === 'assistant' && m.sent) {
      const { callId } = m.sent
      const index = calls.findIndex(({ call }) =>
        callId !== undefined
          ? call.functionCallId === callId
          : toolText(call) === m.content,
      )
      if (index !== -1) {
        out[calls[index].at] = m
        calls.splice(index, 1)
        continue
      }
      if (callId === undefined) unpaired.push(out.length)
    }
    if (
      m.role === 'function-call' &&
      !m.pendingApproval &&
      !m.failed &&
      !isErrorOutput(m.output)
    ) {
      if (isElided(m, GENERAL_TOOL)) unnamed = true
      if (isElided(m, SEND_MESSAGE_ID)) textless.push(out.length)
      else if (m.functionId === SEND_MESSAGE_ID || toolText(m) !== undefined)
        calls.unshift({ at: out.length, call: m })
    }
    out.push(m)
  }
  pairByOrder()
  // The same text sent again in one turn is one message, already on show.
  for (const { at, call } of calls) {
    const settled =
      call.resultEntryId !== undefined || call.output !== undefined
    if (call.functionId === SEND_MESSAGE_ID && settled) out[at] = null
  }
  return out.filter((m) => m !== null)
}
