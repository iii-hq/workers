// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { defaultRangeExtractor, useVirtualizer } from '@tanstack/react-virtual'
import {
  type CSSProperties,
  Fragment,
  type ReactNode,
  type RefObject,
  useLayoutEffect,
  useRef,
} from 'react'
import { observeNonEmptyRect } from '../transcript-window'

/** Drawing every row only gets slow well past this; below it, plain rows cost
 *  less than a window over them. */
const MAX_PLAIN_ROWS = 50
/** The menus' greatest height, until the real one is measured. */
const MENU_HEIGHT = 352
/** The listbox's own `py-1`, above the first row. */
const LIST_PADDING = 4

interface MenuRowsProps {
  /** The listbox, which scrolls. */
  scroller: RefObject<HTMLElement | null>
  count: number
  rowHeight: number
  /** The highlighted row, -1 for none. */
  active: number
  keyOf: (index: number) => string
  /** One row, with the heading above it. `of` is for `aria-setsize`: a browser
   *  can't count rows that are not drawn. */
  children: (index: number, of?: number) => ReactNode
}

/** The rows of a composer menu, right in its listbox. */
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
  scroller,
  count,
  rowHeight,
  active,
  keyOf,
  children,
}: MenuRowsProps) {
  const list = useVirtualizer<HTMLElement, HTMLDivElement>({
    count,
    getScrollElement: () => scroller.current,
    // A list that grows past the limit stays where it was.
    initialOffset: () => scroller.current?.scrollTop ?? 0,
    scrollMargin: LIST_PADDING,
    scrollPaddingEnd: LIST_PADDING,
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
  const rows = list.getVirtualItems()
  // The menus bring the highlighted row into view themselves, but can't when it
  // was not drawn before: up from the first row, or a key after the wheel.
  const last = useRef({ active, drawn: new Set<number>() })
  useLayoutEffect(() => {
    if (active >= 0 && active !== last.current.active) {
      if (!last.current.drawn.has(active)) {
        list.scrollToIndex(active, { align: 'auto' })
      }
    }
    last.current = { active, drawn: new Set(rows.map(({ index }) => index)) }
  })
  return (
    <div
      role="presentation"
      className="relative h-(--menu-rows)"
      style={{ '--menu-rows': `${list.getTotalSize()}px` } as CSSProperties}
    >
      {rows.map(({ index, key, start }) => (
        <div
          key={key}
          role="presentation"
          data-index={index}
          // A heading makes a row taller.
          ref={list.measureElement}
          className="absolute inset-x-0 top-0 flow-root translate-y-(--menu-row)"
          style={{ '--menu-row': `${start - LIST_PADDING}px` } as CSSProperties}
        >
          {children(index, count)}
        </div>
      ))}
    </div>
  )
}
