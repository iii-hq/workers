/*
 * The line map beside the chat, T3 Code's `TimelineMinimap.tsx`.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import {
  type CSSProperties,
  type MouseEvent,
  type Ref,
  type SyntheticEvent,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import {
  TimelineMinimapNavigationButton,
  TimelineMinimapNavigationIcon,
} from './TimelineMinimapNavigation'
import { TimelineMinimapPreview } from './TimelineMinimapPreview'
import {
  resolveTimelineMinimapHeight,
  resolveTimelineMinimapIndexFromPointer,
  resolveTimelineMinimapMarkCount,
  resolveTimelineMinimapMarkIndex,
  resolveTimelineMinimapNavigationInteractive,
  resolveTimelineMinimapTopPercent,
  TIMELINE_MINIMAP_MIN_ITEMS,
} from './timeline-minimap-geometry'
import {
  holdTimelineMinimapItems,
  type TimelineMinimapItem,
  userMessagePreview,
} from './timeline-minimap-items'

export interface TimelineMinimapHandle {
  setCurrentIndex(index: number | null): void
  setAtEnd(atEnd: boolean): void
  /** As the arrows do: to the next (1) or previous (-1) turn, if there is one. */
  step(delta: 1 | -1): void
}

/** Where the map stands, measured on the pane. */
export interface TimelineMinimapPlace {
  readonly paneHeight: number
  /** From the scroller's content box, where the hit area hangs, to its edge. */
  readonly insetLeft: number
  readonly insetTop: number
  readonly hitStripLeft: number
  readonly hitStripWidth: number
  readonly hasPersistentGutter: boolean
}

// A release outside the window can skip `mouseup`, so the next button-free
// `mousemove` also counts.
function onMouseButtonsReleased(onRelease: () => void) {
  const check = (event: globalThis.MouseEvent) => {
    if (event.buttons !== 0) return
    window.removeEventListener('mouseup', check)
    window.removeEventListener('mousemove', check)
    onRelease()
  }
  window.addEventListener('mouseup', check)
  window.addEventListener('mousemove', check)
}

type MinimapControl = 'rail' | 'previous' | 'next'

/**
 * Drawn inside the scroller, before the messages: the invisible hit area
 * scrolls the chat under the wheel. Everything visible goes to `pane`.
 */
export function TimelineMinimap({
  ref,
  pane,
  place,
  items,
  stripMap,
  onStripsChange,
  onSelect,
}: {
  ref: Ref<TimelineMinimapHandle>
  pane: HTMLElement
  place: TimelineMinimapPlace
  items: ReadonlyArray<TimelineMinimapItem>
  /** Item id to its strip; written here, read by whoever lights the strips. */
  stripMap: Map<string, HTMLSpanElement>
  onStripsChange: () => void
  onSelect: (item: TimelineMinimapItem) => void
}) {
  const [activeIndex, setActiveIndex] = useState<number | null>(null)
  // Owned here, not by the list, so scroll and streaming draw only the minimap.
  const [currentIndex, setCurrentIndex] = useState<number | null>(null)
  const [atEnd, setAtEnd] = useState(false)

  const pressedOnStripRef = useRef(false)
  // A finger does not hover, but the browser sends mouse events after a tap,
  // and no leave: the preview would stay. Until a real mouse moves, they are ignored.
  const touchedRef = useRef(false)
  const [passThrough, setPassThrough] = useState(false)
  // The painted layer is not a descendant of the hit targets, so CSS :hover and :focus can't reach it.
  const [hoveredControl, setHoveredControl] = useState<MinimapControl | null>(
    null,
  )
  const [focus, setFocus] = useState<{
    control: MinimapControl
    visible: boolean
  } | null>(null)
  const trackControl = (control: MinimapControl) => {
    const updateFocus = (event: SyntheticEvent<HTMLElement>) =>
      setFocus({
        control,
        visible: event.currentTarget.matches(
          ':focus-visible, :has(:focus-visible)',
        ),
      })
    return {
      onMouseEnter: () => {
        if (!touchedRef.current) setHoveredControl(control)
      },
      onMouseLeave: () => setHoveredControl(null),
      onFocus: updateFocus,
      // A key press makes a mouse-focused control :focus-visible without another focus event.
      onKeyDown: updateFocus,
      onBlur: () => setFocus(null),
    }
  }

  // An older page adds lines on top and moves all others. While the reader is
  // on the map it keeps the lines it had; the new ones come when they leave.
  const [held, setHeld] = useState<{ first: string; last: string } | null>(null)
  const holds =
    items.length > 0 && (hoveredControl !== null || activeIndex !== null)
  if (holds !== (held !== null)) {
    setHeld(
      holds ? { first: items[0].id, last: items[items.length - 1].id } : null,
    )
  }
  const shown = holdTimelineMinimapItems(items, held)

  const resolvedActiveIndex =
    activeIndex !== null && activeIndex < shown.length ? activeIndex : null
  const activeItem =
    resolvedActiveIndex === null ? null : shown[resolvedActiveIndex]
  const activeText = activeItem && userMessagePreview(activeItem.userText)
  const navigationInteractive =
    resolveTimelineMinimapNavigationInteractive(place.hitStripWidth) &&
    !passThrough
  // The arrows walk every loaded turn, also those the held lines leave out.
  const resolvedCurrentIndex =
    currentIndex !== null && currentIndex < items.length ? currentIndex : null
  const previousItem =
    resolvedCurrentIndex === null
      ? null
      : (items[resolvedCurrentIndex - 1] ?? null)
  const nextItem =
    resolvedCurrentIndex === null || atEnd
      ? null
      : (items[resolvedCurrentIndex + 1] ?? null)
  const currentItem =
    resolvedCurrentIndex === null ? null : items[resolvedCurrentIndex]
  const shownCurrentIndex = Math.max(
    0,
    shown.findIndex((item) => item.id === currentItem?.id),
  )
  // A focused button that becomes disabled loses focus without a blur event.
  if (
    (focus?.control === 'previous' && previousItem === null) ||
    (focus?.control === 'next' && nextItem === null)
  ) {
    setFocus(null)
  }
  useImperativeHandle(ref, () => ({
    setCurrentIndex,
    setAtEnd,
    step: (delta) => {
      const item = delta === 1 ? nextItem : previousItem
      if (item) onSelect(item)
    },
  }))

  // A rail too short for every item groups neighbours onto one strip; the pointer and
  // keyboard still resolve single items.
  const railHeight = resolveTimelineMinimapHeight(
    shown.length,
    place.paneHeight,
  )
  const markCount = resolveTimelineMinimapMarkCount(shown.length, railHeight)
  const marks: TimelineMinimapItem[][] = Array.from(
    { length: markCount },
    () => [],
  )
  for (const [index, item] of shown.entries()) {
    marks[
      resolveTimelineMinimapMarkIndex(index, shown.length, markCount)
    ]?.push(item)
  }
  const activeMarkIndex =
    resolvedActiveIndex === null
      ? null
      : resolveTimelineMinimapMarkIndex(
          resolvedActiveIndex,
          shown.length,
          markCount,
        )
  // New strips start unlit.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the lines drawn are the trigger.
  useLayoutEffect(onStripsChange, [onStripsChange, shown, markCount])

  const resolveActiveIndexFromPointer = (event: MouseEvent<HTMLElement>) => {
    const rect = event.currentTarget.getBoundingClientRect()
    return resolveTimelineMinimapIndexFromPointer({
      itemCount: shown.length,
      railTop: rect.top,
      railHeight: rect.height,
      pointerY: event.clientY,
    })
  }

  const moveActiveIndex = (delta: number) => {
    setActiveIndex((current) => {
      const base = current ?? shownCurrentIndex
      return Math.max(0, Math.min(shown.length - 1, base + delta))
    })
  }

  if (items.length < TIMELINE_MINIMAP_MIN_ITEMS) {
    return null
  }

  const railControl = trackControl('rail')
  const lengths = {
    '--minimap-inset-left': `${-place.insetLeft}px`,
    '--minimap-inset-top': `${-place.insetTop}px`,
    '--minimap-pane': `${place.paneHeight}px`,
    '--minimap-rail': `${railHeight}px`,
    '--minimap-strip-left': `${place.hitStripLeft}px`,
    '--minimap-strip-width': `${place.hitStripWidth}px`,
  } as CSSProperties
  return (
    <>
      <div
        className="pointer-events-none sticky top-0 z-10 h-0"
        style={lengths}
        data-minimap-anchor=""
      >
        <div
          className={cn(
            'absolute top-(--minimap-inset-top) left-(--minimap-inset-left) h-(--minimap-pane) w-18 select-none',
            !place.hasPersistentGutter && 'hidden pointer-fine:block',
          )}
          data-testid="timeline-minimap"
          data-persistent-gutter={place.hasPersistentGutter}
        >
          {/* biome-ignore lint/a11y/noStaticElementInteractions: it only tells a text selection crossing the rail from a press on it. */}
          <div
            className={cn(
              'absolute top-1/2 left-(--minimap-strip-left) h-(--minimap-rail) w-(--minimap-strip-width) -translate-y-1/2',
              place.hitStripWidth > 0 && !passThrough
                ? 'pointer-events-auto'
                : 'pointer-events-none',
            )}
            onTouchStart={() => {
              touchedRef.current = true
            }}
            onPointerMove={({ pointerType, movementX, movementY }) => {
              if (pointerType === 'mouse' && (movementX || movementY))
                touchedRef.current = false
            }}
            onMouseDown={() => {
              if (pressedOnStripRef.current) return
              pressedOnStripRef.current = true
              onMouseButtonsReleased(() => {
                pressedOnStripRef.current = false
              })
            }}
            onMouseMove={(event) => {
              if (
                event.buttons === 0 ||
                pressedOnStripRef.current ||
                passThrough
              )
                return
              setPassThrough(true)
              onMouseButtonsReleased(() => setPassThrough(false))
            }}
          >
            <TimelineMinimapNavigationButton
              direction="previous"
              disabled={previousItem === null}
              controlProps={trackControl('previous')}
              interactive={navigationInteractive}
              onClick={() => {
                if (previousItem) onSelect(previousItem)
              }}
            />
            <Pressable
              aria-label={`Jump to message: ${activeText ?? 'User message'}`}
              className="absolute inset-y-0 left-0 w-full cursor-pointer before:absolute before:inset-x-0 before:-inset-y-1 focus-visible:ring-0"
              onBlur={() => {
                railControl.onBlur()
                setActiveIndex(null)
              }}
              onClick={(event) => {
                const withoutPointer = event.detail === 0
                const nextIndex = withoutPointer
                  ? (resolvedActiveIndex ?? shownCurrentIndex)
                  : resolveActiveIndexFromPointer(event)
                const selectedItem =
                  nextIndex === null ? null : (shown[nextIndex] ?? null)
                if (selectedItem) onSelect(selectedItem)
                if (!withoutPointer) event.currentTarget.blur()
              }}
              onFocus={(event) => {
                railControl.onFocus(event)
                setActiveIndex((current) => current ?? shownCurrentIndex)
              }}
              // Capture so Escape dismisses the preview before the pane's own listeners.
              onKeyDownCapture={(event) => {
                if (
                  event.key !== 'Escape' ||
                  activeItem === null ||
                  event.defaultPrevented
                )
                  return
                if (
                  event.altKey ||
                  event.ctrlKey ||
                  event.metaKey ||
                  event.shiftKey
                )
                  return
                event.preventDefault()
                event.stopPropagation()
                setActiveIndex(null)
              }}
              onKeyDown={(event) => {
                if (event.key === 'ArrowDown') {
                  event.preventDefault()
                  moveActiveIndex(1)
                } else if (event.key === 'ArrowUp') {
                  event.preventDefault()
                  moveActiveIndex(-1)
                } else if (event.key === 'Home') {
                  event.preventDefault()
                  setActiveIndex(0)
                } else if (event.key === 'End') {
                  event.preventDefault()
                  setActiveIndex(shown.length - 1)
                }
              }}
              onMouseEnter={railControl.onMouseEnter}
              onMouseLeave={() => {
                railControl.onMouseLeave()
                setActiveIndex(null)
              }}
              onMouseMove={(event) => {
                if (touchedRef.current) return
                if (event.buttons !== 0 && !pressedOnStripRef.current) return
                setActiveIndex(resolveActiveIndexFromPointer(event))
              }}
              onMouseDown={(event) => event.preventDefault()}
            />
            <TimelineMinimapNavigationButton
              direction="next"
              disabled={nextItem === null}
              controlProps={trackControl('next')}
              interactive={navigationInteractive}
              onClick={() => {
                if (nextItem) onSelect(nextItem)
              }}
            />
          </div>
        </div>
      </div>
      {/* Everything visible is painted outside the scroller, or macOS scroll bounce drags it with the messages. */}
      {createPortal(
        <div
          className={cn(
            'pointer-events-none absolute inset-0 z-10 select-none',
            !place.hasPersistentGutter &&
              'hidden transition-opacity duration-150 motion-reduce:transition-none pointer-fine:block',
            !place.hasPersistentGutter &&
              hoveredControl === null &&
              focus === null &&
              'opacity-0',
          )}
          style={lengths}
          data-minimap-painted=""
        >
          <div className="absolute top-1/2 right-0 left-(--minimap-strip-left) h-(--minimap-rail) -translate-y-1/2">
            {focus?.control === 'rail' && focus.visible ? (
              <span className="absolute inset-y-0 left-0 w-(--minimap-strip-width) ring-2 ring-ring/70 ring-inset" />
            ) : null}
            {(['previous', 'next'] as const).map((direction) => (
              <TimelineMinimapNavigationIcon
                key={direction}
                direction={direction}
                disabled={
                  (direction === 'previous' ? previousItem : nextItem) === null
                }
                hovered={hoveredControl === direction}
                focused={focus?.control === direction}
                focusVisible={focus?.control === direction && focus.visible}
              />
            ))}
            {marks.map((markItems, index) => {
              const activeDistance =
                activeMarkIndex === null
                  ? null
                  : Math.abs(index - activeMarkIndex)
              return (
                // Compositor-friendly on purpose: in-view state and the hover
                // fisheye animate constantly (every scroll tick and streaming
                // update flips a band of strips), so the strip animates only
                // transform and opacity.
                <span
                  aria-hidden="true"
                  className={cn(
                    'absolute top-(--minimap-mark-top) left-0 h-0.5 w-6 origin-left -translate-y-1/2 rounded-full transition-transform duration-150 after:absolute after:inset-0 after:rounded-full after:bg-foreground/55 after:opacity-0 after:transition-opacity after:duration-150 data-[in-view=true]:after:opacity-100 motion-reduce:transition-none motion-reduce:after:transition-none',
                    activeDistance === 0
                      ? 'bg-muted-foreground/60'
                      : 'bg-muted-foreground/25',
                    activeDistance === 0
                      ? 'scale-x-100'
                      : activeDistance === 1
                        ? 'scale-x-67'
                        : activeDistance === 2
                          ? 'scale-x-42'
                          : 'scale-x-33',
                  )}
                  data-in-view="false"
                  data-minimap-strip=""
                  key={markItems[0]?.id ?? index}
                  ref={(node) => {
                    if (!node) return
                    for (const item of markItems) stripMap.set(item.id, node)
                    return () => {
                      for (const item of markItems) {
                        if (stripMap.get(item.id) === node)
                          stripMap.delete(item.id)
                      }
                    }
                  }}
                  style={
                    {
                      '--minimap-mark-top': `${resolveTimelineMinimapTopPercent(index, markCount)}%`,
                    } as CSSProperties
                  }
                />
              )
            })}
            {activeItem && resolvedActiveIndex !== null ? (
              <TimelineMinimapPreview
                rowIndex={activeItem.rowIndex}
                userText={activeText}
                topPercent={resolveTimelineMinimapTopPercent(
                  resolvedActiveIndex,
                  shown.length,
                )}
              />
            ) : null}
          </div>
        </div>,
        pane,
      )}
    </>
  )
}
