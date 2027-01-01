/**
 * Draw a workspace tab with its chats' panels, and take an edited one apart
 * again. The model, and why it is one, is in `lib/chat-panels.ts`.
 */

import {
  type ChatPanel,
  type ChatPanels,
  chatHasScreen,
  type ShownChat,
  type ShownChats,
  withoutPanel,
  withPanelsOf,
} from '@/lib/chat-panels'
import { type ClosedPages, withPagesClosed } from '@/lib/closed-pages'
import { type PaneTab, paneTabsOf } from '@/lib/pane-tabs'
import { inOrderStarted, type PartOf } from '@/lib/session-parents'
import {
  isChatScreen,
  MAX_COLUMNS,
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

/** As far up as `crates/calling-chat` looks. */
const MAX_PARENTS = 8

/** The chat on screen that `owner`'s panels stand beside: itself, else the
    nearest chat it is part of. */
export function chatBeside(
  owner: string,
  chats: readonly ShownChat[],
  partOf?: PartOf,
): ShownChat | undefined {
  let id: string | undefined = owner
  for (let up = 0; id !== undefined && up <= MAX_PARENTS; up += 1) {
    const chat = chats.find((candidate) => candidate.chatId === id)
    if (chat) return chat
    id = partOf?.(id)?.parent
  }
  return undefined
}

const tabsOf = (panel: ChatPanel): PaneTab[] =>
  panel.tabs ?? [{ id: panel.id, screen: panel.screen }]

/** A page about to be opened for a chat, which may reuse only what that chat
    has: no other chat's panels, nor its sub-agents' copy of the page. */
interface Opening {
  chatId: string
  screen: TabScreen
}

/** The panels to draw beside `chat`: its own, then those of its sub-agents and
    side chats, without the pages that already stand there or were closed. */
function panelsBeside(
  chat: ShownChat,
  chats: readonly ShownChat[],
  all: ChatPanels,
  closed: ClosedPages,
  partOf?: PartOf,
  opening?: TabScreen,
): { panel: ChatPanel; chatId: string }[] {
  const own = (all[chat.chatId]?.panels ?? []).map((panel) => ({
    panel,
    chatId: chat.chatId,
  }))
  const pages = new Set(
    own.flatMap(({ panel }) => tabsOf(panel).map((tab) => tab.screen)),
  )
  for (const page of closed[chat.chatId]?.pages ?? []) pages.add(page)
  if (opening !== undefined) pages.add(opening)
  // Stored, a chat just edited comes last.
  const parts = Object.keys(all)
    .filter(
      (id) => id !== chat.chatId && chatBeside(id, chats, partOf) === chat,
    )
    .sort(inOrderStarted(partOf))
  const theirs = parts.flatMap((chatId) =>
    all[chatId].panels.flatMap((panel) => {
      const tabs = tabsOf(panel).filter((tab) => !pages.has(tab.screen))
      if (tabs.length === 0) return []
      for (const tab of tabs) pages.add(tab.screen)
      if (tabs.length === tabsOf(panel).length) return [{ panel, chatId }]
      const front = tabs.find((tab) => tab.screen === panel.screen) ?? tabs[0]
      return [{ panel: { ...panel, screen: front.screen, tabs }, chatId }]
    }),
  )
  return [...own, ...theirs]
}

/** A tab as this browser draws it: its columns plus the panels of its chats
    and of their sub-agents and side chats. */
export function projectTab(
  tab: WorkspaceTab,
  all: ChatPanels,
  shown: readonly ShownChat[] = [],
  partOf?: PartOf,
  opening?: Opening,
  closed: ClosedPages = {},
): WorkspaceTab {
  const paneIds = tabPaneIds(tab)
  const slots = new Map<string, { panel: ChatPanel; chatId: string }[]>()
  let count = paneIds.length
  let own = 0
  const chats = chatColumns(tab, shown)
  for (const chat of chats) {
    const { paneId, chatId } = chat
    if (opening && opening.chatId !== chatId) continue
    for (const entry of panelsBeside(
      chat,
      chats,
      all,
      closed,
      partOf,
      opening?.screen,
    )) {
      const { panel } = entry
      // A pane is drawn once; one the tab holds itself wins.
      if (paneIds.includes(panel.id)) continue
      // No more than a tab can hold: the rest stay with their chat.
      if (count >= MAX_COLUMNS) continue
      const beforeChat = paneIds[paneIds.indexOf(paneId) - 1] ?? ''
      const anchor =
        panel.after !== undefined &&
        (panel.after === '' || paneIds.includes(panel.after))
          ? panel.after
          : panel.side === 'right'
            ? paneId
            : beforeChat
      slots.set(anchor, [...(slots.get(anchor) ?? []), entry])
      own += panel.size
      count += 1
    }
  }
  if (slots.size === 0) return tab

  // Panels that ask for more than a divider could give them (two chats side by
  // side, each with half a tab of panels) leave every shared column its least
  // width. A width somebody dragged is drawn as it is.
  const least = minColumnFraction(count)
  const shrink =
    own > 1 - least + SAME_SIZE ? (1 - paneIds.length * least) / own : 1
  const sharedSizes = tabSizes(tab)
  const screens: (TabScreen | null)[] = []
  const drawnIds: string[] = []
  const sizes: number[] = []
  const paneTabs = { ...tab.paneTabs }
  const paneChats: Record<string, string> = {}
  const drawSlot = (anchor: string) => {
    for (const { panel, chatId } of slots.get(anchor) ?? []) {
      screens.push(panel.screen)
      drawnIds.push(panel.id)
      sizes.push(panel.size * shrink)
      paneChats[panel.id] = chatId
      if (panel.tabs) paneTabs[panel.id] = panel.tabs
    }
  }
  drawSlot('')
  paneIds.forEach((paneId, index) => {
    screens.push(tab.screens[index] ?? null)
    drawnIds.push(paneId)
    sizes.push(sharedSizes[index] * (1 - own * shrink))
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

/** Which chat asked for an edit, and which pages are every chat's. */
export interface ChatViewRules {
  shown: ShownChats
  /** The chat the person used last; a page it opens is its own. */
  asking: string | null
  /** Pages that stay the same whichever chat is on screen. */
  isShared: (screen: TabScreen) => boolean
  /** Which conversation a sub-agent or a side chat is part of. */
  partOf?: PartOf
  /** The page the edit opens for the asking chat. */
  opening?: Opening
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
      : rules.opening
        ? null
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
  /** Whether a chat only has its panels here because it is part of another:
      what is closed here, it keeps. */
  const isPart = (chatId: string) => {
    const beside = chatBeside(chatId, chats, rules.partOf)
    return beside !== undefined && beside.chatId !== chatId
  }
  /** The tabs of a panel left out here, because their pages stand there, or
      because they were closed here for a part that keeps them. */
  const leftOut = (panel: ChatPanel, keepsAll = false) => {
    const drawnHere = before?.paneTabs?.[panel.id]
    if (!drawnHere || !beforeIds.includes(panel.id)) return []
    const still =
      keepsAll && paneIds.includes(panel.id)
        ? paneTabsOf(after, panel.id)
        : drawnHere
    return tabsOf(panel).filter(({ id }) => !still.some((tab) => tab.id === id))
  }
  /** What stays of a panel that was closed or given away here. */
  const remains = (panel: ChatPanel): ChatPanel[] => {
    const tabs = leftOut(panel)
    if (tabs.length === 0) return []
    const [{ id: first }] = tabs
    const front = tabs.find((tab) => tab.screen === panel.screen) ?? tabs[0]
    // The pane may live on with what was given away. The same id each time:
    // an edit is made again on what the server has.
    const id = paneIds.includes(first) ? `${first}:rest` : first
    return [{ ...panel, id, screen: front.screen, tabs }]
  }
  const panelAt = (index: number, chatId: string): ChatPanel => {
    const id = paneIds[index]
    const kept = all[chatId]?.panels.find((panel) => panel.id === id)
    const chatPane = chatBeside(chatId, chats, rules.partOf)?.paneId ?? ''
    const left = paneIds.slice(0, index).filter((id) => sharedIds.includes(id))
    const behind = left[left.length - 1] ?? ''
    const next = sharedIds[sharedIds.indexOf(behind) + 1]
    const besideChat = behind === chatPane || next === chatPane
    // A spot behind a pane only another workspace tab has is that tab's.
    const elsewhere =
      kept?.after && !sharedIds.includes(kept.after) ? kept.after : undefined
    const place = besideChat ? elsewhere : behind
    const { after: _after, tabs: _tabs, ...rest } = kept ?? {}
    let screen = after.screens[index] as TabScreen
    let tabs = drawnTabs?.[id]
    const missing = kept ? leftOut(kept, isPart(chatId)) : []
    if (kept && missing.length > 0) {
      if (before?.screens[beforeIds.indexOf(id)] === screen)
        screen = kept.screen
      // An edit of any pane drops lists that hold only a pane's first tab.
      tabs = paneTabsOf(after, id)
      for (const tab of missing) tabs.splice(tabsOf(kept).indexOf(tab), 0, tab)
    }
    return {
      ...rest,
      id,
      screen,
      size: resized || !kept ? sizes[index] : kept.size,
      side: index > paneIds.indexOf(chatPane) ? 'right' : 'left',
      ...(place === undefined ? {} : { after: place }),
      ...(tabs ? { tabs } : {}),
    }
  }

  const shownElsewhere = (chatId: string) =>
    Object.entries(rules.shown).some(
      ([tabId, list]) =>
        tabId !== after.id && chatBeside(chatId, list, rules.partOf),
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
      chatBeside(chatId, chats, rules.partOf)
        ? [
            ...own.map((index) => panelAt(index, chatId)),
            // Not drawn here, so not this edit's to drop.
            ...storedPanels.flatMap((panel) =>
              own.some((index) => paneIds[index] === panel.id)
                ? []
                : beforeIds.includes(panel.id) &&
                    !(isPart(chatId) && !paneIds.includes(panel.id))
                  ? remains(panel)
                  : [panel],
            ),
          ]
        : // Its column went: the panels wait for the chat as they were, and
          // the chat may still be on screen in another workspace tab.
          storedPanels.flatMap((panel) =>
            !sharedIds.includes(panel.id) &&
            (shownElsewhere(chatId) || !closed(panel.id))
              ? [panel]
              : remains(panel),
          ),
    )
  }

  const sharedSizes = sizes.filter((_, index) => owners[index] === null)
  const total = sharedSizes.reduce((sum, size) => sum + size, 0)
  const nextSizes = sharedSizes.map((size) => size / total)
  const storedSizes = stored ? tabSizes(stored) : []
  const paneTabs = Object.fromEntries(
    Object.entries(drawnTabs ?? {}).filter(([id]) => sharedIds.includes(id)),
  )
  return {
    tab: {
      ...drawn,
      columns: sharedIds.length,
      screens: after.screens.filter((_, index) => owners[index] === null),
      paneIds: sharedIds,
      sizes: sameSizes(nextSizes, storedSizes) ? storedSizes : nextSizes,
      ...(Object.keys(paneTabs).length > 0 ? { paneTabs } : {}),
    },
    panels,
  }
}

/** Whether one of the parts of `chatId` has `screen` open. */
function partHas(
  chatId: string,
  screen: TabScreen,
  all: ChatPanels,
  besideOf: (id: string) => string | undefined,
): boolean {
  return Object.keys(all).some(
    (id) =>
      id !== chatId &&
      besideOf(id) === chatId &&
      chatHasScreen(all, id, screen),
  )
}

/** The pages an edit closed beside each chat that a part of it has open: its
    own page, whose copy would come up now, or the part's. */
function withClosings(
  closed: ClosedPages,
  before: WorkspaceTab,
  after: WorkspaceTab,
  all: ChatPanels,
  rules: ChatViewRules,
): ClosedPages {
  const chats = chatColumns(after, rules.shown[after.id] ?? [])
  const besideOf = (id: string) => chatBeside(id, chats, rules.partOf)?.chatId
  /** Every page on screen, with the chat it stands beside. */
  const pagesOf = (tab: WorkspaceTab) =>
    tabPaneIds(tab).flatMap((paneId) => {
      const owner = tab.paneChats?.[paneId]
      const chatId = owner === undefined ? undefined : besideOf(owner)
      return paneTabsOf(tab, paneId).map((entry) => ({ ...entry, chatId }))
    })
  const still = pagesOf(after)
  return pagesOf(before).reduce((next, { id, screen, chatId }) => {
    // Given to every chat it is still there, as itself.
    const stands = still.some(
      (page) =>
        page.id === id || (page.chatId === chatId && page.screen === screen),
    )
    return chatId && !stands && partHas(chatId, screen, all, besideOf)
      ? withPagesClosed(next, chatId, [screen])
      : next
  }, closed)
}

/**
 * Close a pane that has left the screen with its chat meanwhile. `beside` is
 * the chat it stood beside: another one's panel is closed there only.
 */
export function withPanelClosed(
  state: WorkspaceState,
  paneId: string,
  tabIds: readonly string[] | undefined,
  beside: string | undefined,
  partOf?: PartOf,
): WorkspaceState {
  const all = state.chatPanels ?? {}
  const [owner, set] =
    Object.entries(all).find(([, { panels }]) =>
      panels.some(({ id }) => id === paneId),
    ) ?? []
  const panel = set?.panels.find(({ id }) => id === paneId)
  if (!owner || !panel) return state
  const pages = tabsOf(panel)
    .filter(({ id }) => !tabIds || tabIds.includes(id))
    .map(({ screen }) => screen)
  const chatPanels =
    beside === undefined || beside === owner
      ? withoutPanel(all, paneId, tabIds)
      : all
  if (beside === undefined) return { ...state, chatPanels }
  const here = [{ paneId: '', chatId: beside }]
  const besideOf = (id: string) => chatBeside(id, here, partOf)?.chatId
  return {
    ...state,
    chatPanels,
    closedPages: withPagesClosed(
      state.closedPages ?? {},
      beside,
      pages.filter((page) => partHas(beside, page, chatPanels, besideOf)),
    ),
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
    const closed = state.closedPages ?? {}
    const drawn = state.tabs.map((tab) =>
      projectTab(
        tab,
        stored,
        rules.shown[tab.id],
        rules.partOf,
        rules.opening,
        closed,
      ),
    )
    const next = update({ ...state, tabs: drawn })
    let panels = stored
    let closedPages = closed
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
      if (index >= 0)
        closedPages = withClosings(
          closedPages,
          drawn[index],
          after,
          stored,
          rules,
        )
      panels = settled.panels
      return settled.tab
    })
    return { ...next, tabs, chatPanels: panels, closedPages }
  }
}
