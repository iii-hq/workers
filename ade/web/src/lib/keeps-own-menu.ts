// Adapted from T3 Code (apps/web/src/components/chat/ThreadDetailsPanel.tsx).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
import type { MouseEvent } from 'react'

/**
 * Whether a right-click keeps the browser's own menu: on a link, a field or
 * selected text, and in a popup the panel opened, whose events arrive here
 * through React.
 */
export function keepsOwnMenu(event: MouseEvent<HTMLElement>): boolean {
  const { target, currentTarget: panel } = event
  if (!(target instanceof Element) || !panel.contains(target)) return true
  if (target.closest('input, textarea, select, [contenteditable], a[href]'))
    return true
  const selection = panel.ownerDocument.getSelection()
  return Boolean(
    selection &&
      !selection.isCollapsed &&
      (panel.contains(selection.anchorNode) ||
        panel.contains(selection.focusNode)),
  )
}
