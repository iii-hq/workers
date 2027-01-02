/**
 * Provider quota for the sidebar's usage footer: every provider worker whose
 * `provider::<id>::status` answers a `quota` (provider-antigravity's
 * `agy usage` reading) gets a row of rings. Claude Code's usage comes from
 * tmux (`claude-accounts.ts`), so its status is skipped.
 *
 * Read once on mount, then every minute and on return while the page is
 * visible, one read at a time: the catalogue (the tab's shared one,
 * `engine-functions.ts`), then each status. The workers cache their own readings. Errors
 * drop the row: a failed catalogue read shows none, a failed status that
 * provider's.
 */
import { useEffect, useState } from 'react'
import {
  FIVE_HOURS,
  percent,
  resetShort,
  THIS_WEEK,
  type TimeStyle,
} from '@/lib/claude-accounts-words'
import { askEngineFunctions } from '@/lib/engine-functions'
import { getIiiClient } from '@/lib/iii-client'
import { CLAUDE_CODE_PROVIDER, type UsageLimit } from './claude-accounts'

/** One model group's limits; at least one window is known. */
export interface QuotaGroup {
  name: string
  fiveHour: UsageLimit | null
  week: UsageLimit | null
}

export interface ProviderQuota {
  /** The provider id, as the router knows it (`antigravity`). */
  id: string
  groups: QuotaGroup[]
}

const STATUS_FN = /^provider::([^:]+)::status$/
export const QUOTA_POLL_MS = 60_000
const STATUS_TIMEOUT_MS = 10_000

/** The providers with a `provider::<id>::status` in an `engine::functions::list` answer, Claude Code aside. */
export function quotaStatusProviders(catalog: unknown): string[] {
  const rows = (catalog as { functions?: unknown } | null)?.functions
  if (!Array.isArray(rows)) return []
  const ids: string[] = []
  for (const row of rows) {
    const fn = (row as { function_id?: unknown } | null)?.function_id
    const id = typeof fn === 'string' ? STATUS_FN.exec(fn)?.[1] : undefined
    if (id && id !== CLAUDE_CODE_PROVIDER && !ids.includes(id)) ids.push(id)
  }
  return ids
}

/**
 * A bucket (`remaining_fraction` 0..1) as a used percentage. One whose reset
 * has passed is from an older window: 0 %, reset since the reading (as the
 * tmux worker settles Claude Code's).
 */
function bucketLimit(bucket: unknown, nowMs: number): UsageLimit | null {
  const b = bucket as {
    remaining_fraction?: unknown
    resets_at_ms?: unknown
  } | null
  const left = b?.remaining_fraction
  if (typeof left !== 'number' || !Number.isFinite(left)) return null
  const resetsAtMs = typeof b?.resets_at_ms === 'number' ? b.resets_at_ms : null
  if (resetsAtMs != null && resetsAtMs <= nowMs) {
    return { usedPercent: 0, resetsAtMs: null, resetSinceRead: true }
  }
  return { usedPercent: (1 - left) * 100, resetsAtMs, resetSinceRead: false }
}

/** A status answer's quota: the groups with a five-hour or week window; null without one. */
export function providerQuota(
  id: string,
  status: unknown,
  nowMs = Date.now(),
): ProviderQuota | null {
  const groups = (status as { quota?: { groups?: unknown } | null } | null)
    ?.quota?.groups
  if (!Array.isArray(groups)) return null
  const out: QuotaGroup[] = []
  for (const raw of groups) {
    const group = raw as { name?: unknown; buckets?: unknown } | null
    if (typeof group?.name !== 'string') continue
    const buckets: unknown[] = Array.isArray(group.buckets) ? group.buckets : []
    const window = (name: string) =>
      bucketLimit(
        buckets.find(
          (b) => (b as { window?: unknown } | null)?.window === name,
        ),
        nowMs,
      )
    const fiveHour = window('five_hour')
    const week = window('week')
    if (fiveHour || week) out.push({ name: group.name, fiveHour, week })
  }
  return out.length > 0 ? { id, groups: out } : null
}

/** The window a group's ring shows: the more used of the two. */
export function moreUsed(group: QuotaGroup): UsageLimit | null {
  const { fiveHour, week } = group
  if (!fiveHour || !week) return fiveHour ?? week
  return week.usedPercent > fiveHour.usedPercent ? week : fiveHour
}

function windowLeft(
  label: string,
  limit: UsageLimit | null,
  style: TimeStyle,
): string | null {
  if (!limit) return null
  const left = `${label} ${percent(100 - limit.usedPercent)}% left`
  return limit.resetsAtMs == null
    ? left
    : `${left}, resets ${resetShort(limit.resetsAtMs, style)}`
}

/** A ring's tooltip: "Gemini Models: 5 hours 100% left · this week 99% left, resets Wed 09:40". */
export function quotaLine(group: QuotaGroup, style: TimeStyle): string {
  const windows = [
    windowLeft(FIVE_HOURS, group.fiveHour, style),
    windowLeft(THIS_WEEK.toLowerCase(), group.week, style),
  ].filter((w): w is string => w !== null)
  return `${group.name}: ${windows.join(' · ')}`
}

/** A provider row's accessible name: every group's line, then where it opens. */
export function quotaLabel(
  label: string,
  quota: ProviderQuota,
  style: TimeStyle,
): string {
  const lines = quota.groups.map((g) => quotaLine(g, style))
  return `${label} usage: ${lines.join('; ')}. Opens ${label} settings.`
}

/** Every provider's quota now; never throws (a failed read is no row). */
export async function readProviderQuotas(): Promise<ProviderQuota[]> {
  try {
    const client = await getIiiClient()
    const ids = quotaStatusProviders(
      await askEngineFunctions(
        { prefix: 'provider::', include_internal: true },
        { timeoutMs: STATUS_TIMEOUT_MS },
      ),
    )
    const quotas = await Promise.all(
      ids.map((id) =>
        client
          .call(`provider::${id}::status`, {}, { timeoutMs: STATUS_TIMEOUT_MS })
          .then(
            (status) => providerQuota(id, status),
            () => null,
          ),
      ),
    )
    return quotas.filter((q): q is ProviderQuota => q !== null)
  } catch {
    return []
  }
}

let seeded: ProviderQuota[] | null = null

/** The providers' quota, polled while the page is visible. `enabled` false reads nothing. */
export function useProviderQuotas(enabled = true): ProviderQuota[] {
  const [quotas, setQuotas] = useState<ProviderQuota[]>([])
  useEffect(() => {
    if (!enabled || seeded) return
    let live = true
    // One read at a time: a stalled engine must not queue a burst of status probes.
    let busy = false
    const read = () => {
      if (busy || document.visibilityState !== 'visible') return
      busy = true
      void readProviderQuotas()
        .then((next) => {
          if (live) setQuotas(next)
        })
        .finally(() => {
          busy = false
        })
    }
    read()
    const timer = setInterval(read, QUOTA_POLL_MS)
    document.addEventListener('visibilitychange', read)
    return () => {
      live = false
      clearInterval(timer)
      document.removeEventListener('visibilitychange', read)
    }
  }, [enabled])
  return seeded ?? quotas
}

/** Stories: pin an answer (no engine reads); null reads the engine again. */
export function seedProviderQuotasForTests(next: ProviderQuota[] | null): void {
  seeded = next
}
