import {
  rawRedactor,
  rowSummaryOf,
} from '@/components/function-call/renderer-registry'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'

/**
 * One call as the sentence a screen reader hears for it, as its row shows it:
 * the words of the worker that owns the function, else what the agent said it
 * does, else the function's id. The one place a spoken step gets its wording. The worker
 * sees the call as its row does, after `redactRaw`.
 */
export function stepWords(
  call: FunctionCallMessage,
  renderers: readonly FunctionCallRenderer[],
): string {
  const redact = rawRedactor(renderers, call.functionId)
  const shown = redact
    ? { ...call, input: redact(call.input), output: redact(call.output) }
    : call
  return (
    rowSummaryOf(renderers, shown)?.title ??
    (call.description?.trim() || call.functionId)
  )
}
