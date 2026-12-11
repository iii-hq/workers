import {
  Check,
  PanelsTopLeft,
  Plus,
  Search,
  Settings,
  X,
} from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { SheetPage } from '@/components/ui/SheetNavigation'
import { EngineIndicator } from '@/components/workspace/EngineIndicator'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { tabLimitReachedTitle } from '@/lib/tab-limit'
import { cn } from '@/lib/utils'
import {
  screenLabel,
  type TabScreen,
  tabColumns,
  tabLabel,
} from '@/lib/workspace-tabs'

interface MobileWorkspaceMenuProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  workspace: UseWorkspaceTabsReturn
  extPageTitles: ReadonlyMap<string, string>
  settingsOpen: boolean
  onActivate: (tabId: string) => void
  onCloseTab: (tabId: string) => void
  onToggleSettings: () => void
  onOpenPalette: () => void
}

export function MobileWorkspaceMenu({
  open,
  onOpenChange,
  workspace,
  extPageTitles,
  settingsOpen,
  onActivate,
  onCloseTab,
  onToggleSettings,
  onOpenPalette,
}: MobileWorkspaceMenuProps) {
  return (
    <BottomSheet open={open} onOpenChange={onOpenChange}>
      <BottomSheetContent>
        <SheetPage
          title="Workspace"
          description="Choose a workspace, then swipe between its panels."
          contentClassName="flex flex-col overflow-hidden"
        >
          <div className="min-h-0 flex-1 overflow-y-auto px-3">
            {/* The phone header has no room for the engine: it is named
 here, where a phone goes looking for everything else. */}
            <EngineIndicator variant="row" className="mb-2" />
            {/* The same search the header opens, repeated here because this
 sheet is where a phone goes looking for everything else. */}
            <Button
              variant="muted"
              size="touch"
              onClick={() => {
                onOpenChange(false)
                onOpenPalette()
              }}
              className="mb-3 w-full justify-start"
            >
              <Search className="size-5" aria-hidden />
              Search the ADE
            </Button>

            <ul className="space-y-1" aria-label="Workspaces">
              {workspace.tabs.map((tab) => {
                const active = tab.id === workspace.activeTabId
                const panels = Array.from(
                  { length: tabColumns(tab) },
                  (_, column) => tab.screens[column] ?? null,
                )

                return (
                  <li
                    key={tab.id}
                    className={cn(
                      'group flex min-h-16 items-stretch rounded-sm',
                      active
                        ? 'bg-surface-selected hover:bg-surface-active'
                        : 'hover:bg-surface-hover',
                    )}
                  >
                    <Pressable
                      onClick={() => {
                        onActivate(tab.id)
                        onOpenChange(false)
                      }}
                      className="flex min-w-0 flex-1 items-center gap-3 px-3 py-2 text-left focus-visible:ring-2 focus-visible:ring-inset"
                    >
                      <PanelsTopLeft
                        className={cn(
                          'size-5 shrink-0',
                          active ? 'text-ink' : 'text-ink-faint',
                        )}
                        aria-hidden
                      />
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate font-sans text-base font-medium text-ink">
                          {tabLabel(tab, extPageTitles)}
                        </span>
                        <span className="truncate font-sans text-base text-ink-faint">
                          {panels
                            .map((screen, column) =>
                              screen
                                ? screenLabel(
                                    screen as TabScreen,
                                    extPageTitles,
                                  )
                                : `empty panel ${column + 1}`,
                            )
                            .join(' · ')}
                        </span>
                      </span>
                      {active ? (
                        <Check
                          className="size-5 shrink-0 text-ink"
                          aria-hidden
                        />
                      ) : null}
                    </Pressable>
                    {workspace.tabs.length > 1 ? (
                      <IconButton
                        size="touch"
                        tooltip={false}
                        onClick={() => onCloseTab(tab.id)}
                        label={`Close ${tabLabel(tab, extPageTitles)}`}
                        className="self-center"
                      >
                        <X className="size-4" aria-hidden />
                      </IconButton>
                    ) : null}
                  </li>
                )
              })}
            </ul>

            <Button
              variant="muted"
              size="touch"
              onClick={() => {
                workspace.createTab({ columns: 1 })
                onOpenChange(false)
              }}
              aria-disabled={!workspace.canCreateTab || undefined}
              disabled={!workspace.canCreateTab}
              title={
                workspace.canCreateTab
                  ? undefined
                  : tabLimitReachedTitle(workspace.tabLimit)
              }
              className="mt-2 w-full justify-start"
            >
              <Plus className="size-5 text-ink-faint" aria-hidden />
              {workspace.canCreateTab
                ? 'New workspace'
                : `New workspace · limit of ${workspace.tabLimit} reached`}
            </Button>
          </div>

          <div className="mt-3 grid shrink-0 grid-cols-2 gap-2 border-t border-border px-3 pt-3">
            <Button
              variant="quiet"
              size="touch"
              onClick={() => {
                onOpenChange(false)
                onOpenPalette()
              }}
              className="justify-start"
            >
              <Search className="size-5" aria-hidden />
              Search
            </Button>
            <Button
              // An open settings page reads as pressed (aria-pressed paints
              // the selected wash, as before).
              variant="quiet"
              size="touch"
              aria-pressed={settingsOpen}
              onClick={() => {
                onOpenChange(false)
                onToggleSettings()
              }}
              className="justify-start"
            >
              <Settings className="size-5" aria-hidden />
              Settings
            </Button>
          </div>
        </SheetPage>
      </BottomSheetContent>
    </BottomSheet>
  )
}
