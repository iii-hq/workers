/**
 * Which calls of a batch stand next to each other as one row: observes set up
 * together, sub-agents sent together, attempts at the same thing, and files
 * read one after the other.
 */
import type { FunctionCallMessage } from '@/types/chat'
import { callWords } from './call-words'
import { OBSERVE_FUNCTION_ID } from './observe-title'

export type CallRunKind = 'observes' | 'agents' | 'attempts' | 'reads'

export const SPAWN_FUNCTION_ID = 'harness::spawn'

const settled = (call: FunctionCallMessage) =>
  !call.running && !call.pendingApproval

/** A file read and nothing more to say about it: no sentence of the agent's. */
function isPlainRead(call: FunctionCallMessage): boolean {
  return (
    settled(call) &&
    !call.unloaded &&
    !call.description?.trim() &&
    callWords(call.functionId, call.input, undefined).glyph === 'read' &&
    callWords(call.functionId, call.input, undefined).object !== undefined
  )
}

function inputKey(call: FunctionCallMessage): string | null {
  if (call.input === undefined) return null
  try {
    return JSON.stringify(call.input)
  } catch {
    return null
  }
}

/** The same thing tried again: the agent says so with the same sentence, or
 *  sends the same arguments to the same function. */
function triesAgain(
  previous: FunctionCallMessage,
  call: FunctionCallMessage,
): boolean {
  if (previous.functionId !== call.functionId) return false
  const words = call.description?.trim()
  const before = previous.description?.trim()
  if (words || before) return words === before
  const key = inputKey(call)
  return key !== null && key === inputKey(previous)
}

/** Whether `call` belongs in one row with the call right before it. */
export function callRunKind(
  previous: FunctionCallMessage,
  call: FunctionCallMessage,
  failed: (call: FunctionCallMessage) => boolean,
): CallRunKind | null {
  const same = previous.functionId === call.functionId
  if (same && call.functionId === OBSERVE_FUNCTION_ID) return 'observes'
  if (same && call.functionId === SPAWN_FUNCTION_ID)
    return settled(previous) &&
      settled(call) &&
      !failed(previous) &&
      !failed(call)
      ? 'agents'
      : null
  if (settled(previous) && failed(previous) && triesAgain(previous, call))
    return 'attempts'
  return isPlainRead(previous) &&
    isPlainRead(call) &&
    !failed(previous) &&
    !failed(call)
    ? 'reads'
    : null
}

export interface CallRun<Entry> {
  /** Absent for a row that stands alone. */
  kind?: CallRunKind
  entries: Entry[]
}

/**
 * The rows of a batch in order, neighbours of one kind together. `callOf`
 * gives the call of an entry, or null for an entry that is not one (an
 * observer that fired): that one always stands alone.
 */
export function callRuns<Entry>(
  entries: readonly Entry[],
  callOf: (entry: Entry) => FunctionCallMessage | null,
  failed: (call: FunctionCallMessage) => boolean,
): CallRun<Entry>[] {
  const runs: CallRun<Entry>[] = []
  for (const entry of entries) {
    const run = runs.at(-1)
    const previous = run && callOf(run.entries[run.entries.length - 1])
    const call = callOf(entry)
    const kind = previous && call ? callRunKind(previous, call, failed) : null
    if (run && kind && (run.kind === undefined || run.kind === kind)) {
      run.kind = kind
      run.entries.push(entry)
    } else runs.push({ entries: [entry] })
  }
  return runs
}
