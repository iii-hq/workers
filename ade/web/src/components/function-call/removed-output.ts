/**
 * A result whose output was removed to save disk space (session-manager's
 * `cleanup::cut_output`). Its `content` is a one-line note and its `details`
 * is `{ output_removed: { original_bytes, at, exit_code?, … } }` instead of
 * what the function returned, so no renderer may read it.
 */

import { unreadOutput } from '@/components/function-call/row-summary'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'

export interface RemovedOutput {
  /** What to show in its place. */
  note: string
  exitCode?: number
}

/** The note of a removed output, or null for any other output. */
export function removedOutput(output: unknown): RemovedOutput | null {
  if (!output || typeof output !== 'object') return null
  const { content, details } = output as {
    content?: unknown
    details?: unknown
  }
  if (!details || typeof details !== 'object') return null
  const removed = (details as { output_removed?: unknown }).output_removed
  if (!removed || typeof removed !== 'object') return null
  const { original_bytes, exit_code } = removed as {
    original_bytes?: unknown
    exit_code?: unknown
  }
  if (typeof original_bytes !== 'number') return null
  const block = Array.isArray(content)
    ? (content[0] as { text?: unknown } | null | undefined)
    : undefined
  // The brackets set the note apart for the model.
  const note =
    typeof block?.text === 'string'
      ? block.text.replace(/^\[|\]$/g, '')
      : 'Output removed to save disk space'
  return typeof exit_code === 'number'
    ? { note, exitCode: exit_code }
    : { note }
}

/**
 * `renderer`, never handed a removed output: it draws nothing for one, so the
 * card shows the note, and names the row as it does for a result that is not
 * loaded yet, from the arguments alone.
 */
export function withoutRemovedOutputs(
  renderer: FunctionCallRenderer,
): FunctionCallRenderer {
  const isRemoved = (message: FunctionCallMessage) =>
    removedOutput(message.output) !== null
  return {
    ...renderer,
    tryRender: (message) =>
      isRemoved(message) ? null : renderer.tryRender(message),
    tryRenderPreview: renderer.tryRenderPreview
      ? (message) =>
          isRemoved(message)
            ? null
            : (renderer.tryRenderPreview?.(message) ?? null)
      : undefined,
    tryRenderDisplay: renderer.tryRenderDisplay
      ? (message) =>
          isRemoved(message)
            ? null
            : (renderer.tryRenderDisplay?.(message) ?? null)
      : undefined,
    rowSummary: renderer.rowSummary
      ? (message) =>
          renderer.rowSummary?.(
            isRemoved(message)
              ? { ...message, output: unreadOutput(false) }
              : message,
          ) ?? null
      : undefined,
  }
}
