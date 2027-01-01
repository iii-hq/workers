import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { commandFailure } from './command-outcome'
import { isErrorOutput } from './FunctionCallCard'
import { rowSummaryOf } from './renderer-registry'

/** Whether a finished call went wrong, by every sign there is of it. */
export function callFailed(
  renderers: readonly FunctionCallRenderer[],
  call: FunctionCallMessage,
): boolean {
  if (call.running || call.pendingApproval) return false
  // All a placeholder keeps of its result.
  if (call.failed) return true
  if (call.unloaded && call.output === undefined) return false
  return (
    isErrorOutput(call.output) ||
    commandFailure(call) !== null ||
    rowSummaryOf(renderers, call)?.failed === true
  )
}
