/**
 * When the limit card shows above a Claude Code conversation's composer
 * (chat-projects §4.3.4, D135), pure:
 * - the last turn failed with `llm.usage_limit` (the failure's kind, never
 *   its text), or with `harness.unknown_account` (a pin to a removed
 *   account);
 * - or the conversation is idle and its account's reading is at 100 %
 *   (tmux's `limitHit`: the 5-hour window first, then the week).
 *
 * The X puts it away until the reading changes, as the tmux card's key does.
 * A failed card whose window has reset since stays, `reset`: "The limit has
 * reset" and "Try again"; a reading's card goes once its reset passed.
 *
 * Where the harness keeps a record of the chat's limit (`harness::usage-limits::*`),
 * the end of the chat says when the limit is back and offers to try again. A
 * failed card then keeps to what only it can do, the other accounts (`told`),
 * and goes while an answer tries the limit and once the record says that it is
 * back: the failure's own time may have been wrong.
 */
import { createContext } from 'react'
import {
  CLAUDE_CODE_PROVIDER,
  type ClaudeAccount,
} from '@/lib/backend/claude-accounts'
import {
  type LimitWindow,
  type LockedAccount,
  limitHit,
} from '@/lib/claude-accounts-words'
import type { LimitWait } from '@/lib/limit-waits'
import type { Message, SystemMessage } from '@/types/chat'

/**
 * Set around a transcript whose Claude Code account is locked, and why (a
 * side chat, D2, or a sub-agent): its limit card offers no other account,
 * and the account notices in the transcript say so too.
 */
export const LockedAccountContext = createContext<LockedAccount>(null)

/**
 * How a usage limit in the transcript stands by now. `holds`: the person has
 * to do something; `waits`: the chat carries on by itself; `back`: it can go
 * on; `past`: the chat has tried again since. `tries`: no limit, but the
 * provider gave no answer, and the harness tries again.
 */
export type LimitStands = 'holds' | 'waits' | 'back' | 'past' | 'tries'

/** In the transcript, where a limit asks for nothing any more. */
export const CAN_GO_ON = 'The limit is back, so the chat can go on.'
export const TRIED_SINCE = 'The chat has tried again since.'
export const TRIES_AGAIN = 'iii tries again by itself.'

/** What the harness's record says of the limit the chat ends with. */
export function limitStands(
  record: Pick<LimitWait, 'reason' | 'trying' | 'state' | 'resetsAtMs'> | null,
  now: number,
): LimitStands {
  if (!record) return 'holds'
  // Also while it tries: that failure is still the last one in the transcript.
  if (record.reason !== 'limit')
    return record.reason === 'provider_away' && record.state === 'waiting'
      ? 'tries'
      : 'holds'
  if (record.trying) return 'past'
  if (record.state === 'waiting') return 'waits'
  const { resetsAtMs } = record
  return resetsAtMs !== null && resetsAtMs <= now ? 'back' : 'holds'
}

/**
 * Set around a chat's transcript: the failure it ends with, if it does, and
 * how that one stands. Every limit further up is past.
 */
export const LastFailureContext = createContext<{
  id: string | null
  stands: LimitStands
} | null>(null)

/** The last turn's failure: a `turn-failure` row with nothing but notices after it. */
export function lastTurnFailure(
  messages: readonly Message[],
): SystemMessage | null {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]
    if (m.role !== 'system') return null
    if (m.kind === 'turn-failure') return m
  }
  return null
}

export interface LimitCardModel {
  /** `failed`: the last turn hit the limit; `reading`: idle at 100 %; `unknown`: the pinned account is gone. */
  kind: 'failed' | 'reading' | 'unknown'
  /** The account at its limit (or the removed one). */
  account: string
  window: LimitWindow | null
  resetsAtMs: number | null
  /** A failed card whose `resetsAtMs` has passed: the same account can run again. */
  reset: boolean
  /** The chat itself says when the limit is back: the card doesn't. */
  told: boolean
  /** What the X puts away: the card for this reading. */
  key: string
}

export function limitCardModel(input: {
  sessionId: string
  /** The last turn's failure row, if it failed. */
  failure: SystemMessage | null
  /** No turn runs and nothing streams. */
  idle: boolean
  /** The account the next turn runs on. */
  resolved: string | null
  account: (id: string | null | undefined) => ClaudeAccount | null
  /** The clock the reset is read against. */
  now: number
  /** What the harness says the chat stands at; null without a record. */
  record?: Pick<LimitWait, 'reason' | 'trying' | 'resetsAtMs'> | null
}): LimitCardModel | null {
  const { sessionId, failure } = input
  const record = input.record?.reason === 'limit' ? input.record : null
  // A turn on its way (the retry "Continue in" started) puts it away.
  if (!input.idle) return null
  // Another provider's limit (the turn before a switch to Claude Code) is no
  // account's; a record without a provider is Claude Code's.
  const provider = failure?.technicalDetails?.provider
  const usage =
    !provider || provider === CLAUDE_CODE_PROVIDER
      ? failure?.failure?.usageLimit
      : undefined
  if (usage) {
    const account = usage.account ?? input.resolved
    if (!account) return null
    const hit = limitHit(input.account(account))
    const window = usage.window ?? hit?.window ?? null
    const resetsAtMs = usage.resetsAtMs ?? hit?.limit.resetsAtMs ?? null
    const passed = (at: number | null) => at !== null && at <= input.now
    if (record && (record.trying || passed(record.resetsAtMs))) return null
    // Only the account's reading knows when: then the card says it.
    const onlyHere =
      record?.resetsAtMs === null && resetsAtMs !== null && !passed(resetsAtMs)
    return {
      kind: 'failed',
      account,
      window,
      resetsAtMs,
      reset: !record && passed(resetsAtMs),
      told: Boolean(record) && !onlyHere,
      key: [
        sessionId,
        failure?.id,
        hit?.window ?? '',
        hit?.limit.usedPercent ?? '',
        hit?.limit.resetsAtMs ?? '',
      ].join('|'),
    }
  }
  const gone = failure?.failure?.unknownAccount
  if (gone) {
    return {
      kind: 'unknown',
      account: gone,
      window: null,
      resetsAtMs: null,
      reset: false,
      told: false,
      key: [sessionId, failure?.id, gone].join('|'),
    }
  }
  if (!input.resolved) return null
  const hit = limitHit(input.account(input.resolved))
  if (!hit) return null
  // A reading taken before its window reset: nothing is full any more.
  if (hit.limit.resetsAtMs !== null && hit.limit.resetsAtMs <= input.now) {
    return null
  }
  return {
    kind: 'reading',
    account: input.resolved,
    window: hit.window,
    resetsAtMs: hit.limit.resetsAtMs,
    reset: false,
    // The chat waits for the same moment, though its last try failed otherwise.
    // The two come from different answers, one of them in whole seconds.
    told:
      hit.limit.resetsAtMs !== null &&
      record?.resetsAtMs != null &&
      Math.abs(record.resetsAtMs - hit.limit.resetsAtMs) < 60_000,
    key: [
      sessionId,
      input.resolved,
      hit.window,
      hit.limit.usedPercent,
      hit.limit.resetsAtMs ?? '',
    ].join('|'),
  }
}

/** Session → the key its card was put away for (this tab's memory). */
const dismissed = new Map<string, string>()

export function limitDismissed(sessionId: string, key: string): boolean {
  return dismissed.get(sessionId) === key
}

export function dismissLimit(sessionId: string, key: string): void {
  dismissed.set(sessionId, key)
}

/** Tests: forget every put-away card. */
export function resetLimitDismissalsForTests(): void {
  dismissed.clear()
}
