/**
 * What the console keeps of a worker's page (`host.pages.remember`): the last
 * rows it knew, shown greyed in the page's place while its worker is away.
 * Kept in this browser, one entry per page.
 */

import { getExtPage } from '@/lib/ui-slots'
import type { RememberedPage, RememberedRow } from '@/types/injectable-ui'

const MAX_ROWS = 50
const MAX_CHARS = 32 * 1024
const STATES: ReadonlySet<string> = new Set([
  'waits',
  'stuck',
  'running',
  'idle',
  'done',
])

const keyOf = (pageId: string) => `iii-ade:page:${pageId}`

export interface KeptPage extends RememberedPage {
  /** The page's own title, for its header: its worker is not here to say it. */
  label: string
}

const text = (value: unknown) =>
  typeof value === 'string' ? value.slice(0, 200) : ''

function rowOf(row: RememberedRow): RememberedRow | null {
  const name = text(row?.name)
  if (!name || !STATES.has(row.state)) return null
  const detail = text(row.detail)
  return { name, state: row.state, ...(detail ? { detail } : {}) }
}

/** `null` clears it. A browser that refuses to store it goes without. */
export function rememberPage(pageId: string, page: RememberedPage | null) {
  try {
    if (!page) {
      localStorage.removeItem(keyOf(pageId))
      return
    }
    let rows = page.rows
      .slice(0, MAX_ROWS)
      .map(rowOf)
      .filter((row) => row !== null)
    const pack = () =>
      JSON.stringify({
        label: getExtPage(pageId)?.title ?? '',
        title: text(page.title),
        at: page.at,
        rows,
      } satisfies KeptPage)
    while (pack().length > MAX_CHARS)
      rows = rows.slice(0, Math.floor(rows.length / 2))
    localStorage.setItem(keyOf(pageId), pack())
  } catch {
    // No room, or no storage.
  }
}

export function rememberedPage(pageId: string): KeptPage | null {
  try {
    const kept = JSON.parse(localStorage.getItem(keyOf(pageId)) ?? 'null')
    if (!kept || typeof kept.at !== 'number' || !Array.isArray(kept.rows))
      return null
    return {
      label: text(kept.label),
      title: text(kept.title),
      at: kept.at,
      rows: kept.rows.map(rowOf).filter((r: RememberedRow | null) => r),
    }
  } catch {
    return null
  }
}
