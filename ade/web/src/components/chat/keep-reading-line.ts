/*
 * Adapted from T3 Code (https://github.com/pingdotgg/t3code), commit
 * a8c6b102f7541d272ce7facf9d161c5715225a38,
 * apps/web/src/lib/preserveReadingPosition.ts.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * Changed here: the line is a text node and an offset, not a live Range (a
 * streamed word rewrites its text, which puts a Range back to the paragraph's
 * start); it holds against every change of height, not only of the width; and
 * a line inside something that scrolls by itself is never taken; and what
 * somebody opens is held while it opens.
 */

import { onReaderScroll, scrollsByItself } from './reader-scroll'

/** Longer than a phone's last fling corrections, which TanStack holds back. */
const STILL_MS = 200
const FIRST_LINE_PX = 24
const STEP_PX = 8

interface Line {
  /** A line of text, or something the person opened. */
  node: Text | HTMLElement
  offset: number
  /** Where it stands, from the top of the view. */
  top: number
}

function lineTop(scroller: HTMLElement, node: Line['node'], offset: number) {
  if (node instanceof HTMLElement) {
    const rect = node.getBoundingClientRect()
    return rect.height > 0
      ? rect.top - scroller.getBoundingClientRect().top
      : null
  }
  const range = document.createRange()
  range.setStart(node, Math.min(offset, node.data.length))
  range.collapse(true)
  const rect = range.getBoundingClientRect()
  return rect.height > 0
    ? rect.top - scroller.getBoundingClientRect().top
    : null
}

/** The first line of text near the top of the view. */
function readLine(scroller: HTMLElement): Line | null {
  const box = scroller.getBoundingClientRect()
  const x = box.left + box.width / 2
  for (let y = FIRST_LINE_PX; y < box.height / 2; y += STEP_PX) {
    const position = document.caretPositionFromPoint?.(x, box.top + y)
    // Safari before 18.4.
    const range = position
      ? null
      : document.caretRangeFromPoint?.(x, box.top + y)
    const node = position?.offsetNode ?? range?.startContainer
    if (!(node instanceof Text) || !scroller.contains(node)) continue
    // The output of a running call scrolls inside its pane: no line to hold.
    if (scrollsByItself(scroller, node)) continue
    const offset = position?.offset ?? range?.startOffset ?? 0
    const top = lineTop(scroller, node, offset)
    if (top !== null && top >= 0 && top < box.height) {
      return { node, offset, top }
    }
  }
  return null
}

export interface ReadingLineKeeper {
  /** Takes over a correction the list is about to make: true while a line is
   *  held. It is made with the line's own, or as it is if the line goes. */
  takes: (delta: number) => boolean
  /** Before a jump: where it lands is measured with the list's corrections in
   *  it, and those taken over for a line would be made once more after it. */
  letGo: () => void
  stop: () => void
}

/**
 * Keeps the line somebody reads where it is while the text around it changes
 * its height: the pane gets wider, a picture further up in the same message
 * arrives. While the person scrolls, the list itself keeps the rows in place;
 * once they read, this does, down to the line inside a long row. It lets go as
 * soon as they scroll again.
 */
export function keepReadingLine({
  scroller,
  content,
  enabled,
  move,
}: {
  scroller: HTMLElement
  content: HTMLElement
  enabled: () => boolean
  move: (delta: number) => void
}): ReadingLineKeeper {
  let line: Line | null = null
  let timer: ReturnType<typeof setTimeout> | null = null
  let touching = false
  let taken = 0
  let width = content.offsetWidth
  // Where the rows end. The column's own height says too little: the list keeps
  // it from shrinking until its observer ran.
  const rowsEnd = () => {
    const last = content.lastElementChild as HTMLElement | null
    return last ? last.offsetTop + last.offsetHeight : 0
  }
  let end = rowsEnd()

  /** Laid out at a width the observer is still to report: what stands where
   *  now is not what anybody saw. The column's, not the pane's: a setting can
   *  change it alone, and the text wraps by it. */
  const resizing = () => content.offsetWidth !== width
  /** The same for rows just drawn, which the list is still to correct for. */
  const growing = () => rowsEnd() !== end
  const readOnceStill = () => {
    if (timer !== null) clearTimeout(timer)
    timer = setTimeout(() => {
      timer = null
      if (resizing() || growing()) return readOnceStill()
      line = enabled() && !touching ? readLine(scroller) : null
    }, STILL_MS)
  }
  const letGo = () => {
    line = null
    if (taken !== 0) move(taken)
    taken = 0
    readOnceStill()
  }
  const drift = () => {
    if (!line || !enabled() || !scroller.contains(line.node)) return null
    const top = lineTop(scroller, line.node, line.offset)
    return top === null ? null : top - line.top
  }
  const hold = () => {
    width = content.offsetWidth
    end = rowsEnd()
    if (!line) {
      if (timer === null && enabled()) readOnceStill()
      return
    }
    const moved = drift()
    if (moved === null) return letGo()
    taken = 0
    if (Math.abs(moved) <= 0.5) return
    move(moved)
    // At the end of the list there may be no room to move: stay there then.
    const left = drift()
    if (left !== null && Math.abs(left) > 1) line.top += left
  }
  const onScroll = () => {
    if (resizing()) return
    // The list's own corrections leave the line where it was; a jump doesn't.
    const moved = drift()
    if (moved === null || Math.abs(moved) > 1) letGo()
  }
  const onTouchStart = () => {
    touching = true
    letGo()
  }
  const onTouchEnd = () => {
    touching = false
    letGo()
  }

  // A batch shows its latest call, and the earlier ones above it once it opens:
  // the line held until now can be that call, and would take the list along. So
  // what was pressed stays under the pointer.
  const onPress = (event: MouseEvent) => {
    const pressed = (event.target as Element | null)?.closest<HTMLElement>(
      '[aria-expanded]',
    )
    if (!pressed || !scroller.contains(pressed)) return
    if (scrollsByItself(scroller, pressed)) return
    // Also makes the corrections taken over for the line before.
    letGo()
    const top = lineTop(scroller, pressed, 0)
    if (top === null) return
    if (timer !== null) clearTimeout(timer)
    timer = null
    line = { node: pressed, offset: 0, top }
  }

  const observer = new ResizeObserver(hold)
  observer.observe(scroller)
  observer.observe(content)
  const stopListening = onReaderScroll(scroller, letGo)
  scroller.addEventListener('click', onPress, { capture: true })
  scroller.addEventListener('scroll', onScroll, { passive: true })
  scroller.addEventListener('touchstart', onTouchStart, { passive: true })
  scroller.addEventListener('touchend', onTouchEnd, { passive: true })
  scroller.addEventListener('touchcancel', onTouchEnd, { passive: true })
  return {
    takes: (delta) => {
      if (drift() === null) return false
      taken += delta
      return true
    },
    letGo,
    stop: () => {
      observer.disconnect()
      if (timer !== null) clearTimeout(timer)
      stopListening()
      scroller.removeEventListener('click', onPress, { capture: true })
      scroller.removeEventListener('scroll', onScroll)
      scroller.removeEventListener('touchstart', onTouchStart)
      scroller.removeEventListener('touchend', onTouchEnd)
      scroller.removeEventListener('touchcancel', onTouchEnd)
    },
  }
}
