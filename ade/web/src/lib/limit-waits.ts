/**
 * Chats that stand at their provider's usage limit (`harness::usage-limits::*`).
 * The harness waits, starts and gives up; a client shows its record and
 * presses for the person. Only on an engine whose catalogue lists
 * `harness::usage-limits::list` (`ChatCapabilities.limits`).
 */
import { getIiiClient, type IiiClient } from '@/lib/iii-client'

export const LIMITS_LIST_FUNCTION_ID = 'harness::usage-limits::list'
export const LIMITS_CARRY_ON_FUNCTION_ID = 'harness::usage-limits::carry-on'
export const LIMITS_DONT_WAIT_FUNCTION_ID = 'harness::usage-limits::dont-wait'
export const LIMITS_CHANGED_FUNCTION_ID = 'harness::usage-limits::on-changed'

/** What a chat at a limit does: see `WaitState` in the harness. */
export type LimitWaitState = 'waiting' | 'off' | 'gave_up' | 'late'

const STATES: ReadonlySet<unknown> = new Set<LimitWaitState>([
  'waiting',
  'off',
  'gave_up',
  'late',
])

/**
 * What a chat stands at. Only the usage limit is one of any message; the
 * other two the harness tries again where the message's send asked for it
 * (`options.carry_on`, a schedule's say): the provider gave no answer, or
 * wants a new sign-in.
 */
export type LimitWaitReason = 'limit' | 'provider_away' | 'signed_out'

const REASONS: ReadonlySet<unknown> = new Set<LimitWaitReason>([
  'limit',
  'provider_away',
  'signed_out',
])

export interface LimitWait {
  sessionId: string
  reason: LimitWaitReason
  /** The turn that failed at the limit last. */
  turnId: string
  state: LimitWaitState
  /** When the limit is back, as the provider said last. */
  resetsAtMs: number | null
  /** When it carries on, only while `waiting`. Past: something holds it. */
  dueAtMs: number | null
  /** It waits for one of its own tries, not for a time the provider named. */
  ownTry: boolean
  /** A turn runs that tries the limit again. */
  trying: boolean
  lastTriedAtMs: number | null
  /** The chat's harness can run a failed answer again. */
  canCarryOn: boolean
}

const time = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) ? value : null

/** Null for what this client can't read: a chat then shows its failure as before. */
export function parseLimitWait(raw: unknown): LimitWait | null {
  if (!raw || typeof raw !== 'object') return null
  const wait = raw as Record<string, unknown>
  const { session_id: sessionId, turn_id: turnId, state } = wait
  if (typeof sessionId !== 'string' || typeof turnId !== 'string') return null
  // Absent for a usage limit. One this client doesn't know may need the person.
  const reason = wait.reason ?? 'limit'
  if (!STATES.has(state) || !REASONS.has(reason)) return null
  return {
    sessionId,
    reason: reason as LimitWaitReason,
    turnId,
    state: state as LimitWaitState,
    resetsAtMs: time(wait.resets_at_ms),
    dueAtMs: time(wait.due_at_ms),
    ownTry: time(wait.step) !== null,
    trying: typeof wait.trying === 'string',
    lastTriedAtMs: time(wait.last_tried_at_ms),
    canCarryOn: wait.can_carry_on === true,
  }
}

/**
 * The Chat setting `limits.carry_on` out of a chat settings answer: null when
 * the harness sent none (an older one), whose switch then hides.
 */
export function parseCarryOnSetting(
  settings: Record<string, unknown> | null | undefined,
): boolean | null {
  const raw = settings?.limits
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  return (raw as Record<string, unknown>).carry_on === true
}

/** An answer without a list says nothing about any chat: it throws, never "none". */
export async function listLimitWaits(client: IiiClient): Promise<LimitWait[]> {
  const answer = await client.call<{
    waits?: unknown
    /** Apart from the limits, and absent for none or from an older harness. */
    provider_waits?: unknown
  } | null>(LIMITS_LIST_FUNCTION_ID, {}, { timeoutMs: 10_000 })
  if (!Array.isArray(answer?.waits)) {
    throw new Error(`${LIMITS_LIST_FUNCTION_ID} answered no list of waits`)
  }
  const others = answer.provider_waits
  const all = [...answer.waits, ...(Array.isArray(others) ? others : [])]
  return all.flatMap((raw) => parseLimitWait(raw) ?? [])
}

/** The chat carries on by itself when the limit is back. */
export async function carryOn(wait: LimitWait): Promise<void> {
  const client = await getIiiClient()
  await client.call(LIMITS_CARRY_ON_FUNCTION_ID, {
    session_id: wait.sessionId,
    turn_id: wait.turnId,
  })
}

/** The chat stops waiting and doesn't start by itself. */
export async function dontWait(wait: LimitWait): Promise<void> {
  const client = await getIiiClient()
  await client.call(LIMITS_DONT_WAIT_FUNCTION_ID, {
    session_id: wait.sessionId,
  })
}
