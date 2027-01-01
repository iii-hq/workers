// viewport: phone chrome — Home exists in the phone layout only.

import { Check, Plus, Search, Settings, X } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { EngineIndicator } from '@/components/workspace/EngineIndicator'
import {
  displayLabel,
  type ScreenOption,
  useScreenOptions,
} from '@/components/workspace/use-screen-options'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { tabLimitReachedTitle } from '@/lib/tab-limit'
import {
  screenLabel,
  type TabScreen,
  tabColumns,
  tabLabel,
} from '@/lib/workspace-tabs'

interface PhoneHomeProps {
  workspace: UseWorkspaceTabsReturn
  /** A workspace was picked: show its pages. */
  onOpenWorkspace: (tabId: string) => void
  onCloseWorkspace: (tabId: string) => void
  onOpenScreen: (screen: TabScreen) => void
  onOpenPalette: () => void
  onOpenSettings: () => void
}

/**
 * The phone's Home: the engine, one search, the workspaces and every page.
 * It stands where the desktop has its menu bar, so nothing of the ADE is
 * further than a tap from the bottom bar.
 */
export function PhoneHome({
  workspace,
  onOpenWorkspace,
  onCloseWorkspace,
  onOpenScreen,
  onOpenPalette,
  onOpenSettings,
}: PhoneHomeProps) {
  const { screenOptions, extPageTitles } = useScreenOptions()
  const closable = workspace.tabs.length > 1
  return (
    <main
      data-phone-home=""
      className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain bg-background font-inter sm:hidden"
    >
      <div className="flex flex-col gap-5 px-4 pt-3 pb-6">
        <EngineIndicator variant="home" />

        <Pressable
          onClick={onOpenPalette}
          className="flex h-11.5 w-full shrink-0 items-center gap-2.5 rounded-xl border border-edge bg-card px-3.5 text-left text-base text-ink-faint"
        >
          <Search className="size-4.5 shrink-0" aria-hidden />
          <span className="truncate">Search pages, chats and workers</span>
        </Pressable>

        <section
          aria-labelledby="phone-home-workspaces"
          className="flex flex-col gap-2.5"
        >
          <div className="flex min-h-5 items-center justify-between">
            <h2
              id="phone-home-workspaces"
              className="text-sm font-medium text-ink-faint"
            >
              Workspaces
            </h2>
            <Button
              variant="ghost"
              size="touch"
              className="-my-3 -mr-4"
              disabled={!workspace.canCreateTab}
              title={
                workspace.canCreateTab
                  ? undefined
                  : tabLimitReachedTitle(workspace.tabLimit)
              }
              aria-label="New workspace"
              onClick={() => workspace.createTab({ columns: 1 })}
            >
              <Plus aria-hidden />
              New
            </Button>
          </div>
          <ul className="divide-y divide-edge overflow-hidden rounded-xl border border-edge bg-card">
            {workspace.tabs.map((tab) => {
              const active = tab.id === workspace.activeTabId
              const name = tabLabel(tab, extPageTitles)
              const pages = Array.from(
                { length: tabColumns(tab) },
                (_, column) => tab.screens[column] ?? null,
              )
                .map((screen) =>
                  screen
                    ? displayLabel(
                        screenLabel(screen as TabScreen, extPageTitles),
                      )
                    : 'Empty',
                )
                .join(' · ')
              // A one-page workspace named after its page says it once.
              const detail = pages === displayLabel(name) ? null : pages
              return (
                <li key={tab.id} className="flex items-center">
                  <Pressable
                    aria-current={active ? 'true' : undefined}
                    onClick={() => onOpenWorkspace(tab.id)}
                    className="flex min-h-15 min-w-0 flex-1 items-center gap-3 py-2 pr-2 pl-3.5 text-left"
                  >
                    <span className="flex min-w-0 flex-1 flex-col">
                      <span className="truncate text-base leading-5.5 font-medium text-ink">
                        {displayLabel(name)}
                      </span>
                      {detail ? (
                        <span className="truncate text-body leading-4.5 text-ink-faint">
                          {detail}
                        </span>
                      ) : null}
                    </span>
                    {active ? (
                      <Check
                        className="mr-1.5 size-4.5 shrink-0 text-ink"
                        aria-hidden
                      />
                    ) : null}
                  </Pressable>
                  {closable ? (
                    <IconButton
                      size="touch"
                      variant="quiet"
                      tooltip={false}
                      onClick={() => onCloseWorkspace(tab.id)}
                      label={`Close ${name}`}
                      className="shrink-0"
                    >
                      <X className="size-4" aria-hidden />
                    </IconButton>
                  ) : null}
                </li>
              )
            })}
          </ul>
        </section>

        <section
          aria-labelledby="phone-home-pages"
          className="flex flex-col gap-2.5"
        >
          <h2
            id="phone-home-pages"
            className="text-sm font-medium text-ink-faint"
          >
            Pages
          </h2>
          <div className="grid grid-cols-[repeat(auto-fill,minmax(5rem,1fr))] gap-x-2 gap-y-2.5">
            {screenOptions.map((option) => (
              <PageTile
                key={option.value}
                icon={option.icon}
                label={displayLabel(option.label)}
                onClick={() => onOpenScreen(option.value)}
              />
            ))}
            <PageTile
              icon={Settings}
              label="Settings"
              onClick={onOpenSettings}
            />
          </div>
        </section>
      </div>
    </main>
  )
}

function PageTile({
  icon: Icon,
  label,
  onClick,
}: {
  icon: ScreenOption['icon']
  label: string
  onClick: () => void
}) {
  return (
    <Pressable
      onClick={onClick}
      className="flex min-w-0 flex-col items-center gap-1.5 rounded-lg py-1.5"
    >
      <span className="flex size-14 items-center justify-center rounded-xl border border-edge bg-card text-ink">
        <Icon aria-hidden className="size-6" />
      </span>
      <span className="w-full truncate text-center text-body leading-4.5 text-ink">
        {label}
      </span>
    </Pressable>
  )
}
