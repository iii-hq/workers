import type { Virtualizer } from '@tanstack/react-virtual'
import { type RefObject, useCallback, useLayoutEffect } from 'react'
import { tailScrollTarget } from './tail-scroll'
import { TIMELINE_MINIMAP_TARGET_OFFSET } from './timeline-minimap-geometry'
import { rowSlot } from './transcript-window'

export type TranscriptVirtualizer = Virtualizer<HTMLElement, HTMLDivElement>

/**
 * Where the viewport's top edge is among the virtualizer's row places. Those
 * leave out what stands above the first row and corrections still on their
 * way, so it is read off a row that is mounted.
 */
export function viewportStart(
  virtualizer: TranscriptVirtualizer,
  container: HTMLElement,
): number {
  const { range, measurementsCache, elementsCache } = virtualizer
  if (range) {
    const last = Math.min(range.endIndex, measurementsCache.length - 1)
    for (let index = range.startIndex; index <= last; index += 1) {
      const row = measurementsCache[index]
      const node = elementsCache.get(row.key)
      if (!node?.isConnected) continue
      return (
        row.start +
        container.getBoundingClientRect().top -
        node.getBoundingClientRect().top
      )
    }
  }
  return container.scrollTop
}

/** The row a jump is landing on, and the commits that took so far. */
export type RowLanding = { key: React.Key; commits: number }

/** Commits a landing may take: each mounts rows it has to measure first. */
const MAX_LANDING_COMMITS = 10

/**
 * Gives every mounted row its exact height now. While the list scrolls the
 * virtualizer leaves that to the ResizeObserver, and a row's first height is
 * in whole pixels: either would move the target after the landing.
 */
function measureMountedRows(virtualizer: TranscriptVirtualizer) {
  for (const node of virtualizer.elementsCache.values()) {
    if (!node.isConnected) continue
    const { height } = node.getBoundingClientRect()
    if (height === 0) continue
    virtualizer.resizeItem(
      virtualizer.indexFromElement(node),
      rowSlot(node, height),
    )
  }
}

/**
 * Lands a row just under the top edge and stops following the tail. Far or
 * upward it jumps, for the reason `scrollRowToCenter` does, and also when a
 * row on the way was never measured: the target would move during the glide.
 */
export function useJumpToRow({
  landingRef,
  containerRef,
  virtualizer,
  reducedMotionRef,
  writeScrollTop,
  glideTo,
  pauseTailFollow,
}: {
  /**
   * Set while a jump lands. The virtualizer must leave the offset alone then:
   * the landing reads it off the rows, and on a touch screen a correction is
   * held back and would come after it.
   */
  landingRef: RefObject<RowLanding | null>
  containerRef: RefObject<HTMLElement | null>
  virtualizer: TranscriptVirtualizer
  reducedMotionRef: RefObject<boolean>
  /** Says whether it moved the window, so that a commit follows. */
  writeScrollTop: (container: HTMLElement, scrollTop: number) => boolean
  glideTo: (container: HTMLElement, scrollTop: number) => void
  pauseTailFollow: () => void
}): (rowIndex: number) => void {
  const targetOf = useCallback(
    (container: HTMLElement, rowIndex: number) => {
      const row = virtualizer.measurementsCache[rowIndex]
      const node = virtualizer.elementsCache.get(row.key)
      const distance = node?.isConnected
        ? node.getBoundingClientRect().top -
          container.getBoundingClientRect().top
        : row.start - viewportStart(virtualizer, container)
      return Math.max(
        0,
        Math.min(
          tailScrollTarget(container),
          container.scrollTop + distance - TIMELINE_MINIMAP_TARGET_OFFSET,
        ),
      )
    },
    [virtualizer],
  )

  // The rows around a jump mount in the commits after it.
  useLayoutEffect(() => {
    const landing = landingRef.current
    const container = containerRef.current
    if (!landing) return
    const node = virtualizer.elementsCache.get(landing.key)
    let moved = false
    if (container && node?.isConnected) {
      measureMountedRows(virtualizer)
      const target = targetOf(container, virtualizer.indexFromElement(node))
      moved = writeScrollTop(container, target)
    }
    landingRef.current =
      moved && landing.commits < MAX_LANDING_COMMITS
        ? { key: landing.key, commits: landing.commits + 1 }
        : null
  })

  return useCallback(
    (rowIndex: number) => {
      const container = containerRef.current
      const row = virtualizer.measurementsCache[rowIndex]
      if (!container || !row) return
      landingRef.current = { key: row.key, commits: 0 }
      measureMountedRows(virtualizer)
      landingRef.current = null
      const target = targetOf(container, rowIndex)
      const distance = target - container.scrollTop
      pauseTailFollow()
      if (Math.abs(distance) < 1) return
      const { range, itemSizeCache, options } = virtualizer
      let known = range !== null
      for (
        let i = range?.startIndex ?? rowIndex;
        known && i < rowIndex;
        i += 1
      ) {
        known = itemSizeCache.has(options.getItemKey(i))
      }
      if (
        known &&
        !reducedMotionRef.current &&
        distance > 0 &&
        distance <= container.clientHeight * 2
      ) {
        glideTo(container, target)
      } else if (writeScrollTop(container, target)) {
        landingRef.current = { key: row.key, commits: 0 }
      }
    },
    [
      containerRef,
      glideTo,
      landingRef,
      pauseTailFollow,
      reducedMotionRef,
      targetOf,
      virtualizer,
      writeScrollTop,
    ],
  )
}
