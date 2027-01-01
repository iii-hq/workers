import { Fragment } from 'react'
import { withoutSecrets } from '@/lib/without-secrets'
import type { FunctionCallMessage } from '@/types/chat'
import { CallFold, type CallFoldProps } from './CallFold'
import type { FunctionCallStatus } from './CallRow'
import { isErrorOutput } from './FunctionCallCard'
import { observeRowTitle } from './observe-title'

/** What one observe watches, in its row's words: the function id, else the
 * intent its description names, else nothing yet. */
function observedName(call: FunctionCallMessage): string | null {
  const words = call.description?.trim() ?? ''
  const title = observeRowTitle(
    call.input,
    call.pendingApproval ? words : withoutSecrets(words),
  )
  if (!title) return null
  return 'functionId' in title
    ? title.functionId
    : 'intent' in title
      ? title.intent
      : null
}

export interface ObserveRunSummary {
  /** Distinct observed names in first-seen order, with how many observes
   * named each. */
  entries: Array<{ name: string; count: number }>
  /** Observes whose function is not known yet (arguments still loading). */
  unnamed: number
  status: FunctionCallStatus
  failed: number
}

export function summarizeObserveRun(
  calls: readonly FunctionCallMessage[],
): ObserveRunSummary {
  const entries: ObserveRunSummary['entries'] = []
  let unnamed = 0
  let failed = 0
  let pending = false
  let running = false
  for (const call of calls) {
    const name = observedName(call)
    if (name === null) unnamed++
    else {
      const entry = entries.find((e) => e.name === name)
      if (entry) entry.count++
      else entries.push({ name, count: 1 })
    }
    if (call.pendingApproval) pending = true
    else if (call.running) running = true
    else if (!call.unloaded && isErrorOutput(call.output)) failed++
  }
  return {
    entries,
    unnamed,
    failed,
    status: pending
      ? 'pending'
      : running
        ? 'running'
        : failed
          ? 'error'
          : 'done',
  }
}

/** "Observing 6 functions", or the one function a run observes repeatedly. */
export function observeRunTitle(summary: ObserveRunSummary): string {
  const { entries, unnamed } = summary
  if (entries.length === 1 && unnamed === 0) {
    return `Observing ${entries[0].name}`
  }
  const count = entries.length + unnamed
  return `Observing ${count} ${count === 1 ? 'function' : 'functions'}`
}

/** Every observed function, repeats as `×N`, so nothing the individual
 * rows said is lost while they are folded away. */
export function observeRunNames(summary: ObserveRunSummary): string[] {
  const { entries, unnamed } = summary
  if (entries.length === 1 && unnamed === 0) {
    // The title already names the function: say how many observers.
    return [`${entries[0].count} observers`]
  }
  return [
    ...entries.map((e) => (e.count > 1 ? `${e.name} ×${e.count}` : e.name)),
    ...(unnamed > 0 ? [`${unnamed} loading`] : []),
  ]
}

export function observeRunSubtext(summary: ObserveRunSummary): string {
  const list = observeRunNames(summary).join(', ')
  return summary.failed > 0 ? `${list} · ${summary.failed} failed` : list
}

/**
 * Consecutive `harness::observe` calls as one row: "Observing 6 functions"
 * over a line that names every observed function. It opens to the individual
 * rows, each still its own card with its own details.
 */
export function ObserveRunCard({
  calls,
  children,
  ...fold
}: {
  calls: readonly FunctionCallMessage[]
} & Pick<CallFoldProps, 'children' | 'defaultOpen' | 'forceOpen' | 'onOpen'>) {
  const summary = summarizeObserveRun(calls)
  const title = observeRunTitle(summary)
  return (
    <CallFold
      {...fold}
      kind="observe-run"
      count={calls.length}
      status={summary.status}
      glyph="observe"
      activity="observer-registration"
      title={title}
      line={
        <span data-observe-run-list="">
          {observeRunNames(summary).map((name, index) => (
            <Fragment key={name}>
              {index > 0 ? ', ' : null}
              <span className="chat-observe-run__name">{name}</span>
            </Fragment>
          ))}
          {summary.failed > 0 ? ` · ${summary.failed} failed` : null}
        </span>
      }
      label={`${title}: ${observeRunSubtext(summary)} · show each observe`}
    >
      {children}
    </CallFold>
  )
}
