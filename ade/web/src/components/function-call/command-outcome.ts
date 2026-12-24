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

type Fields = Record<string, unknown>
const fields = (value: unknown): Fields =>
  value && typeof value === 'object' ? (value as Fields) : {}

/** How the command ended when it did not go well: `exit 3`, `timed out`. */
export function commandFailure({
  functionId,
  output,
}: Pick<FunctionCallMessage, 'functionId' | 'output'>): string | null {
  const job = functionId === REPORTS_JOB
  if (!job && !RUNS_COMMAND.has(functionId)) return null
  const envelope = fields(output)
  const answer = 'details' in envelope ? fields(envelope.details) : envelope
  const result = job ? fields(answer.job) : answer
  const { exit_code: exit, timed_out: timedOut, status } = result
  if (timedOut === true) return 'timed out'
  if (typeof exit === 'number') return exit === 0 ? null : `exit ${exit}`
  // A job without an exit code may still run, or was ended on request.
  if (job) return status === 'failed' ? 'failed' : null
  // Null is a command that a signal ended.
  return exit === null ? 'killed' : null
}
