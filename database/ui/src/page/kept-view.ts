/**
 * What the page keeps per pane, so that it comes back as it was left: which
 * table is open and in which panel, and that table's filters and sort. Only
 * how it stood, never rows. Written through `usePaneState`, read back here:
 * the browser may hold another version's shape.
 */

import type { FilterSpec } from '../lib/rpc'
import type { TableSort } from './db-data'

export type PanelMode = 'data' | 'sql' | 'diagram' | 'health' | 'changes'

const MODES: readonly unknown[] = ['data', 'sql', 'diagram', 'health', 'changes'] satisfies PanelMode[]

export interface PageView {
  /** Undefined while the page is on the first database by itself. */
  db: string | undefined
  table: string | null
  mode: PanelMode
  /** Narrow panes: the panel is open, not the table list. */
  drilled: boolean
}

export interface TableLook {
  db: string
  table: string
  filters: FilterSpec[]
  sort: TableSort | null
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isFilter = (value: unknown): value is FilterSpec =>
  isRecord(value) &&
  typeof value.column === 'string' &&
  typeof value.op === 'string' &&
  (value.values === undefined || Array.isArray(value.values)) &&
  (value.raw === undefined || typeof value.raw === 'string')

const isSort = (value: unknown): value is TableSort =>
  isRecord(value) && typeof value.column === 'string' && (value.dir === 'asc' || value.dir === 'desc')

export function parsePageView(kept: unknown): PageView {
  const { db, table, mode, drilled } = isRecord(kept) ? kept : {}
  const known = typeof db === 'string'
  return {
    db: known ? db : undefined,
    // A table without its database could be another one of the same name.
    table: known && typeof table === 'string' ? table : null,
    mode: MODES.includes(mode) ? (mode as PanelMode) : 'data',
    drilled: drilled === true,
  }
}

/** The look `table` was left with; undefined when another table was open last. */
export function parseTableLook(kept: unknown, db: string, table: string): TableLook | undefined {
  if (!isRecord(kept) || kept.db !== db || kept.table !== table) return undefined
  return {
    db,
    table,
    filters: Array.isArray(kept.filters) ? kept.filters.filter(isFilter) : [],
    sort: isSort(kept.sort) ? kept.sort : null,
  }
}
