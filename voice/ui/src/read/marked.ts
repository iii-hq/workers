/** The text somebody marked in a reply, for who wants to hear it from there. */

import { Alignment } from './align'
import { offsetAt, shownText } from './shown'

/** What is marked, when that begins in `element`. A copy: the page's own goes with the next click. */
export function markedIn(element: HTMLElement | null): Range | null {
  const selection = window.getSelection()
  if (!element || !selection?.rangeCount || selection.isCollapsed) return null
  const range = selection.getRangeAt(0)
  return element.contains(range.startContainer) ? range.cloneRange() : null
}

/** Finds the first marked word in what is said of the reply. Behind the last one there is nothing to read, and not all of it again. */
export function startOf(mark: Range, element: HTMLElement, code: boolean): (said: string) => number {
  // Now: the mark is gone as soon as the reply is drawn anew.
  const shown = shownText([element], code)
  const at = offsetAt(shown, mark.startContainer, mark.startOffset)
  return (said) => (at === null ? null : new Alignment(said, shown.value).spokenAt(at)) ?? said.length
}
