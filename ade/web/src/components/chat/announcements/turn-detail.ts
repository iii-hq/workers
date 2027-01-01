/*
 * From T3 Code (apps/web/src/components/chat/turnDetailAnnouncement.ts),
 * adapted to this transcript.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { isErrorOutput } from '@/components/function-call/FunctionCallCard'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { isTodoCall } from '../checklist/checklist'

/** The step the agent is on: a call, or its reasoning, which is never read out. */
export interface TurnStep {
  readonly id: string
  readonly call: FunctionCallMessage | null
}

/** Each row of the turn at the last look, and whether it was a finished message. */
export type TurnRows = ReadonlyMap<string, boolean>

export interface TurnDetail {
  readonly rows: TurnRows
  /** Markdown of the messages that finished since the last look, oldest first. */
  readonly messages: readonly string[]
  readonly step: TurnStep | null
}

/** Calls whose own words are spoken elsewhere: the question, and the checklist. */
function spokenElsewhere(call: FunctionCallMessage): boolean {
  return (
    call.functionId === 'harness::ask' ||
    call.functionId === 'harness__ask' ||
    isTodoCall(call)
  )
}

/** The arguments are still arriving, so the description may be half a sentence. */
function stillWritten(call: FunctionCallMessage): boolean {
  const { input } = call
  return (
    call.unresolvedTarget === true ||
    (typeof input === 'object' && input !== null && '_streaming' in input)
  )
}

function stepOf(message: Message): TurnStep | null {
  if (message.role === 'thought') return { id: message.id, call: null }
  if (message.role !== 'function-call') return null
  if (
    spokenElsewhere(message) ||
    stillWritten(message) ||
    // Said as the thing to decide; once decided, the step goes on.
    message.pendingApproval ||
    message.unloaded ||
    message.failed ||
    isErrorOutput(message.output)
  ) {
    return null
  }
  // A row made for an approval takes the transcript's id later; the call's stays.
  return { id: message.functionCallId ?? message.id, call: message }
}

/** An approval that beats the transcript leaves a second row for its call, without a description. */
function named(step: TurnStep, messages: readonly Message[]): TurnStep {
  const id = step.call?.functionCallId
  if (id === undefined || step.call?.description) return step
  const twin = messages.find(
    (message): message is FunctionCallMessage =>
      message.role === 'function-call' &&
      message.functionCallId === id &&
      message.description !== undefined,
  )
  return twin ? { ...step, call: twin } : step
}

/**
 * What the newest turn holds beyond its status. A message counts as finished
 * once the agent went on working after it; the turn's last message never does,
 * its ending is said instead. One is news only when it comes after a row known
 * from the last look (`known`), unlike history loaded above it, and nothing is
 * on the first look (`null`).
 */
export function turnDetail(
  messages: readonly Message[],
  known: TurnRows | null,
): TurnDetail {
  const rows = new Map<string, boolean>()
  const finished: { id: string; text: string; fresh: boolean }[] = []
  let step: TurnStep | null | undefined
  let continued = false
  let fresh = true
  let index = messages.length - 1
  for (; index >= 0; index--) {
    const message = messages[index]
    if (known?.has(message.id)) fresh = false
    if (message.role === 'user') {
      rows.set(message.id, false)
      break
    }
    // Notices sit beside the turn's steps without being one.
    if (message.role === 'system') continue
    if (step === undefined) step = stepOf(message)
    const done =
      message.role === 'assistant' &&
      (continued ||
        (!message.streaming && message.stopReason === 'function_call'))
    if (message.role === 'assistant' && done) {
      finished.push({ id: message.id, text: message.content, fresh })
    }
    rows.set(message.id, done)
    continued = true
  }
  // A new turn's rows are news only if something before it was known.
  for (; fresh && index >= 0; index--) {
    if (known?.has(messages[index].id)) fresh = false
  }
  const anchored = known !== null && !fresh
  return {
    rows,
    messages: anchored
      ? finished
          .filter(
            (message) =>
              known.get(message.id) !== true &&
              (message.fresh || known.has(message.id)),
          )
          .map((message) => message.text)
          .reverse()
      : [],
    step: step ? named(step, messages) : null,
  }
}
