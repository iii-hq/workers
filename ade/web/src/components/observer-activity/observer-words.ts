import { formatDateTime } from '@iii-dev/console-ui/format'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { activityIdPrefix } from '@/lib/sessions/stored-records'
import type { SystemMessage } from '@/types/chat'

/**
 * An observer in words: what sets it off, what it does then, how it stops,
 * and what it did. From the row's data alone; no target is special-cased.
 */

/**
 * The row's lifecycle text, from structured lifecycle data alone. Historical
 * `retired` records do not say how the observer ended, so keep their copy
 * deliberately neutral instead of presenting every retirement as a removal.
 */
export function lifecycleNote(observer: SessionObserverInfo): string | null {
  if (observer.fired) {
    switch (observer.retirementReason) {
      case 'once_consumed':
        return 'once · consumed automatically'
      case 'max_fires':
        return 'fire limit reached'
      case 'expired':
        return 'expired'
      case 'unregistered':
        return 'removed'
      case 'invalidated':
        return 'invalidated'
      case 'exhausted':
        return 'exhausted'
    }

    // Records normally repeat these lifecycle events as both outcome and
    // retirement reason. Tolerate a partially enriched record while
    // preserving the same distinct labels.
    switch (observer.outcome) {
      case 'expired':
        return 'expired'
      case 'unregistered':
        return 'removed'
      case 'invalidated':
        return 'invalidated'
      default:
        return 'retired'
    }
  }
  const parts: string[] = []
  if (observer.once) parts.push('once')
  if ((observer.fires ?? 0) > 0)
    parts.push(`${observer.fires} fire${observer.fires === 1 ? '' : 's'}`)
  if (observer.maxFires !== undefined) parts.push(`max ${observer.maxFires}`)
  if (observer.expiresAt !== undefined)
    parts.push(`until ${formatDateTime(observer.expiresAt)}`)
  return parts.length > 0 ? parts.join(' · ') : null
}

/** `every 5 seconds` from a cron step field; null when it is not a step. */
function every(field: string, unit: string): string | null {
  if (field === '*') return `every ${unit}`
  const step = /^\*\/(\d+)$/.exec(field)
  if (!step) return null
  const n = Number(step[1])
  return n === 1 ? `every ${unit}` : `every ${n} ${unit}s`
}

/**
 * A cron expression in words, for the common shapes an agent writes (the
 * cron worker's 7 fields: sec min hour day month weekday year; 5 and 6 are
 * read the same way). Anything else returns null and shows as written.
 */
export function cronInWords(expression: string): string | null {
  const parts = expression.trim().split(/\s+/)
  if (parts.length < 5 || parts.length > 7) return null
  const [sec, min, hour, ...rest] = parts.length === 5 ? ['0', ...parts] : parts
  if (!rest.slice(0, 3).every((field) => field === '*' || field === '?'))
    return null
  const words =
    (min === '*' && hour === '*' ? every(sec, 'second') : null) ??
    (sec === '0' && hour === '*' && min !== '0'
      ? every(min, 'minute')
      : null) ??
    (sec === '0' && min === '0' ? every(hour, 'hour') : null)
  if (words) return words
  if (sec === '0' && /^\d+$/.test(min) && /^\d+$/.test(hour))
    return `every day at ${hour.padStart(2, '0')}:${min.padStart(2, '0')}`
  return null
}

const capitalize = (text: string) =>
  text ? text[0].toUpperCase() + text.slice(1) : text

/** `45 seconds`, `2 minutes`, `1 hour`: a delay in its largest whole unit. */
function durationInWords(ms: number): string {
  const [n, unit] =
    ms >= 3_600_000 && ms % 3_600_000 === 0
      ? [ms / 3_600_000, 'hour']
      : ms >= 60_000 && ms % 60_000 === 0
        ? [ms / 60_000, 'minute']
        : [Math.round(ms / 1000), 'second']
  return `${n} ${unit}${n === 1 ? '' : 's'}`
}

/** `Today at 18:43`, `Tomorrow at 09:30`, or a short date and time. */
export function whenInWords(at: number, now = Date.now()): string {
  const date = new Date(at)
  const time = formatDateTime(at, {
    date: false,
    time: { hour: '2-digit', minute: '2-digit' },
  })
  const day = (offset: number) => {
    const d = new Date(now)
    d.setDate(d.getDate() + offset)
    return d.toDateString()
  }
  if (date.toDateString() === day(0)) return `today at ${time}`
  if (date.toDateString() === day(1)) return `tomorrow at ${time}`
  if (date.toDateString() === day(-1)) return `yesterday at ${time}`
  return formatDateTime(at, {
    date: { dateStyle: 'medium' },
    time: { timeStyle: 'short' },
  })
}

/** The `$eq` a filter pins a field to, when it pins one. */
function pinned(filters: unknown, field: string): string | null {
  const rule = (filters as Record<string, unknown> | undefined)?.[field]
  const value = (rule as { $eq?: unknown } | undefined)?.$eq
  return typeof value === 'string' ? value : null
}

type Observed = Pick<SessionObserverInfo, 'functionId' | 'args' | 'filters'>

/**
 * What sets the observer off, in words: `Every 5 seconds`, `When
 * demo-orders changes`, `Once, after 45 seconds`. A source it has no words
 * for reads `When <function> runs`.
 */
export function observerTrigger(observer: Observed): string {
  return knownTrigger(observer) ?? `When ${observer.functionId} runs`
}

/** The same, or null for a source there are no words for. */
export function knownTrigger(observer: Observed): string | null {
  const args = observer.args ?? {}
  switch (observer.functionId) {
    case 'cron::on-tick': {
      const expression = args.expression
      if (typeof expression === 'string')
        return capitalize(
          cronInWords(expression) ?? `On the schedule ${expression}`,
        )
      break
    }
    case 'harness::on-timer': {
      if (typeof args.in_ms === 'number')
        return `Once, after ${durationInWords(args.in_ms)}`
      if (typeof args.at === 'number') return `Once, ${whenInWords(args.at)}`
      break
    }
    case 'state::on-changed': {
      const scope = pinned(observer.filters, 'input.scope')
      const key = pinned(observer.filters, 'input.key')
      if (scope && key) return `When ${key} in ${scope} changes`
      if (scope) return `When ${scope} changes`
      return 'When any state changes'
    }
    case 'database::on-row-changed': {
      const table = typeof args.table === 'string' ? args.table : null
      return table
        ? `When a ${table} row changes`
        : 'When a database row changes'
    }
  }
  return null
}

/** A trigger beside the word "When": "Orders changes", "Every 5 seconds". */
export function whenTitle(trigger: string): string {
  return capitalize(trigger.replace(/^When /, ''))
}

const lowerFirst = (text: string) =>
  text ? text[0].toLowerCase() + text.slice(1) : text

/**
 * The observer in one sentence: what it looks for, how often, and what
 * happens then. "Looks for “Order changed” every 5 seconds. When it
 * happens, it tells this chat."
 */
export function observerSentence(observer: SessionObserverInfo): string {
  const when = lowerFirst(observerTrigger(observer))
  const then =
    observer.delivery.kind === 'call'
      ? `calls ${observer.delivery.functionId}`
      : 'tells this chat'
  return observer.action
    ? `Looks for “${observer.action}” ${when}. When it happens, it ${then}.`
    : `Runs ${when}. Each time it fires, it ${then}.`
}

/** How it stops, in words, for the "Stops" line of its details. */
export function stopsInWords(
  observer: SessionObserverInfo,
  ended: boolean,
): string {
  if (ended) {
    const why = lifecycleNote(observer)
    const words: Record<string, string> = {
      expired: 'Ended: time ran out',
      removed: 'Ended: removed',
      'once · consumed automatically': 'Ended after it fired once',
      'fire limit reached': 'Ended: fire limit reached',
      invalidated: 'Ended: its source went away',
      exhausted: 'Ended: fire limit reached',
    }
    return (why && words[why]) || 'Ended'
  }
  if (observer.once) return 'After it fires once'
  if (observer.maxFires !== undefined)
    return `After ${observer.maxFires} fire${observer.maxFires === 1 ? '' : 's'}`
  if (observer.expiresAt !== undefined)
    return capitalize(whenInWords(observer.expiresAt))
  return 'When you remove it'
}

/** The condition functions an observer checks before it fires. */
export function conditionNames(observer: {
  conditions?: readonly unknown[]
}): string[] {
  return (observer.conditions ?? []).flatMap((condition) => {
    const id =
      condition && typeof condition === 'object'
        ? (condition as { function_id?: unknown }).function_id
        : undefined
    return typeof id === 'string' ? [id] : []
  })
}

/**
 * One event in words. A record of the observer stopping (it expired, went
 * stale) is not the thing it watched for, so it never borrows the action.
 */
export function eventInWords(event: SystemMessage): {
  text: string
  kind: 'event' | 'waiting' | 'stopped'
} {
  if (activityIdPrefix(event.id, 'skip') !== null)
    return { text: 'Checked, not ready yet', kind: 'waiting' }
  if (activityIdPrefix(event.id, 'expired') !== null)
    return { text: 'Time ran out, stopped watching', kind: 'stopped' }
  if (activityIdPrefix(event.id, 'stale') !== null)
    return { text: 'Stopped: its target is gone', kind: 'stopped' }
  if (activityIdPrefix(event.id, 'unregistered') !== null)
    return { text: 'Removed', kind: 'stopped' }
  return { text: event.observer?.action ?? event.content, kind: 'event' }
}
