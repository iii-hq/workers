import { type RowSide, reorderRow, stackBeside } from '@/lib/pane-stack-edits'
import { neighborPane, paneColumns } from '@/lib/pane-stacks'
import {
  paneTabsOf,
  withPaneTabAdded,
  withPaneTabClosed,
  withPaneTabMoved,
} from '@/lib/pane-tabs'
import {
  isChatScreen,
  MAX_COLUMNS,
  type OpenDirection,
  tabPaneIds,
  type WorkspaceTab,
  withPaneRemoved,
  withPaneSplit,
} from '@/lib/workspace-tabs'

export interface PaneTabSource {
  paneId: string
  tabId: string
}

/** A gap in the original strip (including the dragged tab), or the whole
    pane when no gap is specified. */
export type PaneTabTarget =
  | { paneId: string; kind: 'into'; gap?: number }
  | { paneId: string; kind: OpenDirection | RowSide }

export function paneBodyTarget(
  paneId: string,
  x: number,
  width: number,
  y = 0,
  height = 0,
): PaneTabTarget {
  const edge = Math.min(width / 4, 160)
  const rowEdge = Math.min(height / 4, 160)
  // Compare distances relative to the active bands. Horizontal wins ties.
  if (
    y > 0 &&
    y < height &&
    Math.min(y, height - y) / rowEdge <
      Math.min(1, edge > 0 ? Math.min(x, width - x) / edge : 1)
  )
    return { paneId, kind: y < height / 2 ? 'above' : 'below' }
  return {
    paneId,
    kind: x < edge ? 'left' : x > width - edge ? 'right' : 'into',
  }
}

/** Recheck both ends on every replay of a layout write. */
function planDrop(
  tab: WorkspaceTab,
  source: PaneTabSource,
  target: PaneTabTarget,
) {
  const ids = tabPaneIds(tab)
  const column = ids.indexOf(target.paneId)
  const tabs = paneTabsOf(tab, source.paneId)
  const from = tabs.findIndex((entry) => entry.id === source.tabId)
  if (column < 0 || from < 0) return null
  const entry = tabs[from]
  const last = tabs.length === 1
  if (target.kind !== 'into') {
    if (target.kind === 'above' || target.kind === 'below') {
      if (!last && ids.length >= MAX_COLUMNS) return null
      const reordered = last
        ? reorderRow(tab, source.paneId, target.paneId, target.kind)
        : null
      if ((last && source.paneId === target.paneId) || reordered === tab)
        return null
      return { entry, last, from, reordered }
    }
    if (last) {
      if (source.paneId === target.paneId) return null
      const columns = paneColumns(tab)
      const origin = columns.findIndex((c) =>
        c.rows.some((r) => r.paneId === source.paneId),
      )
      const at = columns.findIndex((c) =>
        c.rows.some((r) => r.paneId === target.paneId),
      )
      const gap = at + (target.kind === 'right' ? 1 : 0)
      if (
        columns[origin].rows.length === 1 &&
        (origin === gap || origin + 1 === gap)
      )
        return null
    } else if (ids.length >= MAX_COLUMNS) return null
    return { entry, last, from }
  }
  const destination = paneTabsOf(tab, target.paneId)
  const gap = target.gap ?? destination.length
  if (!Number.isInteger(gap) || gap < 0 || gap > destination.length) return null
  if (source.paneId === target.paneId) {
    if (target.gap === undefined) return null
    const to = gap > from ? gap - 1 : gap
    return to === from ? null : { entry, last, from, to }
  }
  if (
    isChatScreen(entry.screen) ||
    destination.some((t) => isChatScreen(t.screen))
  )
    return null
  if (destination.some((t) => t.screen === entry.screen)) return null
  return { entry, last, from, to: gap }
}

export function canDropPaneTab(
  tab: WorkspaceTab,
  source: PaneTabSource,
  target: PaneTabTarget,
) {
  return planDrop(tab, source, target) !== null
}

export function paneTabMoves(tab: WorkspaceTab, source: PaneTabSource) {
  const moves: { label: string; target: PaneTabTarget }[] = []
  for (const side of ['left', 'right'] as const) {
    const paneId = neighborPane(tab, source.paneId, side)
    if (!paneId) continue
    const target = { paneId, kind: 'into' } as const
    if (canDropPaneTab(tab, source, target))
      moves.push({ label: `Move to the pane on the ${side}`, target })
  }
  const target = { paneId: source.paneId, kind: 'right' } as const
  if (canDropPaneTab(tab, source, target))
    moves.push({ label: 'Move to a new pane on the right', target })
  const below = { paneId: source.paneId, kind: 'below' } as const
  if (canDropPaneTab(tab, source, below))
    moves.push({ label: 'Move to a new pane below', target: below })
  return moves
}

export function withPaneTabDropped(
  tab: WorkspaceTab,
  source: PaneTabSource,
  target: PaneTabTarget,
  newId: string,
): WorkspaceTab {
  const plan = planDrop(tab, source, target)
  if (!plan) return tab
  if (plan.reordered) return plan.reordered
  const { entry, last, from, to } = plan
  if (
    target.kind === 'into' &&
    target.paneId === source.paneId &&
    to !== undefined
  )
    return withPaneTabMoved(tab, source.paneId, from, to)

  const rest =
    withPaneTabClosed(tab, source.paneId, entry.id) ??
    withPaneRemoved(tab, source.paneId)
  let next = rest
  let destination = target.paneId
  if (target.kind !== 'into') {
    // A lone tab takes its frame along, including a chat's selection key.
    destination = last ? source.paneId : newId
    if (tabPaneIds(rest).includes(destination)) return tab
    const kind = target.kind
    const vertical = kind === 'above' || kind === 'below'
    next = withPaneSplit(
      rest,
      target.paneId,
      vertical ? (kind === 'above' ? 'left' : 'right') : kind,
      null,
      () => destination,
      vertical,
    )
    if (next === rest) return tab
    if (vertical) next = stackBeside(next, destination, target.paneId, kind)
  }
  const added = withPaneTabAdded(
    next,
    destination,
    entry.screen,
    () => entry.id,
  )
  if (to === undefined) return added
  return withPaneTabMoved(
    added,
    destination,
    paneTabsOf(added, destination).length - 1,
    to,
  )
}

/** Replay a gesture by identity. A remote edit can fill a lone frame
 * while we wait: splitting its former single page would now remount it
 * without the unsaved-work guard. Leave that changed frame alone. */
export function paneDropEdit(
  before: WorkspaceTab,
  source: PaneTabSource,
  target: PaneTabTarget,
  frame: string,
) {
  const original = paneTabsOf(before, source.paneId)
  const page = original.find((entry) => entry.id === source.tabId)
  return (tab: WorkspaceTab) => {
    if (tab.id !== before.id || !page) return tab
    const current = paneTabsOf(tab, source.paneId)
    if (
      (original.length === 1) !== (current.length === 1) ||
      !current.some(
        (entry) => entry.id === page.id && entry.screen === page.screen,
      )
    )
      return tab
    return withPaneTabDropped(tab, source, target, frame)
  }
}
