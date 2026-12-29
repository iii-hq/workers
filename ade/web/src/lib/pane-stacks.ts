import { tabPaneIds, tabSizes, type WorkspaceTab } from '@/lib/workspace-tabs'

export interface StackMember {
  paneId: string
  weight: number
}
export type PaneStack = StackMember[]

export interface PaneRow extends StackMember {
  /** Slot in the flat tab. */
  index: number
  top: number
  height: number
}

export interface PaneColumn {
  width: number
  rows: PaneRow[]
}

/** Earlier writers can remove panes without updating the stack list. */
export function readStacks(tab: WorkspaceTab): PaneStack[] {
  if (!Array.isArray(tab.paneStacks)) return []
  const live = new Set(tabPaneIds(tab))
  const claimed = new Set<string>()
  const valid: PaneStack[] = []
  for (const stack of tab.paneStacks) {
    if (!Array.isArray(stack) || stack.length < 2) continue
    const members = new Set<string>()
    const rows: PaneStack = []
    let sum = 0
    for (const row of stack) {
      if (
        !row ||
        typeof row.paneId !== 'string' ||
        !row.paneId ||
        claimed.has(row.paneId) ||
        members.has(row.paneId) ||
        !Number.isFinite(row.weight) ||
        row.weight <= 0
      ) {
        rows.length = 0
        break
      }
      members.add(row.paneId)
      if (live.has(row.paneId)) {
        sum += row.weight
        rows.push(row)
      }
    }
    if (
      rows.length < 2 ||
      !Number.isFinite(sum) ||
      rows.some((row) => row.weight / sum === 0)
    )
      continue
    for (const row of rows) claimed.add(row.paneId)
    valid.push(rows)
  }
  return valid
}

/** One pass in flat order determines column positions. Only the visible
 * rows divide the height. Each visible frame contributes its width once. */
export function paneColumns(
  tab: WorkspaceTab,
  sizes = tabSizes(tab),
): PaneColumn[] {
  const ids = tabPaneIds(tab)
  const slots = new Map(ids.map((id, i) => [id, i]))
  const groups = new Map<string, PaneStack>()
  for (const stack of readStacks(tab)) {
    for (const row of stack) groups.set(row.paneId, stack)
  }
  const seen = new Set<string>()
  const result: PaneColumn[] = []
  for (const id of ids) {
    if (seen.has(id)) continue
    const members = groups.get(id) ?? [{ paneId: id, weight: 1 }]
    const total = members.reduce((n, row) => n + row.weight, 0)
    let width = 0
    let top = 0
    const rows = members.map(({ paneId, weight }) => {
      const index = slots.get(paneId) ?? ids.indexOf(paneId)
      seen.add(paneId)
      width += sizes[index]
      const row = { paneId, weight, index, top, height: weight / total }
      top += row.height
      return row
    })
    result.push({ width, rows })
  }
  return result
}

export function visualOrder(tab: WorkspaceTab): number[] {
  return paneColumns(tab).flatMap((column) =>
    column.rows.map((row) => row.index),
  )
}

/** A horizontal neighbor is the row across from this row's midpoint. */
export function neighborPane(
  tab: WorkspaceTab,
  paneId: string,
  side: 'left' | 'right',
) {
  const columns = paneColumns(tab)
  const at = columns.findIndex((column) =>
    column.rows.some((row) => row.paneId === paneId),
  )
  const row = columns[at]?.rows.find((candidate) => candidate.paneId === paneId)
  const other = columns[at + (side === 'left' ? -1 : 1)]
  if (!row || !other) return
  const y = row.top + row.height / 2
  return (other.rows.find((r) => r.top + r.height > y) ?? other.rows.at(-1))
    ?.paneId
}
