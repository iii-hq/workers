/**
 * Coming back to a long chat: once the provider no longer has it cached, the
 * next message pays for the whole of it again. The composer then offers to
 * compact first ("Compact 216k" beside Send), and one click keeps the chat
 * whole for that message. The numbers come from the harness's context snapshot, the setting from `compaction.idle` of the chat
 * settings. Pure; the views only draw it.
 */
import { parseCompactCommand } from '@/lib/slash-commands'

/** Below this, reading everything again is cheap (Claude Code's own bar). */
export const IDLE_MIN_TOKENS = 200_000

/**
 * A pause shorter than this gets no offer, however soon the cache ends (iii's
 * own chats on Claude have a five-minute one): sending compacts by default,
 * and a coffee break should not cost a chat its history.
 */
export const IDLE_MIN_PAUSE_MS = 60 * 60_000

export type IdleCompaction = 'on_return' | 'before_cache_expires' | 'never'

/** Null on a harness without the setting: it can't compact before a message. */
export function parseIdleCompaction(
  settings: Record<string, unknown> | null | undefined,
): IdleCompaction | null {
  const raw = settings?.compaction
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const idle = (raw as Record<string, unknown>).idle
  return IDLE_OPTIONS.find((option) => option.value === idle)?.value ?? null
}

export interface IdleChat {
  setting: IdleCompaction | null
  /** The chat's agent can compact (`harness.compact`). */
  canCompact: boolean
  /** Nothing runs, waits for an answer, or is being edited. */
  idle: boolean
  context:
    | {
        tokens: number
        cacheExpiresAt?: number
        /** The last answer, in epoch ms. */
        answeredAt: number
      }
    | undefined
}

/**
 * When the offer appears, in epoch ms: once the provider's cache has ended,
 * and an hour after the last answer at the earliest. Null for a chat that
 * gets none, also when nobody knows when its cache ends.
 */
export function offerCompactionAt(chat: IdleChat): number | null {
  if (!chat.setting || chat.setting === 'never') return null
  if (!chat.canCompact || !chat.idle) return null
  if (!chat.context || chat.context.tokens < IDLE_MIN_TOKENS) return null
  const { cacheExpiresAt, answeredAt } = chat.context
  if (cacheExpiresAt === undefined) return null
  return Math.max(cacheExpiresAt, answeredAt + IDLE_MIN_PAUSE_MS)
}

/** This send compacts first. A typed `/compact` already is the compaction. */
export function compactsBeforeSend(
  text: string,
  offered: boolean,
  keep: boolean,
): boolean {
  return offered && !keep && parseCompactCommand(text.trim()) === null
}

/* ── words ──────────────────────────────────────────────────────────── */

export const IDLE_TITLE = 'Compact idle chats'
export const IDLE_HINT =
  'After an hour or more, a provider may no longer have a chat cached and reads all of it again. For chats over 200k tokens, Send then compacts first, and one click keeps the full history. A chat that a schedule continues is compacted without asking. Shown where the provider says how long it caches.'
/** Beside the hint, with `before_cache_expires`. */
export const IDLE_BEFORE_HINT =
  "In iii's own chats the summary is written while the chat is still cached, which costs less, and the chat stays whole until you return. An agent that caches for an hour, such as Claude Code, compacts its chat by then. Both count toward your usage."
/** `status_reason` of a chat the harness had compacted by itself: no news. */
export const IDLE_COMPACTED_REASON = 'compacted'
/** Where the harness had another agent compact its chat. */
export const IDLE_COMPACTION_NOTICE =
  'Compacting this chat while it is still cached'
export const IDLE_OPTIONS: readonly { value: IdleCompaction; label: string }[] =
  [
    { value: 'on_return', label: 'When you return' },
    { value: 'before_cache_expires', label: 'Before the cache expires' },
    { value: 'never', label: 'Never' },
  ]
