/**
 * The ⋮ menu beside the address bar: what a browser keeps behind its own
 * menu, scoped to this tab. Downloads has its own row, as in a browser's
 * menu (it opens the dock's Downloads pane). The developer tools (console,
 * network, downloads, history) live here too — hidden until asked for,
 * like a browser's. Every row is also a page command, so ⌘K lists the same verbs
 * with their keys; the menu is the mouse path.
 */

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@iii-dev/console-ui'
import { EllipsisVertical, Minus, Plus, RefreshCw } from '@iii-workers/icons'
import { cn } from '../lib/cn'

export interface PageMenuActions {
  newTab: () => void
  newIncognitoTab: () => void
  findInPage: () => void
  takeScreenshot: () => void
  screenshotToChat: () => void
  printToPdf: () => void
  zoomIn: () => void
  zoomOut: () => void
  zoomReset: () => void
  toggleDevtools: () => void
  showDownloads: () => void
  clearSiteData: () => void
  toggleDeviceToolbar: () => void
  importCookies: () => void
  copyCookies: () => void
  showDiagnostics: () => void
  openSavedSets: () => void
}

interface PageMenuProps {
  actions: PageMenuActions
  zoom: number
  devtoolsOpen: boolean
  canSendToChat: boolean
  /** Other chats' tabs: whether they are shown, and the switch. */
  otherTabs?: { shown: boolean; show: (all: boolean) => void }
  onOpenSettings?: () => void
}

export function PageMenu({
  actions,
  zoom,
  devtoolsOpen,
  canSendToChat,
  otherTabs,
  onOpenSettings,
}: PageMenuProps) {
  const row = (
    label: string,
    action: keyof PageMenuActions,
    options: { disabled?: boolean } = {},
  ) => (
    <DropdownMenuItem
      onSelect={() => actions[action]()}
      disabled={options.disabled}
    >
      {label}
    </DropdownMenuItem>
  )
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          className="br-ui-chrome-btn"
          title="browser menu"
          aria-label="browser menu"
        >
          <EllipsisVertical size={16} aria-hidden />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" sideOffset={6} className="br-ui-menu">
        {row('New tab', 'newTab')}
        {row('New incognito tab', 'newIncognitoTab')}
        {otherTabs ? (
          <DropdownMenuItem onSelect={() => otherTabs.show(!otherTabs.shown)}>
            {otherTabs.shown ? "Only this chat's tabs" : 'Show all tabs'}
          </DropdownMenuItem>
        ) : null}
        <DropdownMenuSeparator />
        {row('Downloads', 'showDownloads')}
        {row('Find in page', 'findInPage')}
        {row('Print to PDF', 'printToPdf')}
        <DropdownMenuSeparator />
        <fieldset className="br-ui-menu-zoom">
          <legend className="br-ui-menu-zoom-legend">Zoom</legend>
          <span className="br-ui-menu-zoom-controls">
            <button
              type="button"
              className="br-ui-chrome-btn"
              onClick={actions.zoomOut}
              disabled={zoom <= 50}
              aria-label="zoom out"
              title="zoom out"
            >
              <Minus size={16} aria-hidden />
            </button>
            <span
              className={cn('br-ui-menu-zoom-level', zoom !== 100 && 'is-set')}
              aria-live="polite"
            >
              {zoom}%
            </span>
            <button
              type="button"
              className="br-ui-chrome-btn"
              onClick={actions.zoomIn}
              disabled={zoom >= 200}
              aria-label="zoom in"
              title="zoom in"
            >
              <Plus size={16} aria-hidden />
            </button>
            <button
              type="button"
              className="br-ui-chrome-btn"
              onClick={actions.zoomReset}
              disabled={zoom === 100}
              aria-label="reset zoom"
              title="reset zoom"
            >
              <RefreshCw size={16} aria-hidden />
            </button>
          </span>
        </fieldset>
        <DropdownMenuSeparator />
        {row(
          devtoolsOpen ? 'Hide developer tools' : 'Developer tools',
          'toggleDevtools',
        )}
        {row('Show device toolbar', 'toggleDeviceToolbar')}
        {row('Take a screenshot', 'takeScreenshot')}
        {row('Screenshot to chat', 'screenshotToChat', {
          disabled: !canSendToChat,
        })}
        <DropdownMenuSeparator />
        {row('Import cookies…', 'importCookies')}
        {row('Copy cookies', 'copyCookies')}
        {row('Clear cookies and site data…', 'clearSiteData')}
        <DropdownMenuSeparator />
        {row('Saved annotations', 'openSavedSets')}
        {row('Browser diagnostics', 'showDiagnostics')}
        {onOpenSettings ? (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={onOpenSettings}>Browser settings…</DropdownMenuItem>
          </>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
