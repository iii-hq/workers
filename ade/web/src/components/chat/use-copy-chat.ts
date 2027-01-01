import { type RefObject, useEffect, useState } from 'react'
import { flushSync } from 'react-dom'
import { listInUse } from './use-print-chat'

/** From outside, so that it holds the chat whichever rows come and go. */
const rangeAround = (content: HTMLElement) => {
  const range = document.createRange()
  range.selectNode(content)
  return range
}

/**
 * Select all begins and ends in the console around the list. A selection with
 * an end inside it is a part, and stays the browser's. (Chromium's
 * `containsNode` says no to a range that is exactly around the node.)
 */
const holds = (selection: Selection, chat: Range) => {
  if (selection.rangeCount === 0) return false
  // Firefox gives one selection in pieces, around what can't be selected.
  const first = selection.getRangeAt(0)
  const last = selection.getRangeAt(selection.rangeCount - 1)
  return (
    first.compareBoundaryPoints(Range.START_TO_START, chat) <= 0 &&
    last.compareBoundaryPoints(Range.END_TO_END, chat) >= 0
  )
}

/**
 * True while a whole chat is being copied, after Select all: the list then
 * draws every loaded row and not only those near the view. The browser reads
 * the selection when the last `copy` listener has returned, so they are drawn
 * before it does, and what it copies is what the chat shows, without the
 * console around it.
 */
export function useCopyChat(
  containerRef: RefObject<HTMLElement | null>,
  contentRef: RefObject<HTMLElement | null>,
  /** False while the empty chat shows: there is no list then. */
  mounted: boolean,
): boolean {
  const [copying, setCopying] = useState(false)
  useEffect(() => {
    if (!mounted) return
    let timer: number | undefined
    const copy = (event: ClipboardEvent) => {
      const content = contentRef.current
      const selection = document.getSelection()
      if (event.defaultPrevented || !content || !selection) return
      // A field copies its own text, whatever is selected on the page.
      const { target } = event
      if (target instanceof Element && target.closest('input, textarea')) return
      const chat = rangeAround(content)
      if (!holds(selection, chat)) return
      if (listInUse() !== containerRef.current) return
      flushSync(() => setCopying(true))
      selection.removeAllRanges()
      selection.addRange(chat)
      window.clearTimeout(timer)
      timer = window.setTimeout(() => setCopying(false))
    }
    document.addEventListener('copy', copy)
    return () => {
      document.removeEventListener('copy', copy)
      window.clearTimeout(timer)
      setCopying(false)
    }
  }, [containerRef, contentRef, mounted])
  return copying
}
