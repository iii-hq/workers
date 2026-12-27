import type { ItemKind } from '../types'
import type { ListPage } from './merge-lists'

/**
 * The first page as it was last read, for the moment after a restart: it is
 * there at once, and read again right away. One for each kind, for the filters
 * it was read with.
 */
const keyOf = (kind: ItemKind) => `iii-items:1:${kind}:rows`

interface Kept {
  list: string
  at: number
  page: ListPage
}

/** Older rows would say more wrong than right. */
const MAX_AGE_MS = 7 * 24 * 60 * 60_000

export function readLastList(kind: ItemKind, list: string): Kept | null {
  try {
    const kept: Kept | null = JSON.parse(
      localStorage.getItem(keyOf(kind)) ?? 'null',
    )
    return kept?.list === list && Date.now() - kept.at < MAX_AGE_MS
      ? kept
      : null
  } catch {
    return null
  }
}

export function keepLastList(
  kind: ItemKind,
  list: string,
  page: ListPage,
): void {
  try {
    const kept: Kept = { list, at: Date.now(), page }
    localStorage.setItem(keyOf(kind), JSON.stringify(kept))
  } catch {
    // Full or blocked: then the next start loads it as usual.
  }
}

/** A service has refused: its rows aren't for this person any more. */
export function dropLastList(kind: ItemKind): void {
  try {
    localStorage.removeItem(keyOf(kind))
  } catch {
    // Blocked: then nothing was kept there either.
  }
}
