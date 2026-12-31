import {
  type Ref,
  type RefObject,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from 'react'
import { findRanges } from '@/lib/find-text'
import { openFoldOver } from '../FoldedText'
import { onReaderScroll } from '../reader-scroll'
import type { FindMarks } from './use-chat-find'

const HITS = 'chat-find'
const ACTIVE = 'chat-find-active'
/** Room kept between a hit and the edges of the view, for what is around it
 *  and for the bar. */
const MARGIN = 96
/** How long the rows around a hit may still take their heights. */
const SETTLE_FRAMES = 6
/** The same room beside a hit, in a line that is longer than its box. */
const SIDE = 24

function highlight(name: string): Highlight | null {
  if (typeof Highlight === 'undefined' || !globalThis.CSS?.highlights) {
    return null
  }
  let known = CSS.highlights.get(name)
  if (!known) {
    known = new Highlight()
    CSS.highlights.set(name, known)
  }
  return known
}

const messageIds = (row: Element | null) =>
  row instanceof HTMLElement ? (row.dataset.messageRow?.split(' ') ?? []) : []

const topRows = (content: HTMLElement | null) =>
  Array.from(content?.children ?? []).filter(
    (child): child is HTMLElement =>
      child instanceof HTMLElement && child.dataset.messageRow !== undefined,
  )

const topIn = (container: HTMLElement, row: HTMLElement) =>
  row.getBoundingClientRect().top - container.getBoundingClientRect().top

/** How far to scroll for `range` to stand in view with some room around it. */
function outOfView(container: HTMLElement, range: Range | undefined): number {
  const rect = range?.getBoundingClientRect()
  if (!rect || rect.height === 0) return 0
  const view = container.getBoundingClientRect()
  const room = Math.max(0, Math.min(MARGIN, (view.height - rect.height) / 2))
  const above = rect.top - (view.top + room)
  if (above < 0) return above
  const below = rect.bottom - (view.bottom - room)
  return below > 0 ? Math.min(below, above) : 0
}

/** A hit at the far end of a long line of code or a wide table. */
function showSideways(list: HTMLElement | null, range: Range) {
  for (
    let box = range.startContainer.parentElement;
    box && box !== list;
    box = box.parentElement
  ) {
    if (box.scrollWidth <= box.clientWidth) continue
    const { overflowX } = getComputedStyle(box)
    if (overflowX !== 'auto' && overflowX !== 'scroll') continue
    const hit = range.getBoundingClientRect()
    const view = box.getBoundingClientRect()
    if (hit.left < view.left) box.scrollLeft += hit.left - view.left - SIDE
    else if (hit.right > view.right)
      box.scrollLeft += hit.right - view.right + SIDE
  }
}

/** Takes the reader back to where they were before the search. */
export type ReturnFromFind = () => void

/**
 * Marks the hits in the rows that are drawn and goes to the active one.
 *
 * The marks are CSS highlights: no element is touched, so React never sees
 * them. A row that isn't drawn is mounted first; its hit is gone to when the
 * page has it, and again while the rows around it take their real heights.
 */
export function useFindMarks({
  open,
  mounted,
  marks,
  returnRef,
  containerRef,
  contentRef,
  rowKeyOf,
  mountRow,
  onVisit,
  scrollTo,
  followEnd,
  isFollowing,
}: {
  open: boolean
  /** False while the empty chat shows: there is no list then. */
  mounted: boolean
  marks: FindMarks | null
  returnRef: Ref<ReturnFromFind> | undefined
  containerRef: RefObject<HTMLElement | null>
  contentRef: RefObject<HTMLElement | null>
  /** The top-level row that holds a message. */
  rowKeyOf: (messageId: string) => string | undefined
  mountRow: (key: string) => void
  /** Lets go of the end, and of a place still being gone to. `opened`: the
   *  message has just unfolded for the hit, so it's higher than the list knows,
   *  and a chat that fitted its pane has an end to leave only now. */
  onVisit: (opened: boolean) => void
  scrollTo: (container: HTMLElement, top: number) => void
  followEnd: () => void
  isFollowing: () => boolean
}) {
  const latest = useRef({ marks, rowKeyOf, mountRow, onVisit, scrollTo })
  useLayoutEffect(() => {
    latest.current = { marks, rowKeyOf, mountRow, onVisit, scrollTo }
  })
  const paintRef = useRef<(() => void) | null>(null)
  const visitedRef = useRef<string | null>(null)
  const settleRef = useRef(0)
  const before = useRef<{ row: string; top: number } | 'end' | null>(null)

  /** Scrolls by what `off` says, and again while heights still change. */
  const settle = useCallback(
    (off: (container: HTMLElement) => number) => {
      cancelAnimationFrame(settleRef.current)
      let frames = 0
      const step = () => {
        const container = containerRef.current
        const by = container ? off(container) : 0
        if (container && Math.abs(by) >= 1) {
          latest.current.scrollTo(container, container.scrollTop + by)
        }
        frames += 1
        if (frames < SETTLE_FRAMES)
          settleRef.current = requestAnimationFrame(step)
      }
      step()
    },
    [containerRef],
  )

  // Where the reader was when the bar opened.
  useEffect(() => {
    const container = containerRef.current
    if (!open || !mounted || !container) return
    const row = topRows(contentRef.current).find(
      (one) => topIn(container, one) + one.offsetHeight > 0,
    )
    before.current = isFollowing()
      ? 'end'
      : row?.dataset.messageRow
        ? { row: row.dataset.messageRow, top: topIn(container, row) }
        : null
    // Once they scroll by themselves, a hit still on its way stays there.
    const stop = onReaderScroll(container, () => {
      cancelAnimationFrame(settleRef.current)
      visitedRef.current = latest.current.marks?.visit ?? null
    })
    return () => {
      stop()
      before.current = null
    }
  }, [open, mounted, containerRef, contentRef, isFollowing])

  const needle = marks?.needle
  useEffect(() => {
    const content = contentRef.current
    const hits = highlight(HITS)
    const active = highlight(ACTIVE)
    if (!needle || !mounted || !content) return
    const known = new Map<Element, Range[]>()
    let painted: Range[] = []
    const clear = () => {
      for (const range of painted) {
        hits?.delete(range)
        active?.delete(range)
      }
      painted = []
    }
    const rangesOf = (messageId: string): Range[] =>
      [...known].flatMap(([text, ranges]) =>
        messageIds(text.closest('[data-message-row]')).includes(messageId)
          ? ranges
          : [],
      )
    const activeRange = () => {
      const at = latest.current.marks?.active
      if (!at) return undefined
      const ranges = rangesOf(at.messageId)
      return ranges[Math.min(at.occurrence, ranges.length - 1)]
    }
    const paint = () => {
      clear()
      const now = latest.current.marks
      if (!now) return
      const drawn = new Set(content.querySelectorAll('[data-markdown]'))
      for (const text of known.keys()) if (!drawn.has(text)) known.delete(text)
      for (const text of drawn) {
        const ids = messageIds(text.closest('[data-message-row]'))
        if (!ids.some((id) => now.rows.has(id))) {
          known.delete(text)
          continue
        }
        let ranges = known.get(text)
        if (!ranges) {
          ranges = findRanges(text, needle)
          known.set(text, ranges)
        }
        for (const range of ranges) hits?.add(range)
        painted.push(...ranges)
      }
      const current = activeRange()
      if (current) {
        hits?.delete(current)
        active?.add(current)
      }
      if (!now.active || !now.visit || visitedRef.current === now.visit) {
        return
      }
      // One that is drawn too: it has to stay when it opens and the list goes
      // far down in it.
      const key = latest.current.rowKeyOf(now.active.messageId)
      if (key) latest.current.mountRow(key)
      if (!current || current.getClientRects().length === 0) return
      visitedRef.current = now.visit
      latest.current.onVisit(openFoldOver(current))
      settle((container) => outOfView(container, activeRange()))
      showSideways(containerRef.current, current)
    }
    paintRef.current = paint
    paint()
    let frame = 0
    const observer = new MutationObserver((changes) => {
      for (const { target } of changes) {
        const element =
          target instanceof Element ? target : target.parentElement
        const text = element?.closest('[data-markdown]')
        if (text) known.delete(text)
      }
      if (frame) return
      frame = requestAnimationFrame(() => {
        frame = 0
        paint()
      })
    })
    observer.observe(content, {
      childList: true,
      characterData: true,
      subtree: true,
    })
    return () => {
      observer.disconnect()
      cancelAnimationFrame(frame)
      clear()
      paintRef.current = null
    }
  }, [needle, mounted, containerRef, contentRef, settle])

  // biome-ignore lint/correctness/useExhaustiveDependencies: another hit, or more of them: the effect above keeps its observer.
  useEffect(() => {
    paintRef.current?.()
  }, [marks])

  useImperativeHandle(
    returnRef,
    () => () => {
      const place = before.current
      before.current = null
      if (place === 'end') followEnd()
      if (!place || place === 'end') return
      latest.current.mountRow(place.row)
      settle((container) => {
        const row = topRows(contentRef.current).find(
          (one) => one.dataset.messageRow === place.row,
        )
        return row ? topIn(container, row) - place.top : 0
      })
    },
    [contentRef, followEnd, settle],
  )
}
