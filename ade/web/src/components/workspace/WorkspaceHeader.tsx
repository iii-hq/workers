import { Search, Settings, SquareHelp } from '@iii-workers/icons'
import { useMemo } from 'react'
import { Button } from '@/components/shadcn/button'
import { Kbd } from '@/components/shadcn/kbd'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { KeyHint } from '@/components/ui/KeyHint'
import { ThemeSwitch } from '@/components/ui/ThemeSwitch'
import { Wordmark } from '@/components/ui/Wordmark'
import { EngineIndicator } from '@/components/workspace/EngineIndicator'
import { TabLimitNotice } from '@/components/workspace/TabLimitNotice'
import { TabStrip } from '@/components/workspace/TabStrip'
import { useScreenOptions } from '@/components/workspace/use-screen-options'
import type { ThemePreference } from '@/hooks/use-theme'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { shortcutChord } from '@/lib/keybindings/chord'
import { bindingsFor, hoverTitle } from '@/lib/keybindings/registry'
import { requestShortcutsDialog } from '@/lib/shortcuts-request'
import { tabLimitReachedTitle } from '@/lib/tab-limit'

// viewport: phone chrome — the menu bar is the desktop's. A phone has the
// bottom bar and Home instead (PhoneBar, PhoneHome).

export interface WorkspaceHeaderProps {
  workspace: UseWorkspaceTabsReturn
  /** Close a workspace after the dirty-work guard has had its say. */
  onCloseTab: (id: string) => void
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
 * the theme, help and the settings toggle. A phone has no top bar of its
 * own: each page's header is the only one, and the bottom bar (`PhoneBar`)
 * with Home (`PhoneHome`) carries what this one does.
 *
 * The `onboarding-*` classes are tour anchors read by the onboarding
 * worker, never styling; keep them on the same elements.
 */
export function WorkspaceHeader({
  workspace,
  onCloseTab,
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
  const paletteBinding = bindingsFor('palette.toggle')[0] ?? 'Mod+K'
  const paletteTitle = hoverTitle('Search and commands', 'palette.toggle')
  const limitTitle = tabLimitReachedTitle(workspace.tabLimit)

  return (
    <>
      {/* learn-iii-menu-bar: tour anchor (workers/learn-iii) — a selector,
 not styling. Do not remove. */}
      {/* The bar is the browser's frame; the active tab (canvas-coloured,
 flared at its feet) reads as the sheet the workspace is drawn on.
 Light: the bar is neutral-100 like the canvas, so a neutral-200
 hairline along its foot separates it from the page — an inset
 shadow, so the active tab paints over it and opens into the page.
 Dark: the bar is a step lighter than the canvas; no line. */}
      <header className="learn-iii-menu-bar hidden h-12 shrink-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-4 bg-bar px-3 font-inter text-foreground [--chrome-edge:var(--border)] dark:[--chrome-edge:color-mix(in_oklab,var(--foreground)_10%,var(--bar))] shadow-[inset_0_-1px_0_var(--chrome-edge)] sm:grid">
        <div className="flex h-full min-w-0 items-end gap-1">
          <span className="flex size-8 shrink-0 items-center justify-center self-center">
            {/* 20% under the 24px mark it replaced: 19.2px. */}
            <Wordmark appearance="live" className="h-[1.2rem] w-auto" />
          </span>
          <TabStrip
            tabs={workspace.tabs}
            activeTabId={workspace.activeTabId}
            extPageTitles={extPageTitles}
            screenIcons={screenIcons}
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
          <EngineIndicator />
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
