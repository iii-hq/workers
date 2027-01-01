import { Loader2 } from '@iii-workers/icons'
import { type ReactNode, useMemo } from 'react'
import { useClock } from '@/components/chat/background/use-clock'
import { Pressable } from '@/components/ui/Pressable'
import { withoutSecrets } from '@/lib/without-secrets'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { CallRowChevron, FunctionCallStatusIcon } from './CallRow'
import { callWords } from './call-words'
import { rawRedactor } from './renderer-registry'
import { formatRowDuration } from './row-summary'

/** How many of the batch's objects the folded head names before the cut. */
const NAMED = 4

/** What the batch worked on, for the head that hides it: the files, the
 *  commands, else the functions, each once. */
export function groupSubjects(
  calls: readonly FunctionCallMessage[],
  renderers: readonly FunctionCallRenderer[],
): string[] {
  const names: string[] = []
  for (const call of calls) {
    const redact = rawRedactor(renderers, call.functionId)
    const input = redact ? redact(call.input) : call.input
    const words = callWords(call.functionId, input, undefined)
    const name = words.object ?? (words.title ? undefined : call.functionId)
    if (!name || names.includes(name)) continue
    names.push(withoutSecrets(name))
    if (names.length === NAMED) break
  }
  return names
}

/** From the first call to the end of the last one; null when nothing says
 *  when it ended. */
export function groupDuration(
  calls: readonly FunctionCallMessage[],
): number | null {
  const ends = calls.flatMap((call) =>
    typeof call.durationMs === 'number'
      ? [call.createdAt + call.durationMs]
      : [],
  )
  if (ends.length === 0) return null
  const start = Math.min(...calls.map((call) => call.createdAt))
  const took = Math.max(...ends) - start
  return took > 0 ? took : null
}

/**
 * The row over a batch of calls: what the agent is calling while it runs,
 * then how many steps it took, over what, and how long.
 */
export function CallGroupHead({
  calls,
  renderers,
  live,
  words,
  failed,
  expanded,
  canCollapse,
  label,
  controls,
  onToggle,
}: {
  calls: readonly FunctionCallMessage[]
  renderers: readonly FunctionCallRenderer[]
  live: boolean
  /** "Calling 4 functions" or "4 steps", with its animated count. */
  words: ReactNode
  failed: number
  expanded: boolean
  canCollapse: boolean
  label: string
  controls: string
  onToggle: () => void
}) {
  const now = useClock(live)
  const subjects = useMemo(
    () => (live || expanded ? [] : groupSubjects(calls, renderers)),
    [live, expanded, calls, renderers],
  )
  const elapsed = live
    ? calls.length > 0
      ? Math.max(0, now - Math.min(...calls.map((call) => call.createdAt)))
      : null
    : groupDuration(calls)
  return (
    <Pressable
      aria-expanded={expanded}
      aria-disabled={!canCollapse || undefined}
      aria-label={label}
      aria-controls={controls}
      onClick={canCollapse ? onToggle : undefined}
      tabIndex={canCollapse ? undefined : -1}
      className="chat-tool-group__head"
    >
      {live ? (
        <span className="chat-tool-row__status grid size-4 place-items-center">
          <Loader2
            aria-hidden
            className="size-4 animate-spin text-ink-faint motion-reduce:animate-none"
          />
        </span>
      ) : (
        <FunctionCallStatusIcon status="done" glyph="steps" />
      )}
      <span className="chat-tool-group__label">{words}</span>
      <span className="chat-tool-group__subjects">{subjects.join(' · ')}</span>
      {failed > 0 ? (
        <span className="chat-tool-group__failed" data-failed-count={failed}>
          {failed} failed
        </span>
      ) : null}
      {elapsed !== null && elapsed >= 1000 ? (
        <span
          className="chat-tool-group__time"
          data-beside-failure={failed > 0 || undefined}
        >
          {formatRowDuration(
            live ? Math.floor(elapsed / 1000) * 1000 : elapsed,
          )}
        </span>
      ) : null}
      <CallRowChevron open={expanded} />
    </Pressable>
  )
}
