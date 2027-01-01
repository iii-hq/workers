/**
 * Pure translator from the harness/approval events the console observes
 * around a turn to ade/web's `StreamEvent` contract.
 *
 * Transcript CONTENT (assistant text, thinking, function-call blocks, function
 * results) renders from `session::on-message-added` /
 * `session::on-message-updated` reconciled by the conversations layer — NOT
 * from this translator. These events carry only the ephemeral turn surface:
 *
 *   - `approval::on-pending-created`  → `fcall-start { pendingApproval: true }`
 *   - `approval::on-pending-resolved` → `fcall-approval-cleared`
 *   - `harness::on-turn-completed`    → `assistant-end` (+ `stop-reason` when
 *                                       the turn failed / was cancelled)
 *   - `harness::send` response        → `turn-status` (accepted/merged/queued)
 *   - `harness::on-turn-started`      → `turn-status { phase: 'started' }`
 *
 * The translator is stateless: the gate's events are discrete create/resolve
 * events, so no list-diffing is needed.
 */

import type {
  PendingApprovalRecord,
  PendingResolvedEvent,
  TurnCompletedEvent,
  TurnStartedEvent,
} from '@/types/iii-agent-event'
import type { HarnessSendResponse } from './harness-send'
import type { StreamEvent } from './types'

/** The discriminated union of observed events `realStream` feeds the translator. */
export type TurnSourceEvent =
  | { kind: 'approval-created'; record: PendingApprovalRecord }
  | { kind: 'approval-resolved'; event: PendingResolvedEvent }
  | { kind: 'turn-completed'; event: TurnCompletedEvent }
  | { kind: 'turn-started'; event: TurnStartedEvent }
  | { kind: 'send-resolved'; response: HarnessSendResponse }

/** True once this event ends the turn (the generator should stop after it). */
export function isTerminalSource(event: TurnSourceEvent): boolean {
  // A non-terminal completion (`terminal: false`) is a wiring turn of a
  // one-way run: the session is still observing and a later turn in the
  // same session carries the real outcome — keep streaming until it lands.
  // Legacy events without the flag are terminal.
  return event.kind === 'turn-completed' && event.event.terminal !== false
}

export function translateTurnSource(event: TurnSourceEvent): StreamEvent[] {
  switch (event.kind) {
    case 'approval-created': {
      const { record } = event
      if (record.approved)
        return [
          {
            kind: 'fcall-approval-cleared',
            functionCallId: record.function_call_id,
            sessionId: record.session_id,
            running: true,
          },
        ]
      const accessRequest =
        record.kind === 'filesystem_access' &&
        record.access_request?.requested_root
          ? record.access_request
          : undefined
      // Not known to be the gate's own reads as another one.
      const elsewhere =
        record.namespace && record.namespace !== record.implicit_namespace
          ? record.namespace
          : undefined
      return [
        {
          kind: 'fcall-start',
          functionId: record.function_id,
          input: record.arguments_excerpt ?? {},
          pendingApproval: true,
          functionCallId: record.function_call_id,
          sessionId: record.session_id,
          turnId: record.turn_id,
          pendingAt: record.pending_at,
          ...(record.namespace ? { namespace: record.namespace } : {}),
          ...(elsewhere ? { calledNamespace: elsewhere } : {}),
          ...(accessRequest
            ? {
                filesystemAccess: {
                  requestedRoot: accessRequest.requested_root,
                  attemptedPath: accessRequest.attempted_path,
                  errorCode: accessRequest.error_code,
                  // The gate gives a call in another namespace one call only.
                  ...(elsewhere ? { onceOnly: true } : {}),
                },
              }
            : {}),
        },
      ]
    }

    case 'approval-resolved':
      // The released call's result (or deny error) arrives via the session
      // transcript; here we clear the pending prompt on its card and, when
      // allowed, flip it to running while the released call executes.
      return [
        {
          kind: 'fcall-approval-cleared',
          functionCallId: event.event.function_call_id,
          sessionId: event.event.session_id,
          running: event.event.outcome === 'allow',
        },
      ]

    case 'turn-completed':
      return translateTurnCompleted(event.event)

    case 'turn-started':
      return [{ kind: 'turn-status', phase: 'started' }]

    case 'send-resolved': {
      const { response } = event
      return [
        {
          kind: 'turn-status',
          phase: response.queued
            ? 'queued'
            : response.merged
              ? 'merged'
              : 'accepted',
          ...(response.reasoning
            ? {
                reasoningEffort:
                  response.reasoning.reasoning_effort ??
                  response.reasoning.thinking_level ??
                  'default',
              }
            : {}),
        },
      ]
    }
  }
}

function translateTurnCompleted(event: TurnCompletedEvent): StreamEvent[] {
  const out: StreamEvent[] = []
  if (event.status === 'cancelled') {
    out.push({
      kind: 'stop-reason',
      reason: 'aborted',
      message: event.reason,
      // Same id as the harness's durable "stopped" notice entry, so the live
      // notice and the reconciled transcript row dedupe instead of doubling.
      entryId: `e_${event.turn_id}_stopped`,
    })
  } else if (event.status === 'failed' || event.result_error) {
    const message = event.result_error ?? event.reason
    out.push({
      kind: 'stop-reason',
      reason: 'error',
      message: message && message.length > 0 ? message : undefined,
      entryId: `e_${event.turn_id}_error`,
      partialResultAvailable: event.result !== undefined,
      ...(event.status === 'completed' ? { completed: true } : {}),
    })
  }
  out.push({ kind: 'assistant-end' })
  return out
}
