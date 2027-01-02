import type { WheelEvent } from 'react'

/**
 * Whether a turn of the wheel over a hint is meant for what lies under it. A
 * hint is drawn outside the list it belongs to, so the wheel can't pass it on.
 * Not so for a zoom (Ctrl), for text marked in the hint, and for a hint that
 * scrolls its own content. The console's own copy, which this package can't
 * import, is `ade/web/src/lib/wheel-leaves.ts`.
 */
export function wheelLeaves(event: WheelEvent<HTMLElement>): boolean {
  if (event.ctrlKey) return false
  const hint = event.currentTarget
  const marked = window.getSelection()
  // Either end: a mark can start on the page. Not `containsNode`, which is also
  // true once the whole page is marked.
  if (
    marked &&
    !marked.isCollapsed &&
    (hint.contains(marked.anchorNode) || hint.contains(marked.focusNode))
  )
    return false
  let node = event.target instanceof Element ? event.target : null
  while (node && hint.contains(node)) {
    if (
      node.scrollHeight > node.clientHeight &&
      /^(auto|scroll)$/.test(getComputedStyle(node).overflowY)
    )
      return false
    node = node.parentElement
  }
  return true
}
