// viewport: phone chrome — the bar exists in the phone layout only: along the
// foot, or down the left side where height is short (`rail:`).

import { AppWindow, House, Plus } from '@iii-workers/icons'
import { Pressable } from '@/components/ui/Pressable'
import {
  displayLabel,
  type ScreenOption,
  useScreenOptions,
} from '@/components/workspace/use-screen-options'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { getDefaultBackend } from '@/lib/backend'
import { isAwaitingAnswer } from '@/lib/chat-activity'
import { useConversationsCtx } from '@/lib/conversations-context'
import { useNeedsYou } from '@/lib/needs-you'
import { paneTabsOf } from '@/lib/pane-tabs'
import { usePhoneBarHeld } from '@/lib/phone-shell'
import { cn } from '@/lib/utils'
import {
  isChatScreen,
  screenLabel,
  type TabScreen,
  tabPaneIds,
} from '@/lib/workspace-tabs'

interface PhoneBarItem {
  key: string
  column: number
  /** Present when the pane keeps several pages open behind one another. */
  paneTabId?: string
  screen: TabScreen | null
  label: string
  icon: ScreenOption['icon']
}

/** The open workspace's pages, in panel order, each of a pane's own tabs too. */
function barItems(
  workspace: UseWorkspaceTabsReturn,
  options: readonly ScreenOption[],
  extPageTitles: ReadonlyMap<string, string>,
): PhoneBarItem[] {
  const tab = workspace.activeTab
  return tabPaneIds(tab).flatMap((paneId, column): PhoneBarItem[] => {
    const entries = paneTabsOf(tab, paneId)
    if (entries.length === 0)
      return [
        { key: paneId, column, screen: null, label: 'New page', icon: Plus },
      ]
    return entries.map((entry) => {
      const option = options.find(
        (candidate) => candidate.value === entry.screen,
      )
      return {
        key: entry.id,
        column,
        paneTabId: entries.length > 1 ? entry.id : undefined,
        screen: entry.screen,
        label: displayLabel(
          option?.label ?? screenLabel(entry.screen, extPageTitles),
        ),
        icon: option?.icon ?? AppWindow,
      }
    })
  })
}

interface PhoneBarProps {
  workspace: UseWorkspaceTabsReturn
  home: boolean
  panelIndex: number
  onHome: () => void
  /** Show one of the workspace's pages. */
  onOpen: (column: number) => void
}

/**
 * The phone's bar: Home, then the pages of the open workspace. The page on
 * show is a tab cut out of the bar in the screen's own colour. Root screens
 * carry it; an open conversation holds it away (`useHoldPhoneBar`), unless the
 * list stands beside it.
 */
export function PhoneBar({
  workspace,
  home,
  panelIndex,
  onHome,
  onOpen,
}: PhoneBarProps) {
  const { screenOptions, extPageTitles } = useScreenOptions()
  const { conversations } = useConversationsCtx()
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  // Calls held for approval and open questions, in any chat.
  const held = useNeedsYou(phone && getDefaultBackend().id === 'real')
  const away = usePhoneBarHeld()
  if (away && !home) return null
  const items = barItems(workspace, screenOptions, extPageTitles)
  const needsYou =
    held.size > 0 ||
    conversations.some(
      (conversation) =>
        !conversation.parentId && isAwaitingAnswer(conversation),
    )
  const activeScreen = workspace.activeTab.screens[panelIndex] ?? null
  return (
    <nav
      aria-label="Workspace"
      data-phone-bar=""
      className="phone-bar flex shrink-0 overflow-x-auto border-edge border-t bg-bar px-3 font-inter sm:hidden rail:order-first rail:flex-col rail:overflow-x-hidden rail:overflow-y-auto rail:border-t-0 rail:border-r rail:px-0 rail:py-2"
    >
      <PhoneBarButton
        icon={House}
        label="Home"
        active={home}
        onClick={onHome}
      />
      {items.map((item) => {
        const active =
          !home && item.column === panelIndex && item.screen === activeScreen
        return (
          <PhoneBarButton
            key={item.key}
            icon={item.icon}
            label={item.label}
            active={active}
            waiting={
              item.screen !== null && isChatScreen(item.screen) && needsYou
            }
            onClick={() => {
              if (item.paneTabId)
                workspace.activatePaneTab(
                  workspace.activeTab.id,
                  tabPaneIds(workspace.activeTab)[item.column],
                  item.paneTabId,
                )
              onOpen(item.column)
            }}
          />
        )
      })}
    </nav>
  )
}

function PhoneBarButton({
  icon: Icon,
  label,
  active,
  waiting = false,
  onClick,
}: {
  icon: ScreenOption['icon']
  label: string
  active: boolean
  waiting?: boolean
  onClick: () => void
}) {
  return (
    <Pressable
      onClick={onClick}
      aria-current={active ? 'page' : undefined}
      aria-label={waiting ? `${label}, a chat needs you` : undefined}
      className={cn(
        'relative flex h-14 min-w-18 flex-1 flex-col items-center justify-center gap-1 rail:flex-none rail:w-18',
        active ? 'phone-bar-tab text-ink' : 'text-ink-faint',
      )}
    >
      <span className="relative">
        <Icon aria-hidden className="size-5" />
        {waiting ? (
          <span
            aria-hidden
            className={cn(
              'absolute -top-1 -right-1.5 size-2 rounded-full bg-warn ring-2',
              active ? 'ring-background' : 'ring-bar',
            )}
          />
        ) : null}
      </span>
      <span
        className={cn(
          'max-w-full truncate px-1 text-meta',
          active ? 'font-semibold' : 'font-medium',
        )}
      >
        {label}
      </span>
    </Pressable>
  )
}
