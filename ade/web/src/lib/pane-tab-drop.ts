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
  | { paneId: string; kind: OpenDirection }

export function paneBodyTarget(
  paneId: string,
  x: number,
  width: number,
): PaneTabTarget {
  const edge = Math.min(width / 4, 160)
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
    if (last) {
      const origin = ids.indexOf(source.paneId)
      const gap = column + (target.kind === 'right' ? 1 : 0)
      if (origin === gap || origin + 1 === gap) return null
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
  const ids = tabPaneIds(tab)
  const index = ids.indexOf(source.paneId)
  const moves: { label: string; target: PaneTabTarget }[] = []
  for (const side of ['left', 'right'] as const) {
    const paneId = ids[index + (side === 'left' ? -1 : 1)]
    const target = { paneId, kind: 'into' } as const
    if (paneId && canDropPaneTab(tab, source, target))
      moves.push({ label: `Move to the pane on the ${side}`, target })
  }
  const target = { paneId: source.paneId, kind: 'right' } as const
  if (canDropPaneTab(tab, source, target))
    moves.push({ label: 'Move to a new pane on the right', target })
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
    next = withPaneSplit(
      rest,
      target.paneId,
      target.kind,
      null,
      () => destination,
    )
    if (next === rest) return tab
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
