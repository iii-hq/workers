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
import { NeedsCount } from '@/components/workspace/NeedsCount'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { tabLimitReachedTitle } from '@/lib/tab-limit'
import { cn } from '@/lib/utils'
import {
  screenLabel,
  type TabScreen,
  tabColumns,
  tabLabel,
  tabNeeds,
} from '@/lib/workspace-tabs'

interface MobileWorkspaceMenuProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  workspace: UseWorkspaceTabsReturn
  extPageTitles: ReadonlyMap<string, string>
  /** Page id -> how many things on it need the person. */
  pageNeeds: ReadonlyMap<string, number>
  settingsOpen: boolean
  onActivate: (tabId: string) => void
  onCloseTab: (tabId: string) => void
  onToggleSettings: () => void
  onOpenPalette: () => void
}

/**
 * The phone's workspace drawer, laid out like a settings list rather than
 * a stack of boxes: search first, then the workspaces as one grouped card
 * (a hairline between rows, the current one ticked, New workspace as its
 * last row), and a footer with the engine's status and Settings.
 */
export function MobileWorkspaceMenu({
  open,
  onOpenChange,
  workspace,
  extPageTitles,
  pageNeeds,
  settingsOpen,
  onActivate,
  onCloseTab,
  onToggleSettings,
  onOpenPalette,
}: MobileWorkspaceMenuProps) {
  const closable = workspace.tabs.length > 1

  return (
    <BottomSheet open={open} onOpenChange={onOpenChange}>
      <BottomSheetContent>
        <SheetPage
          title="Workspaces"
          contentClassName="flex flex-col overflow-hidden"
        >
          <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 pb-2">
            {/* The same search the header opens: this sheet is where a phone
 goes looking for everything else. */}
            <Pressable
              onClick={() => {
                onOpenChange(false)
                onOpenPalette()
              }}
              className="flex h-control-touch w-full shrink-0 items-center gap-2.5 rounded-lg bg-muted px-3.5 text-left font-sans text-base text-ink-faint transition-colors duration-150 hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
            >
              <Search className="size-4.5 shrink-0" aria-hidden />
              Search pages, chats and workers
            </Pressable>

            <div className="shrink-0 divide-y divide-border overflow-hidden rounded-xl bg-card ring-1 ring-card-edge">
              <ul aria-label="Workspaces" className="divide-y divide-border">
                {workspace.tabs.map((tab) => {
                  const active = tab.id === workspace.activeTabId
                  const name = tabLabel(tab, extPageTitles)
                  const panels = Array.from(
                    { length: tabColumns(tab) },
                    (_, column) => tab.screens[column] ?? null,
                  ).map((screen, column) =>
                    screen
                      ? screenLabel(screen as TabScreen, extPageTitles)
                      : `empty panel ${column + 1}`,
                  )
                  // The panels line says something only when it adds to the
                  // name: a one-panel "chat" workspace is just "chat".
                  const detail =
                    panels.length > 1 || panels[0] !== name
                      ? panels.join(' · ')
                      : null

                  return (
                    <li key={tab.id} className="flex min-h-14 items-center">
                      <Pressable
                        aria-current={active ? 'true' : undefined}
                        onClick={() => {
                          onActivate(tab.id)
                          onOpenChange(false)
                        }}
                        className="flex min-h-14 min-w-0 flex-1 items-center gap-3 self-stretch pr-2 pl-3 text-left transition-colors duration-150 hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset"
                      >
                        <span
                          aria-hidden
                          className={cn(
                            'flex size-8 shrink-0 items-center justify-center rounded-md',
                            active
                              ? 'bg-surface-selected text-ink'
                              : 'bg-muted text-ink-faint',
                          )}
                        >
                          <PanelsTopLeft className="size-4" />
                        </span>
                        <span className="flex min-w-0 flex-1 flex-col">
                          <span className="flex items-center gap-2">
                            <span className="truncate font-sans text-base font-medium text-ink">
                              {name}
                            </span>
                            <NeedsCount count={tabNeeds(tab, pageNeeds)} />
                          </span>
                          {detail ? (
                            <span className="truncate font-sans text-sm text-ink-faint">
                              {detail}
                            </span>
                          ) : null}
                        </span>
                        {active ? (
                          <Check
                            className="size-4.5 shrink-0 text-ink"
                            aria-hidden
                          />
                        ) : null}
                      </Pressable>
                      {closable ? (
                        <IconButton
                          size="touch"
                          variant="quiet"
                          tooltip={false}
                          onClick={() => onCloseTab(tab.id)}
                          label={`Close ${name}`}
                          className="mr-1 shrink-0"
                        >
                          <X className="size-4" aria-hidden />
                        </IconButton>
                      ) : null}
                    </li>
                  )
                })}
              </ul>
              <Pressable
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
                className="flex min-h-14 w-full items-center gap-3 px-3 text-left font-sans text-base text-ink-faint transition-colors duration-150 hover:bg-surface-hover hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset disabled:pointer-events-none disabled:opacity-50"
              >
                <span
                  aria-hidden
                  className="flex size-8 shrink-0 items-center justify-center rounded-md border border-dashed border-border"
                >
                  <Plus className="size-4" />
                </span>
                {workspace.canCreateTab
                  ? 'New workspace'
                  : `New workspace · limit of ${workspace.tabLimit} reached`}
              </Pressable>
            </div>
          </div>

          {/* Which engine this runs on, and the way to Settings. */}
          <div className="mt-2 flex shrink-0 items-center gap-3 border-t border-border px-4 pt-2">
            <EngineIndicator variant="row" className="min-w-0 flex-1" />
            <Button
              // An open settings page reads as pressed (aria-pressed paints
              // the selected wash).
              variant="quiet"
              size="touch"
              aria-pressed={settingsOpen}
              onClick={() => {
                onOpenChange(false)
                onToggleSettings()
              }}
              className="-mr-2 shrink-0"
            >
              <Settings className="size-4.5" aria-hidden />
              Settings
            </Button>
          </div>
        </SheetPage>
      </BottomSheetContent>
    </BottomSheet>
  )
}
