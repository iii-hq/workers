/**
 * Focus handoff for a screen the keyboard asked for.
 *
 * Opening a page from the palette, a go-to chord, a deep link or a worker's
 * `panels.open` records the screen here; the workspace panes consume the
 * request once that screen has a pane and move focus into it, so the next
 * keystroke already goes to the page instead of to wherever the pointer was.
 */

import { useLayoutEffect, useRef } from 'react'
import { bringBack } from '@/lib/full-pane'

/** With `forChat`, the chat whose pane of that screen is meant. */
export interface PaneFocusRequest {
  screen: string
  forChat?: string | null
}

let requested: PaneFocusRequest | null = null
let pending: AbortController | undefined

// A worker may register seconds after the pane opens. Give up as soon as
// the person moves on, even if focus returns to the body before it loads.
function beginRequest(stage: 'layout' | 'screen' | 'target'): AbortSignal {
  clearPaneFocusRequest()
  pending = new AbortController()
  const { signal } = pending
  const options = { capture: true, signal }
  for (const type of ['pointerdown', 'keydown', 'wheel', 'touchstart']) {
    window.addEventListener(type, clearPaneFocusRequest, options)
  }
  // The provisional chat can take the caret and disappear before the saved
  // layout arrives. A closing palette also restores its opener before the
  // command's first frame. Once waiting on a target, any focus move wins.
  if (stage !== 'layout') {
    let closing =
      stage === 'screen' && document.activeElement?.closest('[role="dialog"]')
    window.addEventListener(
      'focusin',
      () => {
        if (closing && !closing.isConnected) {
          closing = null
          return
        }
        clearPaneFocusRequest()
      },
      options,
    )
    const timer = window.setTimeout(clearPaneFocusRequest, 5000)
    signal.addEventListener('abort', () => window.clearTimeout(timer))
  }
  return signal
}

export function requestPaneFocus(
  screen: string,
  forChat?: string | null,
): void {
  beginRequest('screen')
  requested = { screen, forChat }
}

/** The pending request, if its screen is among `screens`; consuming clears it. */
export function takePaneFocusRequest(
  screens: readonly (string | null)[],
): PaneFocusRequest | null {
  if (requested === null) return null
  if (!screens.includes(requested.screen)) return null
  const request = requested
  clearPaneFocusRequest()
  return request
}

export function clearPaneFocusRequest(): void {
  requested = null
  pending?.abort()
  pending = undefined
}

/** Move focus into a pane: its own autofocus target first, else the root. */
export function focusPane(root: HTMLElement, restore = false): void {
  clearPaneFocusRequest()
  // Other tabs stay mounted behind the shown one. Their targets never win,
  // even while the shown page is still waiting for its worker.
  const page = root.querySelector('[data-pane-tab-shown]') ?? root
  // `tab` alone is for a click on one of the page's own tabs: a file that is
  // open after a reload must not take the first letter somebody presses.
  const target = () =>
    page.querySelector<HTMLElement>(
      '[data-autofocus]:not([data-autofocus="tab"])',
    )
  const available = () =>
    document.activeElement === document.body || document.activeElement === root
  if (restore && !available()) return
  bringBack(root)
  const ready = target()
  if (ready) {
    ready.focus({ preventScroll: true })
    return
  }
  // Only an explicit command needs a fallback for pages without a target.
  if (!restore) root.focus({ preventScroll: true })
  if (!available()) return
  const signal = beginRequest('target')
  const observer = new MutationObserver(() => {
    if (!available() || !page.isConnected) return clearPaneFocusRequest()
    const element = target()
    if (!element) return
    clearPaneFocusRequest()
    element.focus({ preventScroll: true })
  })
  observer.observe(page, {
    childList: true,
    subtree: true,
    attributeFilter: ['data-autofocus'],
  })
  signal.addEventListener('abort', () => observer.disconnect())
}

export function paneRoot(paneId: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    `[data-workspace-pane-id="${CSS.escape(paneId)}"]`,
  )
}

/** Restore once, after the server layout replaces the temporary local one. */
export function usePaneFocus(restoreId: string | null, layout: string): void {
  const restore = useRef<AbortSignal | null>(null)
  useLayoutEffect(() => {
    restore.current = beginRequest('layout')
    return clearPaneFocusRequest
  }, [])
  // biome-ignore lint/correctness/useExhaustiveDependencies: a pane or screen change ends the old handoff.
  useLayoutEffect(() => {
    if (restoreId === null) return
    if (restore.current && !restore.current.aborted) {
      const root = paneRoot(restoreId)
      if (root) focusPane(root, true)
    }
    return () => {
      // A command opening a new pane is still waiting for its first frame.
      if (requested === null) clearPaneFocusRequest()
    }
  }, [restoreId, layout])
}

/**
 * The key a pane's page commands are registered under: the tab the node is
 * in when its pane holds several (`data-pane-tab-id`), else the pane's id.
 */
export function paneKeyOf(node: EventTarget | null): string | undefined {
  const element = node as Element | null
  if (typeof element?.closest !== 'function') return undefined
  const tab = element.closest<HTMLElement>('[data-pane-tab-id]')
  return tab?.dataset.paneTabId ?? paneRootOf(node)?.dataset.workspacePaneId
}

/** The pane root that contains `node`, if any. */
export function paneRootOf(node: EventTarget | null): HTMLElement | null {
  const element = node as Element | null
  if (typeof element?.closest !== 'function') return null
  return element.closest<HTMLElement>('[data-workspace-pane-id]')
}
