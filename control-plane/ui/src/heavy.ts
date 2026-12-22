/**
 * Something heavy (review 2.2): one rule, in the control plane, for iii's work and what runs outside it. The
 * machine strip says it in one chip, with the way out beside it; the flat list says the rest.
 */

import { coresText } from './cores'
import { formatBytes } from '@iii-dev/console-ui/format'
import type { Heavy } from './types'

export interface HeavyChip {
  title: string
  /** "1 core", "2.4 GiB". */
  amount: string
  /** The one thing a stop would touch; null when there are several, or it cannot be stopped from here. */
  stop: Heavy | null
  /** What the list is ordered by when the person asks to see it. */
  sort: 'cpu' | 'memory'
}

/** What is still heavy: a list read before something ended does not bring it back. */
export function stillHeavy(heavy: readonly Heavy[] | undefined, ended: ReadonlySet<string>): Heavy[] {
  return (heavy ?? []).filter((h) => !ended.has(h.activity_id))
}

const amountOf = (list: readonly Heavy[]): { amount: string; sort: 'cpu' | 'memory' } => {
  const byCpu = list.filter((h) => h.why !== 'memory')
  if (byCpu.length === 0) return { amount: formatBytes(list.reduce((n, h) => n + h.rss_bytes, 0)), sort: 'memory' }
  return { amount: coresText(byCpu.reduce((n, h) => n + h.cpu_percent, 0) / 100), sort: 'cpu' }
}

export function heavyChip(heavy: readonly Heavy[]): HeavyChip | null {
  const first = heavy[0]
  if (!first) return null
  if (heavy.length > 1) return { title: `${heavy.length} heavy`, stop: null, ...amountOf(heavy) }
  return { title: first.name, stop: first.capabilities.includes('stop') ? first : null, ...amountOf(heavy) }
}
