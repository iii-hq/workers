import { errText } from '@/lib/errors'
import {
  type HandoverQuestion,
  parseHandoverQuestion,
} from '@/lib/sessions/pending-handover'
import { errorBody, parseProjectError } from './projects'

/** Why the harness did not hand a chat over, in its own words. */
export interface HarnessRefusal {
  code: string | null
  message: string
  /** Why, as the harness names it (`not_switchable`, `turn_running` …). */
  reason?: string
  /** The old agent's worker isn't there and nothing was touched: the same
   *  switch with `anyway` moves the chat without it. */
  workerGone?: true
  /** The harness picked for the chat's next message, when a send named
   *  another one. */
  pending?: string
  /** The question the approval gate needs the person to answer first. */
  question?: HandoverQuestion
}

export function harnessRefusalOf(err: unknown): HarnessRefusal {
  const parsed = parseProjectError(err)
  const body = errorBody(err)
  const question = parseHandoverQuestion(body?.needs_yes)
  return {
    code: parsed?.code ?? null,
    message: parsed?.message ?? errText(err),
    ...(typeof body?.reason === 'string' ? { reason: body.reason } : {}),
    ...(parsed?.code === 'switch_refused' &&
    body?.reason === 'release_failed' &&
    body.worker_gone === true
      ? { workerGone: true }
      : {}),
    ...(typeof body?.pending === 'string' ? { pending: body.pending } : {}),
    ...(question ? { question } : {}),
  }
}

const HANDOVER_CODES: ReadonlySet<string | null> = new Set([
  'harness_mismatch',
  'send_stopped',
  'switch_refused',
  'target_unavailable',
  'target_cannot_switch',
  'unknown_model',
  'unknown_effort',
  'no_model',
  'limits_not_held',
  'spoken_command',
])

/** The refusal of a send that was to hand the chat over, or that named an
 *  agent the chat is not with. Nothing was written then. Null for any other
 *  failure. */
export function handoverRefusalOf(err: unknown): HarnessRefusal | null {
  const refusal = harnessRefusalOf(err)
  return HANDOVER_CODES.has(refusal.code) ? refusal : null
}
