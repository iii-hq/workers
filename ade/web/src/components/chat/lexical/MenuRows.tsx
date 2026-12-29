// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { defaultRangeExtractor, useVirtualizer } from '@tanstack/react-virtual'
import { Fragment, type ReactNode, useLayoutEffect, useRef } from 'react'
import { observeNonEmptyRect } from '../transcript-window'

/** Drawing every row only gets slow well past this; below it, plain rows cost
 *  less than a window over them. */
const MAX_PLAIN_ROWS = 50
/** The menus' greatest height, until the real one is measured. */
const MENU_HEIGHT = 352

interface MenuRowsProps {
  count: number
  rowHeight: number
  /** The highlighted row, -1 for none. */
  active: number
  keyOf: (index: number) => string
  /** One row, with the heading above it. `of` is for `aria-setsize`: a browser
   *  can't count rows that are not drawn. */
  children: (index: number, of?: number) => ReactNode
}

/** The rows of a composer menu, right in the box that scrolls. */
export function MenuRows(props: MenuRowsProps) {
  const { count, keyOf, children } = props
  if (count > MAX_PLAIN_ROWS) return <LongRows {...props} />
  return Array.from({ length: count }, (_, index) => (
    <Fragment key={keyOf(index)}>{children(index)}</Fragment>
  ))
}

/**
 * Of hundreds of rows those near the view, and the highlighted one wherever it
 * is: the editor names it to a screen reader.
 */
function LongRows({
  count,
  rowHeight,
  active,
  keyOf,
  children,
}: MenuRowsProps) {
  const ref = useRef<HTMLDivElement>(null)
  const list = useVirtualizer<HTMLElement, HTMLDivElement>({
    count,
    getScrollElement: () => ref.current?.parentElement ?? null,
    estimateSize: () => rowHeight,
    getItemKey: keyOf,
    initialRect: { width: 0, height: MENU_HEIGHT },
    observeElementRect: observeNonEmptyRect,
    // Neither a hidden menu nor a test measures anything.
    measureElement: (row, entry) =>
      entry?.borderBoxSize?.[0]?.blockSize || row.offsetHeight || rowHeight,
    overscan: 6,
    rangeExtractor: (range) => {
      const near = defaultRangeExtractor(range)
      return active < 0 || active >= count || near.includes(active)
        ? near
        : [...near, active].sort((a, b) => a - b)
    },
  })
  // A key can move to a row far away, which was not drawn until now.
  useLayoutEffect(() => {
    if (active >= 0) list.scrollToIndex(active, { align: 'auto' })
  }, [active, list])
  return (
    <div
      ref={ref}
      role="presentation"
      className="relative"
      style={{ height: list.getTotalSize() }}
    >
      {list.getVirtualItems().map(({ index, key, start }) => (
        <div
          key={key}
          role="presentation"
          data-index={index}
          // A heading makes a row taller.
          ref={list.measureElement}
          className="absolute inset-x-0 top-0 flow-root"
          style={{ transform: `translateY(${start}px)` }}
        >
          {children(index, count)}
        </div>
      ))}
    </div>
  )
}
