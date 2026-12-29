import type { FunctionCallMessage } from '@/types/chat'

/**
 * Whether a call that succeeded reports a command that did not. The call's
 * output is no `{ error }` then: only the exit code tells.
 */

const RUNS_COMMAND = new Set([
  'shell::exec',
  'sandbox::exec',
  'sandbox::run',
  'code-runner::run',
  'sandbox-code-runner::run',
])
const REPORTS_JOB = 'shell::status'

/** Calls that can succeed and still say, in their result, that it went wrong:
 *  commands, and batches whose entries fail one by one. */
const REPORTS_FAILURE = new Set([
  ...RUNS_COMMAND,
  REPORTS_JOB,
  'agent::execute',
  'coder::create-file',
  'coder::update-file',
  'coder::delete-file',
  'coder::move',
  'shell::fs::sed',
  'web::fetch',
])

export const reportsFailure = (functionId: string): boolean =>
  REPORTS_FAILURE.has(functionId)

/** The last line the worker writes to a job it ended by itself (`exec_bg.rs`). */
const WORKER_ENDED_JOB =
  /(?:^|\n)background job (?:exceeded the host hard cap|was stopped by signal)[^\n]*\s*$/

type Fields = Record<string, unknown>
const fields = (value: unknown): Fields =>
  value && typeof value === 'object' ? (value as Fields) : {}

/**
 * How a command ended when it did not go well: `exit 3`, `timed out`. Whatever
 * function ran it: a result with an exit code is a command's.
 */
export function commandFailure({
  functionId,
  output,
}: Pick<FunctionCallMessage, 'functionId' | 'output'>): string | null {
  const envelope = fields(output)
  const answer = 'details' in envelope ? fields(envelope.details) : envelope
  const result = functionId === REPORTS_JOB ? fields(answer.job) : answer
  const { exit_code: exit, timed_out: timedOut, status, state } = result
  if (timedOut === true) return 'timed out'
  // A code runner says -1 where the others say null: a signal ended it.
  if (typeof exit === 'number' && exit >= 0) {
    return exit === 0 ? null : `exit ${exit}`
  }
  // Something that names its state may still run without a code, or was ended
  // because somebody asked for it (`stopped`, `cancelled`).
  const named = status ?? state
  if (named === 'failed') return 'failed'
  if (named === 'timed_out') return 'timed out'
  if (named === 'killed') {
    // The shell's word for a job that was ended on request, too.
    const asked =
      functionId === REPORTS_JOB && !WORKER_ENDED_JOB.test(`${result.stderr}`)
    return asked ? null : 'killed'
  }
  if (named !== undefined) return null
  return exit === null || typeof exit === 'number' ? 'killed' : null
}
