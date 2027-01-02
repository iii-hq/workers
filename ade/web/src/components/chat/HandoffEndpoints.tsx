/*
 * Adapted from T3 Code's HandoffEndpoint. Both names and models appear
 * alongside the harness logos. Copyright (c) 2026 T3 Tools Inc.
 * MIT License, see ade/NOTICE.
 */
import { ArrowRight } from '@iii-workers/icons'
import type { HarnessEntry } from '@/lib/harnesses'
import type { HandoverAgent } from '@/lib/sessions/handover'
import { HarnessMark } from './HarnessMark'
import { modelNameOfId } from './model-picker-presentation'

export function HandoffEndpoints({
  source,
  target,
  oldAgent,
  newAgent,
}: {
  source: HarnessEntry
  target: HarnessEntry
  oldAgent: HandoverAgent
  newAgent: HandoverAgent
}) {
  return (
    <span className="inline-flex min-w-0 flex-wrap items-center gap-x-1.5">
      <span className="sr-only"> from </span>
      <HandoffEndpoint harness={source} agent={oldAgent} />
      <span className="inline-flex min-w-0 items-start gap-1.5">
        <span className="flex h-lh shrink-0 items-center">
          <ArrowRight aria-hidden className="size-4 shrink-0" />
        </span>
        <span className="sr-only"> to </span>
        <HandoffEndpoint harness={target} agent={newAgent} />
      </span>
    </span>
  )
}

function HandoffEndpoint({
  harness,
  agent,
}: {
  harness: HarnessEntry
  agent: HandoverAgent
}) {
  const more = [
    agent.model ?? (agent.modelId && modelNameOfId(agent.modelId)),
    agent.account ? `account ${agent.account}` : undefined,
  ].filter(Boolean)
  return (
    <span className="inline-flex min-w-0 items-start gap-1.5">
      {/* As high as one line of the text, so a long name wraps below it. */}
      <span className="flex h-lh shrink-0 items-center">
        <HarnessMark harness={harness} />
      </span>
      <span className="min-w-0 wrap-anywhere">
        <span className="font-medium text-ink">{harness.name}</span>
        {more.map((part) => ` · ${part}`)}
      </span>
    </span>
  )
}
