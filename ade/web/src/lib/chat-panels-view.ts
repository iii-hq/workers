/**
 * Draw a workspace tab with its chats' panels, and take an edited one apart
 * again. The model, and why it is one, is in `lib/chat-panels.ts`.
 */

import {
  type ChatPanel,
  type ChatPanels,
  type ShownChat,
  type ShownChats,
  withPanelsOf,
} from '@/lib/chat-panels'
import {
  isChatScreen,
  minColumnFraction,
  type TabScreen,
  tabPaneIds,
  tabSizes,
  type WorkspaceState,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

/** Widths closer than this are the same width. */
const SAME_SIZE = 0.001

function sameSizes(a: readonly number[], b: readonly number[]): boolean {
  return (
    a.length === b.length &&
    a.every((size, index) => Math.abs(size - b[index]) < SAME_SIZE)
  )
}

/** `sizes` scaled to `total` together, with at least `least` for each: what a
    narrow one lacks, the others give up. Sizes that fit stay as they are. */
function withLeast(
  sizes: readonly number[],
  total: number,
  least: number,
): number[] {
  const narrow = new Set<number>()
  for (;;) {
    const wide = sizes.filter((_, index) => !narrow.has(index))
    const scale =
      (total - narrow.size * least) / wide.reduce((sum, size) => sum + size, 0)
    const next = sizes.map((size, index) =>
      narrow.has(index) ? least : size * scale,
    )
    const found = next.findIndex((size) => size < least - 1e-9)
    if (found < 0) return next
    narrow.add(found)
  }
}

/** The chat columns `tab` still has, one per chat, in column order. */
function chatColumns(
  tab: WorkspaceTab,
  shown: readonly ShownChat[],
): ShownChat[] {
  const seen = new Set<string>()
  return tabPaneIds(tab).flatMap((paneId, index) => {
    const screen = tab.screens[index] ?? null
    const entry = shown.find((candidate) => candidate.paneId === paneId)
    if (!entry || screen === null || !isChatScreen(screen)) return []
    if (seen.has(entry.chatId)) return []
    seen.add(entry.chatId)
    return [entry]
  })
}

/**
 * A tab as this browser draws it: its columns plus its chats' panels.
 *
 * `share` is one width for every chat ("Shared panel width"): the part of the
 * tab a chat's panels take together, instead of the widths they are stored
 * with. Every column then has at least the least width, and the shared width
 * gives way for it. Chats side by side keep their own, so that a divider moves
 * only the panel beside it.
 */
export function projectTab(
  tab: WorkspaceTab,
  all: ChatPanels,
  shown: readonly ShownChat[] = [],
  share?: number,
): WorkspaceTab {
  const paneIds = tabPaneIds(tab)
  const slots = new Map<string, { panel: ChatPanel; chatId: string }[]>()
  const panels: ChatPanel[] = []
  let count = paneIds.length
  let own = 0
  for (const { paneId, chatId } of chatColumns(tab, shown)) {
    for (const panel of all[chatId]?.panels ?? []) {
      // A pane is drawn once; one the tab holds itself wins.
      if (paneIds.includes(panel.id)) continue
      const beforeChat = paneIds[paneIds.indexOf(paneId) - 1] ?? ''
      const anchor =
        panel.after !== undefined &&
        (panel.after === '' || paneIds.includes(panel.after))
          ? panel.after
          : panel.side === 'right'
            ? paneId
            : beforeChat
      slots.set(anchor, [...(slots.get(anchor) ?? []), { panel, chatId }])
      panels.push(panel)
      own += panel.size
      count += 1
    }
  }
  if (slots.size === 0) return tab

  // Panels that ask for more than a divider could give them (two chats side by
  // side, each with half a tab of panels) leave every shared column its least
  // width. A width somebody dragged is drawn as it is. One for every chat may
  // come from a tab with fewer columns, so it leaves every column that much.
  const least = minColumnFraction(count)
  const most = 1 - paneIds.length * least
  const shared = share !== undefined && shown.length === 1
  const drawn = shared
    ? Math.min(most, Math.max(panels.length * least, share))
    : own > 1 - least + SAME_SIZE
      ? most
      : own
  const widths = (sizes: number[], total: number, scale: number) =>
    shared ? withLeast(sizes, total, least) : sizes.map((size) => size * scale)
  const panelSizes = widths(
    panels.map((panel) => panel.size),
    drawn,
    drawn / own,
  )
  const sharedSizes = widths(tabSizes(tab), 1 - drawn, 1 - drawn)
  const screens: (TabScreen | null)[] = []
  const drawnIds: string[] = []
  const sizes: number[] = []
  const paneTabs = { ...tab.paneTabs }
  const paneChats: Record<string, string> = {}
  const drawSlot = (anchor: string) => {
    for (const { panel, chatId } of slots.get(anchor) ?? []) {
      screens.push(panel.screen)
      drawnIds.push(panel.id)
      sizes.push(panelSizes[panels.indexOf(panel)])
      paneChats[panel.id] = chatId
      if (panel.tabs) paneTabs[panel.id] = panel.tabs
    }
  }
  drawSlot('')
  paneIds.forEach((paneId, index) => {
    screens.push(tab.screens[index] ?? null)
    drawnIds.push(paneId)
    sizes.push(sharedSizes[index])
    drawSlot(paneId)
  })
  return {
    ...tab,
    columns: screens.length,
    screens,
    paneIds: drawnIds,
    sizes,
    ...(Object.keys(paneTabs).length > 0 ? { paneTabs } : {}),
    paneChats,
  }
}

/** The part of a drawn tab its chats' panels take together at `sizes`. */
export function panelShareOf(
  tab: WorkspaceTab,
  sizes: readonly number[],
): number {
  return tabPaneIds(tab).reduce(
    (sum, paneId, index) =>
      tab.paneChats?.[paneId] === undefined ? sum : sum + sizes[index],
    0,
  )
}

/** Which chat asked for an edit, and which pages are every chat's. */
export interface ChatViewRules {
  shown: ShownChats
  /** The chat the person used last; a page it opens is its own. */
  asking: string | null
  /** Pages that stay the same whichever chat is on screen. */
  isShared: (screen: TabScreen) => boolean
  /** One width for every chat, when the edit is made on tabs drawn that way
      (`projectTab`). The width a chat's panels are stored with, all together,
      then stays; an edit only changes how they split it. */
  share?: number
}

/** Whose each pane of an edited tab is, in column order (`null`: every chat's). */
function ownersOf(
  before: WorkspaceTab | undefined,
  after: WorkspaceTab,
  chatIds: readonly string[],
  rules: ChatViewRules,
): (string | null)[] {
  const beforeIds = before ? tabPaneIds(before) : []
  const asking =
    rules.asking !== null && chatIds.includes(rules.asking)
      ? rules.asking
      : (chatIds[0] ?? null)
  const owners = tabPaneIds(after).map((paneId, index) => {
    const screen = after.screens[index] ?? null
    if (screen === null || isChatScreen(screen)) return null
    const owner = after.paneChats?.[paneId]
    if (owner !== undefined) return owner
    const wasFilled =
      (before?.screens[beforeIds.indexOf(paneId)] ?? null) !== null
    return wasFilled || rules.isShared(screen) ? null : asking
  })
  // Panels leave with their chat's column, but a tab is never left without
  // one: "Close other panes" on a panel keeps that panel, as the tab's own.
  return owners.includes(null) ? owners : owners.map(() => null)
}

/** Take a drawn and edited tab apart into its own columns and its chats'. */
function settleTab(
  stored: WorkspaceTab | undefined,
  before: WorkspaceTab | undefined,
  after: WorkspaceTab,
  all: ChatPanels,
  rules: ChatViewRules,
): { tab: WorkspaceTab; panels: ChatPanels } {
  const { paneChats: _drawnFor, paneTabs: drawnTabs, ...drawn } = after
  const chats = chatColumns(after, rules.shown[after.id] ?? [])
  const chatIds = chats.map((chat) => chat.chatId)
  const paneIds = tabPaneIds(after)
  const owners = ownersOf(before, after, chatIds, rules)
  const touched = new Set([
    ...Object.values(before?.paneChats ?? {}),
    ...owners.filter((owner) => owner !== null),
  ])
  if (touched.size === 0) {
    const { paneChats: _none, ...tab } = after
    return { tab, panels: all }
  }

  const sizes = tabSizes(after)
  const beforeIds = before ? tabPaneIds(before) : []
  const beforeSizes = before ? tabSizes(before) : []
  const sharedIds = paneIds.filter((_, index) => owners[index] === null)
  // Panels nobody resized keep the width they asked for, not the one that fit.
  const ownIds = paneIds.filter((_, index) => owners[index] !== null)
  const resized = !sameSizes(
    ownIds.map((id) => sizes[paneIds.indexOf(id)]),
    ownIds.map((id) => beforeSizes[beforeIds.indexOf(id)] ?? -1),
  )
  const keptAt = (index: number) =>
    all[owners[index] ?? '']?.panels.find(
      (panel) => panel.id === paneIds[index],
    )
  const sumOwn = (sizeAt: (index: number) => number) =>
    owners.reduce(
      (sum, owner, index) => (owner === null ? sum : sum + sizeAt(index)),
      0,
    )
  const toStored =
    resized && rules.share !== undefined
      ? sumOwn((index) => keptAt(index)?.size ?? sizes[index]) /
        sumOwn((index) => sizes[index])
      : 1
  const panelAt = (index: number, chatId: string): ChatPanel => {
    const id = paneIds[index]
    const kept = keptAt(index)
    const chatPane = chats.find((chat) => chat.chatId === chatId)?.paneId ?? ''
    const left = paneIds.slice(0, index).filter((id) => sharedIds.includes(id))
    const behind = left[left.length - 1] ?? ''
    const next = sharedIds[sharedIds.indexOf(behind) + 1]
    const besideChat = behind === chatPane || next === chatPane
    // A spot behind a pane only another workspace tab has is that tab's.
    const elsewhere =
      kept?.after && !sharedIds.includes(kept.after) ? kept.after : undefined
    const place = besideChat ? elsewhere : behind
    const { after: _after, tabs: _tabs, ...rest } = kept ?? {}
    return {
      ...rest,
      id,
      screen: after.screens[index] as TabScreen,
      size: resized || !kept ? sizes[index] * toStored : kept.size,
      side: index > paneIds.indexOf(chatPane) ? 'right' : 'left',
      ...(place === undefined ? {} : { after: place }),
      ...(drawnTabs?.[id] ? { tabs: drawnTabs[id] } : {}),
    }
  }

  const shownElsewhere = (chatId: string) =>
    Object.entries(rules.shown).some(
      ([tabId, list]) =>
        tabId !== after.id && list.some((chat) => chat.chatId === chatId),
    )
  let panels = all
  for (const chatId of touched) {
    const own = owners.flatMap((owner, index) =>
      owner === chatId ? [index] : [],
    )
    const storedPanels = all[chatId]?.panels ?? []
    const closed = (id: string) =>
      beforeIds.includes(id) && !own.some((index) => paneIds[index] === id)
    panels = withPanelsOf(
      panels,
      chatId,
      chatIds.includes(chatId)
        ? [
            ...own.map((index) => panelAt(index, chatId)),
            // Not drawn here, so not this edit's to drop.
            ...storedPanels.filter((panel) => !beforeIds.includes(panel.id)),
          ]
        : // Its column went: the panels wait for the chat as they were, and
          // the chat may still be on screen in another workspace tab.
          storedPanels.filter(
            (panel) =>
              !sharedIds.includes(panel.id) &&
              (shownElsewhere(chatId) || !closed(panel.id)),
          ),
    )
  }

  const sharedSizes = sizes.filter((_, index) => owners[index] === null)
  const total = sharedSizes.reduce((sum, size) => sum + size, 0)
  const nextSizes = sharedSizes.map((size) => size / total)
  const storedSizes = stored ? tabSizes(stored) : []
  // One width for every chat may have lifted a narrow column. Where the edit
  // left them alone, the tab's own columns stay as they are stored.
  const untouched =
    rules.share !== undefined &&
    stored !== undefined &&
    tabPaneIds(stored).join() === sharedIds.join() &&
    sameSizes(
      sharedSizes,
      sharedIds.map((id) => beforeSizes[beforeIds.indexOf(id)] ?? -1),
    )
  const paneTabs = Object.fromEntries(
    Object.entries(drawnTabs ?? {}).filter(([id]) => sharedIds.includes(id)),
  )
  return {
    tab: {
      ...drawn,
      columns: sharedIds.length,
      screens: after.screens.filter((_, index) => owners[index] === null),
      paneIds: sharedIds,
      sizes:
        untouched || sameSizes(nextSizes, storedSizes)
          ? storedSizes
          : nextSizes,
      ...(Object.keys(paneTabs).length > 0 ? { paneTabs } : {}),
    },
    panels,
  }
}

/** Run a workspace edit on the tabs as this browser draws them, and store what
    comes out where it belongs. */
export function inChatView(
  update: (state: WorkspaceState) => WorkspaceState,
  rules: ChatViewRules,
): (state: WorkspaceState) => WorkspaceState {
  return (state) => {
    const stored = state.chatPanels ?? {}
    const drawn = state.tabs.map((tab) =>
      projectTab(tab, stored, rules.shown[tab.id], rules.share),
    )
    const next = update({ ...state, tabs: drawn })
    let panels = stored
    const tabs = next.tabs.map((after) => {
      const index = drawn.findIndex((tab) => tab.id === after.id)
      if (index >= 0 && drawn[index] === after) return state.tabs[index]
      const settled = settleTab(
        state.tabs[index],
        drawn[index],
        after,
        panels,
        rules,
      )
      panels = settled.panels
      return settled.tab
    })
    return { ...next, tabs, chatPanels: panels }
  }
}

/** Keep only the columns of `chatId`: what an open from that chat may reuse. */
export function shownOnly(shown: ShownChats, chatId: string): ShownChats {
  return Object.fromEntries(
    Object.entries(shown).map(([tabId, chats]) => [
      tabId,
      chats.filter((chat) => chat.chatId === chatId),
    ]),
  )
}
