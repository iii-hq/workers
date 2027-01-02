import { useCallback, useEffect, useMemo, useState } from 'react'
import type {
  ChatBackend,
  HeldCall,
  HeldCallDecision,
} from '@/lib/backend/types'
import { isCallSettled } from '@/lib/sessions/entry-mapper'
import type { FunctionCallMessage, Message } from '@/types/chat'

/** A read that fails is tried this often: after 1 s, 2 s, 4 s and so on. Then
 *  the next card, or a reconnect, reads again. */
const READ_TRIES = 6

const NONE: ReadonlyMap<string, HeldCall> = new Map()

/**
 * `messages` with every call of `held` waiting for the person. Its row shows
 * the card; a row, and the list, keep their identity while nothing changes.
 * A card is shown once: a page that opens while the approval gate asks can
 * hold a second row for the same call, and that one is left out.
 */
export function withHeldCalls(
  messages: readonly Message[],
  held: ReadonlyMap<string, HeldCall>,
): Message[] {
  if (held.size === 0) return messages as Message[]
  const asked = new Set<string>()
  const shown = messages.flatMap((message) => {
    if (message.role !== 'function-call' || isCallSettled(message)) {
      return [message]
    }
    const call = message.functionCallId && held.get(message.functionCallId)
    if (!call) return [message]
    if (asked.has(call.questionId)) return []
    asked.add(call.questionId)
    return [waiting(message, call)]
  })
  return asked.size > 0 ? shown : (messages as Message[])
}

const waitingRows = new WeakMap<
  FunctionCallMessage,
  { call: HeldCall; row: FunctionCallMessage }
>()

function waiting(
  message: FunctionCallMessage,
  call: HeldCall,
): FunctionCallMessage {
  const known = waitingRows.get(message)
  if (known?.call.questionId === call.questionId) return known.row
  // Nothing the transcript says of the call: the card counts.
  const row: FunctionCallMessage = {
    id: message.id,
    role: 'function-call',
    createdAt: message.createdAt,
    functionCallId: message.functionCallId,
    functionId: call.functionId,
    input: call.input,
    sessionId: call.sessionId,
    pendingApproval: true,
    running: false,
    heldCall: call,
  }
  waitingRows.set(message, { call, row })
  return row
}

export interface HeldCalls {
  held: ReadonlyMap<string, HeldCall>
  /** Answers a call's card with the choice it has for `decision`; an error
   *  when it has none. */
  answer(call: HeldCall, decision: HeldCallDecision): Promise<void>
}

/**
 * The calls of this chat that the harness holds itself and asks the person
 * about on a card of its own: by a conversation's limits, not by the approval
 * gate. Read again whenever a card opens or settles, in any client.
 */
export function useHeldCalls(
  backend: Pick<ChatBackend, 'heldCalls' | 'answerHeldCall' | 'onAskChanged'>,
  sessionId: string,
): HeldCalls {
  const { heldCalls, answerHeldCall, onAskChanged } = backend
  const [read, setRead] = useState({ sessionId, held: NONE })

  useEffect(() => {
    if (!heldCalls) return
    let live = true
    let request = 0
    let retry: ReturnType<typeof setTimeout> | undefined
    const readHeld = (tries: number) => {
      const mine = ++request
      clearTimeout(retry)
      heldCalls(sessionId).then(
        (held) => {
          if (live && mine === request) setRead({ sessionId, held })
        },
        // An older harness, or one that is away: what was read stands.
        () => {
          if (!live || mine !== request || tries === READ_TRIES) return
          const wait = 1000 * 2 ** (tries - 1)
          retry = setTimeout(() => readHeld(tries + 1), wait)
        },
      )
    }
    const refresh = () => readHeld(1)
    refresh()
    const off = onAskChanged?.(sessionId, refresh)
    return () => {
      live = false
      clearTimeout(retry)
      off?.()
    }
  }, [heldCalls, onAskChanged, sessionId])

  const held = read.sessionId === sessionId ? read.held : NONE
  const answer = useCallback(
    async (call: HeldCall, decision: HeldCallDecision) => {
      const choice = call[decision]
      if (!choice || (call.truncated && decision !== 'deny')) {
        throw new Error(`This card has no "${decision}".`)
      }
      if (!answerHeldCall) throw new Error('This card cannot be answered here.')
      await answerHeldCall(call, choice)
    },
    [answerHeldCall],
  )
  return useMemo(() => ({ held, answer }), [held, answer])
}
