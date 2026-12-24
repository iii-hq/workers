import { Menu, Search, Settings, SquareHelp } from '@iii-workers/icons'
import { useMemo, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Kbd } from '@/components/shadcn/kbd'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { KeyHint } from '@/components/ui/KeyHint'
import { Pressable } from '@/components/ui/Pressable'
import { ThemeSwitch } from '@/components/ui/ThemeSwitch'
import { Wordmark } from '@/components/ui/Wordmark'
import { EngineIndicator } from '@/components/workspace/EngineIndicator'
import { MobileWorkspaceMenu } from '@/components/workspace/MobileWorkspaceMenu'
import { NeedsCount } from '@/components/workspace/NeedsCount'
import { TabLimitNotice } from '@/components/workspace/TabLimitNotice'
import { TabStrip } from '@/components/workspace/TabStrip'
import { useScreenOptions } from '@/components/workspace/use-screen-options'
import type { ThemePreference } from '@/hooks/use-theme'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { shortcutChord } from '@/lib/keybindings/chord'
import { bindingsFor, hoverTitle } from '@/lib/keybindings/registry'
import { requestShortcutsDialog } from '@/lib/shortcuts-request'
import { tabLimitReachedTitle } from '@/lib/tab-limit'
import { useExtPages, useMachine, usePageNeeds } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import {
  extPageIdForScreen,
  tabColumns,
  tabLabel,
  tabNeeds,
} from '@/lib/workspace-tabs'

// viewport: phone chrome — the two sm utilities here swap the phone header
// (menu, panel dots, 48px touch targets) for the desktop menu bar.

export interface WorkspaceHeaderProps {
  workspace: UseWorkspaceTabsReturn
  /** Close a workspace after the dirty-work guard has had its say. */
  onCloseTab: (id: string) => void
  mobilePanelIndex: number
  /** Show another panel on a phone (the header dots). */
  onMobilePanelIndexChange: (index: number) => void
  settingsOpen: boolean
  onToggleSettings: () => void
  onOpenPalette: () => void
  theme: ThemePreference
  onThemeChange: (theme: ThemePreference) => void
}

/**
 * The console's top bar, set in Inter on the neutral palette.
 *
 * Desktop (640px and up) is a 48px menu bar: the wordmark, the workspace
 * tab strip, then the control cluster — search (spelling its own chord),
 * the theme, help and the settings toggle. Phones get a 56px header on the
 * page canvas (so it and the pane header below read as one block) with the
 * workspace menu, the mark (or the panel position dots when the workspace
 * has several panels) and search; the menu itself is a bottom sheet
 * (`MobileWorkspaceMenu`).
 *
 * The `onboarding-*` classes are tour anchors read by the onboarding
 * worker, never styling; keep them on the same elements.
 */
export function WorkspaceHeader({
  workspace,
  onCloseTab,
  mobilePanelIndex,
  onMobilePanelIndexChange,
  settingsOpen,
  onToggleSettings,
  onOpenPalette,
  theme,
  onThemeChange,
}: WorkspaceHeaderProps) {
  const { extPageTitles, screenOptions } = useScreenOptions()
  const screenIcons = useMemo(
    () => new Map(screenOptions.map((option) => [option.value, option.icon])),
    [screenOptions],
  )
  const pageNeeds = usePageNeeds()
  const machine = useMachine()
  // On a phone the workspaces are in a sheet. The page the Console opens on
  // has a number to show, so while a tab has it they are in view.
  const firstPages = useExtPages()
    .filter((page) => page.opensFirst)
    .map((page) => page.id)
  const phoneTabs =
    workspace.tabs.length > 1 &&
    workspace.tabs.some((tab) =>
      tab.screens.some(
        (screen) =>
          screen !== null &&
          firstPages.includes(extPageIdForScreen(screen) ?? ''),
      ),
    )
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false)
  const columns = tabColumns(workspace.activeTab)
  const paletteBinding = bindingsFor('palette.toggle')[0] ?? 'Mod+K'
  const paletteTitle = hoverTitle('Search and commands', 'palette.toggle')
  const limitTitle = tabLimitReachedTitle(workspace.tabLimit)

  return (
    <>
      <header className="app-safe-top grid h-14 shrink-0 grid-cols-[1fr_auto_1fr] items-center bg-background px-3 font-inter text-foreground sm:hidden">
        <div className="flex items-center">
          <Button
            variant="quiet"
            size="icon-touch"
            onClick={() => setMobileMenuOpen(true)}
            aria-label="open workspace menu"
            className="icon-host"
          >
            <Menu
              className="icon-motion icon-motion--menu size-5"
              aria-hidden
            />
          </Button>
        </div>

        <div className="flex h-12 min-w-12 items-center justify-center">
          {columns > 1 ? (
            // Phones show one panel at a time: tap a dot to switch panels.
            <nav
              className="flex items-center"
              aria-label={`panel ${mobilePanelIndex + 1} of ${columns}`}
            >
              {columns <= 7 ? (
                Array.from({ length: columns }, (_, index) => (
                  <Pressable
                    // biome-ignore lint/suspicious/noArrayIndexKey: panel dots are positional
                    key={index}
                    aria-label={`show panel ${index + 1}`}
                    aria-current={
                      index === mobilePanelIndex ? 'true' : undefined
                    }
                    onClick={() => onMobilePanelIndexChange(index)}
                    className="flex h-control-touch w-6 items-center justify-center rounded-md"
                  >
                    <span
                      className={cn(
                        'size-1.5 rounded-full transition-colors duration-(--motion-duration-control)',
                        index === mobilePanelIndex
                          ? 'bg-primary'
                          : 'bg-secondary',
                      )}
                      aria-hidden
                    />
                  </Pressable>
                ))
              ) : (
                <Pressable
                  aria-label="show next panel"
                  onClick={() =>
                    onMobilePanelIndexChange((mobilePanelIndex + 1) % columns)
                  }
                  className="flex h-control-touch items-center rounded-md px-2 font-mono text-body text-muted-foreground tabular-nums"
                >
                  {mobilePanelIndex + 1} / {columns}
                </Pressable>
              )}
            </nav>
          ) : machine ? (
            <EngineIndicator align="center" className="h-control-touch" />
          ) : (
            // One panel: the bar's middle carries the mark, as the desktop
            // bar does, so the header reads as the app's and not as a gap.
            <Wordmark appearance="live" className="h-[1.2rem] w-auto" />
          )}
        </div>

        <div className="flex items-center justify-end">
          {/* A phone has no ⌘K. Search is the console's way of reaching
 anything, so it gets a first-class affordance rather than a row
 buried in the workspace menu. */}
          <Button
            variant="quiet"
            size="icon-touch"
            onClick={onOpenPalette}
            aria-label="search the ADE"
            className="icon-host"
          >
            <Search
              className="icon-motion icon-motion--search size-5"
              aria-hidden
            />
          </Button>
        </div>
      </header>

      {phoneTabs ? (
        <nav
          aria-label="Workspaces"
          data-phone-tabs
          className="flex shrink-0 overflow-x-auto border-b border-border bg-background font-inter sm:hidden"
        >
          {workspace.tabs.map((tab) => (
            <Pressable
              key={tab.id}
              aria-current={
                tab.id === workspace.activeTabId ? 'page' : undefined
              }
              onClick={() => workspace.activateTab(tab.id)}
              className="flex h-control-touch min-w-28 flex-auto items-center justify-center gap-2 px-3 text-sm whitespace-nowrap text-muted-foreground focus-visible:ring-inset border-b-2 border-transparent aria-[current]:border-foreground aria-[current]:font-medium aria-[current]:text-foreground"
            >
              <span className="min-w-0 truncate">
                {tabLabel(tab, extPageTitles)}
              </span>
              <NeedsCount count={tabNeeds(tab, pageNeeds)} />
            </Pressable>
          ))}
        </nav>
      ) : null}

      <MobileWorkspaceMenu
        open={mobileMenuOpen}
        onOpenChange={setMobileMenuOpen}
        workspace={workspace}
        extPageTitles={extPageTitles}
        pageNeeds={pageNeeds}
        settingsOpen={settingsOpen}
        onActivate={workspace.activateTab}
        onCloseTab={onCloseTab}
        onToggleSettings={onToggleSettings}
        onOpenPalette={onOpenPalette}
      />

      {/* learn-iii-menu-bar: tour anchor (workers/learn-iii) — a selector,
 not styling. Do not remove. */}
      {/* The bar is the browser's frame; the active tab (canvas-coloured,
 flared at its feet) reads as the sheet the workspace is drawn on.
 Light: the bar is neutral-100 like the canvas, so a neutral-200
 hairline along its foot separates it from the page — an inset
 shadow, so the active tab paints over it and opens into the page.
 Dark: the bar is a step lighter than the canvas; no line. */}
      <header className="learn-iii-menu-bar hidden h-12 shrink-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-4 bg-sidebar px-3 font-inter text-foreground [--chrome-edge:var(--border)] dark:[--chrome-edge:color-mix(in_oklab,var(--foreground)_10%,var(--sidebar))] shadow-[inset_0_-1px_0_var(--chrome-edge)] sm:grid">
        <div className="flex h-full min-w-0 items-end gap-1">
          <span className="flex size-8 shrink-0 items-center justify-center self-center">
            {/* 20% under the 24px mark it replaced: 19.2px. */}
            <Wordmark appearance="live" className="h-[1.2rem] w-auto" />
          </span>
          {/* Which computer this is comes before what is open on it. */}
          {machine ? (
            <EngineIndicator className="mr-1 shrink-0 self-center" />
          ) : null}
          <TabStrip
            tabs={workspace.tabs}
            activeTabId={workspace.activeTabId}
            extPageTitles={extPageTitles}
            screenIcons={screenIcons}
            pageNeeds={pageNeeds}
            onActivate={workspace.activateTab}
            onClose={onCloseTab}
            onCreate={() => workspace.createTab({ columns: 1 })}
            createDisabled={!workspace.canCreateTab}
            createDisabledTitle={limitTitle}
            onRename={workspace.renameTab}
            onReorder={workspace.reorderTab}
          />
        </div>

        {/* The bar's right-hand cluster: search, the theme, then help and
 settings — every control that is about the app rather than the
 work sits together at the top right. Search keeps a fixed pill
 and carries its own chord (the caps teach ⌘K on sight); it sits
 right, not centre, so the tab strip gets every other pixel of
 the bar. */}
        <div className="flex items-center gap-1">
          {/* Which engine this ADE talks to, always in view but quiet: a
 status dot and the engine's host:port as plain text, with the full
 address a click away. It is status, not an action. */}
          {machine ? null : <EngineIndicator />}
          {/* Search reads as a field: a hairline, no fill, the chord as a
 quiet hint at its end. */}
          <Button
            variant="hairline"
            size="sm"
            onClick={onOpenPalette}
            aria-label={paletteTitle}
            title={paletteTitle}
            /* learn-iii-palette: tour anchor (workers/learn-iii). Do not remove. */
            className="learn-iii-palette icon-host ml-1 w-56 justify-start"
          >
            <Search
              className="icon-motion icon-motion--search size-4 shrink-0"
              aria-hidden
            />
            <span className="min-w-0 flex-1 truncate text-left">Search</span>
            {/* Each key in its own hairline box, like the palette's caps. */}
            <KeyHint binding={paletteBinding} />
          </Button>
          <span aria-hidden className="mx-1.5 h-4 w-px bg-border" />
          {/* Light, System, Dark: one pill, the choice under a sliding disc. */}
          <ThemeSwitch value={theme} onChange={onThemeChange} />
          {/* Help opens the shortcuts reference outright, not a palette
 search. */}
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  variant="quiet"
                  size="icon-sm"
                  onClick={() => requestShortcutsDialog()}
                  aria-label="Help and keyboard shortcuts"
                  className="icon-host"
                >
                  <SquareHelp className="size-4" aria-hidden />
                </Button>
              }
            />
            <TooltipContent side="bottom">
              Keyboard shortcuts<Kbd>{shortcutChord('app.shortcuts')}</Kbd>
            </TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  // An open settings page reads as pressed (aria-pressed paints
                  // the selected wash, as before).
                  variant="quiet"
                  size="icon-sm"
                  onClick={onToggleSettings}
                  aria-label="ADE settings"
                  aria-pressed={settingsOpen}
                  // learn-iii-settings: tour anchor (workers/learn-iii). Do not remove.
                  className="learn-iii-settings icon-host"
                >
                  <Settings className="size-4" aria-hidden />
                </Button>
              }
            />
            <TooltipContent side="bottom">
              Settings<Kbd>{shortcutChord('app.settings')}</Kbd>
            </TooltipContent>
          </Tooltip>
        </div>
      </header>
      <TabLimitNotice limit={workspace.tabLimit} />
    </>
  )
}
