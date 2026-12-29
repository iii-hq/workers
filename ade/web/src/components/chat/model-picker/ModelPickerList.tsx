/**
 * The picker's rows, drawn only where they are in sight: a harness can offer
 * thousands of models.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  type CSSProperties,
  type ReactNode,
  type RefObject,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { observeNonEmptyRect } from '@/components/chat/transcript-window'
import { cn } from '@/lib/utils'
import { ComboboxListVirtualized } from './ui/combobox'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

const MODEL_LIST_ESTIMATED_ITEM_SIZE = 32
const ROW_SEPARATOR = 2
/** The list's height before it is measured. */
const FIRST_HEIGHT = 480

export interface ModelPickerListHandle {
  scrollIndexIntoView: (index: number) => void
}

export function ModelPickerList({
  listRef,
  itemKeys,
  chosenIndex,
  startsAtChosen,
  className,
  renderItem,
}: {
  listRef: RefObject<ModelPickerListHandle | null>
  itemKeys: ReadonlyArray<string>
  /** Where the chat's own model stands, or -1. */
  chosenIndex: number
  /** In sight when the list opens. */
  startsAtChosen: boolean
  /** Room around the rows. */
  className?: string
  renderItem: (key: string, index: number) => ReactNode
}) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const [fade, setFade] = useState({ top: false, bottom: false })
  const updateFades = () => {
    const el = scrollRef.current
    if (!el) return
    const top = el.scrollTop > 0
    const bottom = el.scrollTop + el.clientHeight < el.scrollHeight - 1
    setFade((shown) =>
      shown.top === top && shown.bottom === bottom ? shown : { top, bottom },
    )
  }
  const virtualizer = useVirtualizer<HTMLElement, HTMLDivElement>({
    count: itemKeys.length,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => itemKeys[index] ?? index,
    estimateSize: () => MODEL_LIST_ESTIMATED_ITEM_SIZE,
    gap: ROW_SEPARATOR,
    // A list that is not laid out measures 0, and would draw every row.
    measureElement: (element) =>
      element.offsetHeight || MODEL_LIST_ESTIMATED_ITEM_SIZE,
    overscan: 12,
    initialRect: { width: 0, height: FIRST_HEIGHT },
    observeElementRect: observeNonEmptyRect,
    onChange: updateFades,
  })
  useImperativeHandle(listRef, () => ({
    scrollIndexIntoView: (index) =>
      virtualizer.scrollToIndex(index, { align: 'auto' }),
  }))
  // Rows that come or go without a scroll.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the rows are what it looks at
  useLayoutEffect(updateFades, [itemKeys.length])
  // Once, on opening: later it would take the list from under the pointer.
  const opensOn = useRef(startsAtChosen ? chosenIndex : -1)
  useLayoutEffect(() => {
    if (opensOn.current > 0)
      virtualizer.scrollToIndex(opensOn.current, { align: 'auto' })
  }, [virtualizer])
  // Before the next: it puts the rows of this render in their places.
  const height = virtualizer.getTotalSize()
  // For the picker's line, which can't see a row that is not drawn.
  const chosen = virtualizer.measurementsCache[chosenIndex]

  return (
    <div
      className={cn(
        'relative min-h-0 overflow-hidden',
        itemKeys.length > 0 ? 'flex-1' : 'h-0',
      )}
    >
      <ComboboxListVirtualized aria-label="Models">
        <div
          ref={scrollRef}
          onScroll={updateFades}
          data-model-picker-list
          data-line-list={
            chosen ? chosen.start + MODEL_LIST_ESTIMATED_ITEM_SIZE / 2 : ''
          }
          className={cn(
            'h-full overflow-x-hidden overflow-y-auto overscroll-y-contain max-sm:overscroll-y-auto [--fade-size:1.5rem]',
            className,
            fade.top &&
              fade.bottom &&
              '[mask-image:linear-gradient(to_bottom,transparent,black_var(--fade-size),black_calc(100%-var(--fade-size)),transparent)]',
            fade.top &&
              !fade.bottom &&
              '[mask-image:linear-gradient(to_bottom,transparent,black_var(--fade-size))]',
            !fade.top &&
              fade.bottom &&
              '[mask-image:linear-gradient(to_bottom,black_calc(100%-var(--fade-size)),transparent)]',
          )}
        >
          <div
            role="presentation"
            className="relative h-(--list-h) w-full"
            style={
              {
                '--list-h': `${height}px`,
              } as CSSProperties
            }
          >
            {virtualizer.getVirtualItems().map((item) => {
              const key = itemKeys[item.index]
              return key === undefined ? null : (
                <div
                  key={item.key}
                  ref={virtualizer.measureElement}
                  role="presentation"
                  data-index={item.index}
                  className="absolute inset-x-0 top-0 translate-y-(--row-y)"
                  style={{ '--row-y': `${item.start}px` } as CSSProperties}
                >
                  {renderItem(key, item.index)}
                </div>
              )
            })}
          </div>
        </div>
      </ComboboxListVirtualized>
    </div>
  )
}
