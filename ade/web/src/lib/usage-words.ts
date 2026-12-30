/** The words and colours of the Limits and Context rows. */
import type { AccountUsage, UsageWindow } from '@/lib/backend/account-usage'
import { resetShort } from '@/lib/claude-accounts-words'

export type UsageTone = 'normal' | 'warn' | 'danger'

/** A reading older than this says when it was made. */
const OLD_AFTER_MS = 10 * 60_000

/** What is left of a window, 0 to 100; null when it began again unread. */
export function leftOf(window: UsageWindow, now: number): number | null {
  if (window.reset_since_read) return null
  if (window.resets_at_ms !== null && window.resets_at_ms <= now) return null
  return Math.min(100, Math.max(0, Math.round(100 - window.used_percent)))
}

/** By what is left: amber at 20 %, red at 10 %. */
export function limitTone(left: number | null): UsageTone {
  if (left === null || left > 20) return 'normal'
  return left > 10 ? 'warn' : 'danger'
}

/** By what is used, as the header's meter: amber at 75 %, red at 90 %. */
export function contextTone(used: number): UsageTone {
  if (used < 75) return 'normal'
  return used < 90 ? 'warn' : 'danger'
}

export function windowName({ kind, model, group }: UsageWindow): string {
  return [kind === 'week' ? 'This week' : 'Five hours', model, group?.name]
    .filter(Boolean)
    .join(', ')
}

/** "63% left", or why there is no number. */
export function leftText(left: number | null): string {
  return left === null ? 'starts again now, not read yet' : `${left}% left`
}

export function startsAgain(window: UsageWindow, now: number): string {
  if (window.resets_at_ms === null) return 'not started'
  return `starts again ${resetShort(window.resets_at_ms, { now })}`
}

/** The week for all models first: the one the folded row shows. */
export function orderedWindows(usage: AccountUsage): UsageWindow[] {
  const rank = ({ kind, model, group }: UsageWindow) =>
    (kind === 'week' ? 0 : 1) + (model || group ? 2 : 0)
  return [...usage.windows].sort((a, b) => rank(a) - rank(b))
}

/** "read 40 min ago", for an old reading or after one that failed. */
export function readText(usage: AccountUsage, now: number): string | null {
  const age = Math.max(0, now - usage.as_of_ms)
  if (age <= OLD_AFTER_MS && !usage.error) return null
  const minutes = Math.round(age / 60_000)
  if (minutes < 60) return `read ${minutes} min ago`
  const hours = Math.round(minutes / 60)
  return hours < 48
    ? `read ${hours} h ago`
    : `read ${Math.round(hours / 24)} days ago`
}
