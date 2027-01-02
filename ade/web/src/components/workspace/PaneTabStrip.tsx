import { type LucideIcon, X } from '@iii-workers/icons'
import {
  type CSSProperties,
  type DragEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { PaneTabMenu } from '@/components/workspace/PaneTabMenu'
import { TAB_LABEL, tabIndexForKey } from '@/components/workspace/TabStrip'
import { DESKTOP_POINTER_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { PaneTabTarget } from '@/lib/pane-tab-drop'
import { cn } from '@/lib/utils'

/** One tab as the strip draws it. */
export interface PaneTabView {
  id: string
  label: string
  icon: LucideIcon
  moves?: { label: string; target: PaneTabTarget }[]
}

export interface PaneTabControls {
  onDragStart?: (id: string, event: DragEvent<HTMLElement>) => void
  onDragEnd?: () => void
  onTransfer?: (id: string, target: PaneTabTarget) => void
  gap?: number
}

interface PaneTabStripProps extends PaneTabControls {
  tabs: readonly PaneTabView[]
  activeId: string
  onActivate: (id: string) => void
  onClose: (id: string) => void
  /** Move the tab at `from` to `to` (indexes into `tabs`). */
  onMove: (from: number, to: number) => void
}

/** How wide the strip's edge fades are when tabs scroll past them. */
const EDGE_FADE = '1.5rem'

function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia?.('(prefers-reduced-motion: reduce)').matches === true
  )
}

/**
 * The tabs a workspace pane keeps open, the way a browser or an editor
 * shows them: the one on show joins the page below it, the others sit
 * quietly beside it.
 *
 * Click or the arrow keys switch (Home and End reach the ends); the close,
 * a middle click, or Delete closes. Dragging uses the pane's native drag.
 * Reordering also works with
 * Mod+Shift+Left and Mod+Shift+Right. Tabs shrink toward a floor that keeps
 * the glyph and the close; past it the strip scrolls sideways, with fades
 * at the edges it can scroll toward, and the tab on show is kept in view.
 */
export function PaneTabStrip({
  tabs,
  activeId,
  onActivate,
  onClose,
  onMove,
  onDragStart,
  onDragEnd,
  onTransfer,
  gap,
}: PaneTabStripProps) {
  const stripRef = useRef<HTMLDivElement>(null)
  const [edges, setEdges] = useState({ start: false, end: false })
  const pointer = useMediaQuery(DESKTOP_POINTER_QUERY)
  const blockDrag = useRef(false)
  // A keyboard switch or close moves focus to the tab that ends up on show.
  const focusActiveRef = useRef(false)

  const activeIdRef = useRef(activeId)
  activeIdRef.current = activeId
  /** Scroll the tab on show into view; returns it. */
  const reveal = useCallback((smooth: boolean) => {
    const strip = stripRef.current
    const el = strip?.querySelector<HTMLElement>(
      `[data-pane-tab-id="${CSS.escape(activeIdRef.current)}"]`,
    )
    if (!strip || !el || strip.clientWidth === 0) return el ?? null
    const left = el.offsetLeft
    const right = left + el.offsetWidth
    const target =
      left < strip.scrollLeft
        ? left
        : right > strip.scrollLeft + strip.clientWidth
          ? right - strip.clientWidth
          : null
    if (target !== null) {
      strip.scrollTo({
        left: target,
        behavior: smooth && !prefersReducedMotion() ? 'smooth' : 'auto',
      })
    }
    return el
  }, [])

  const measure = useCallback(() => {
    const strip = stripRef.current
    if (!strip) return
    const max = strip.scrollWidth - strip.clientWidth
    const start = max > 1 && strip.scrollLeft > 1
    const end = max > 1 && strip.scrollLeft < max - 1
    setEdges((current) =>
      current.start === start && current.end === end ? current : { start, end },
    )
  }, [])

  useLayoutEffect(() => {
    const strip = stripRef.current
    if (!strip) return
    measure()
    // A strip laid out late (a pane a phone was not showing) or resized
    // keeps the tab on show in view.
    let width = strip.clientWidth
    const observer =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            if (strip.clientWidth !== width) {
              width = strip.clientWidth
              reveal(false)
            }
            measure()
          })
    observer?.observe(strip)
    strip.addEventListener('scroll', measure, { passive: true })
    // A mouse wheel scrolls the strip sideways, as a browser's does.
    const onWheel = (event: WheelEvent) => {
      if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return
      if (strip.scrollWidth <= strip.clientWidth) return
      event.preventDefault()
      strip.scrollLeft += event.deltaY
    }
    strip.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      observer?.disconnect()
      strip.removeEventListener('scroll', measure)
      strip.removeEventListener('wheel', onWheel)
    }
  }, [measure, reveal])

  // The tab on show stays in view, whatever brought it up.
  const order = tabs.map((tab) => tab.id).join('\n')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the order is the trigger, not a value read here.
  useLayoutEffect(() => {
    const el = reveal(true)
    if (el && focusActiveRef.current) {
      focusActiveRef.current = false
      el.focus()
    }
    measure()
  }, [activeId, order, measure, reveal])

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if ((event.target as HTMLElement).getAttribute('role') !== 'tab') return
    const id = (event.target as HTMLElement).closest<HTMLElement>(
      '[data-pane-tab-id]',
    )?.dataset.paneTabId
    const index = tabs.findIndex((tab) => tab.id === id)
    if (!id || index < 0) return
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault()
      focusActiveRef.current = true
      onClose(id)
      return
    }
    const mod = event.metaKey || event.ctrlKey
    if (
      mod &&
      event.shiftKey &&
      (event.key === 'ArrowLeft' || event.key === 'ArrowRight')
    ) {
      event.preventDefault()
      const to = index + (event.key === 'ArrowLeft' ? -1 : 1)
      if (to < 0 || to >= tabs.length) return
      focusActiveRef.current = true
      onMove(index, to)
      return
    }
    const next = tabIndexForKey(event.key, index, tabs.length)
    if (next === null || mod) return
    event.preventDefault()
    focusActiveRef.current = true
    onActivate(tabs[next].id)
  }

  const fade = `linear-gradient(to right, ${
    edges.start ? `transparent, black ${EDGE_FADE}` : 'black, black'
  }, ${edges.end ? `black calc(100% - ${EDGE_FADE}), transparent` : 'black, black'})`

  return (
    <div
      ref={stripRef}
      role="tablist"
      aria-label="Panel tabs"
      aria-orientation="horizontal"
      data-pane-tab-strip=""
      data-overflow-start={edges.start || undefined}
      data-overflow-end={edges.end || undefined}
      onKeyDown={onKeyDown}
      style={{ '--pane-tab-fade': fade } as CSSProperties}
      className="flex h-control-lg shrink-0 items-stretch overflow-x-auto overflow-y-hidden overscroll-x-contain border-b border-edge bg-sidebar [scrollbar-width:none] [mask-image:var(--pane-tab-fade)] pointer-coarse:h-control-touch [&::-webkit-scrollbar]:hidden"
    >
      {tabs.map((tab, index) => {
        const active = tab.id === activeId
        const menu = tabs.length > 1
        const openMenu = (el: HTMLElement) =>
          el.querySelector<HTMLButtonElement>('[data-tab-menu]')?.click()
        const after = gap === tabs.length && index === tabs.length - 1
        const Icon = tab.icon
        return (
          <div
            key={tab.id}
            role="tab"
            data-pane-tab-id={tab.id}
            aria-selected={active}
            tabIndex={active ? 0 : -1}
            title={tab.label}
            draggable={pointer && !!onDragStart}
            onDragStart={(event) => {
              if (!pointer || !onDragStart || blockDrag.current) {
                event.preventDefault()
                return
              }
              onDragStart(tab.id, event)
            }}
            onDragEnd={onDragEnd}
            onClick={(event) => {
              if (
                !(event.target as Element).closest('button, [role="menuitem"]')
              )
                onActivate(tab.id)
            }}
            onContextMenu={(event) => {
              if (!menu) return
              event.preventDefault()
              openMenu(event.currentTarget)
            }}
            onKeyDown={(event) => {
              if (event.target !== event.currentTarget) return
              if (
                menu &&
                (event.key === 'ContextMenu' ||
                  (event.shiftKey && event.key === 'F10'))
              ) {
                event.preventDefault()
                openMenu(event.currentTarget)
                return
              }
              if (event.key !== 'Enter' && event.key !== ' ') return
              event.preventDefault()
              onActivate(tab.id)
            }}
            onAuxClick={(event) => {
              if (event.button !== 1) return
              event.preventDefault()
              onClose(tab.id)
            }}
            onPointerDown={(event) => {
              if (event.button === 1) event.preventDefault()
              blockDrag.current =
                event.pointerType === 'touch' ||
                !!(event.target as Element).closest('button')
            }}
            className={cn(
              'group/pane-tab relative flex w-44 min-w-28 shrink cursor-pointer select-none items-center gap-2 border-r border-edge pr-1 pl-3 font-inter text-body whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset',
              active
                ? // The tab on show is the page's own surface, so it opens
                  // into it: no foot line under it.
                  'z-10 -mb-px bg-panel text-ink'
                : 'text-ink-faint hover:bg-surface-hover hover:text-ink',
              pointer && onDragStart && 'cursor-grab active:cursor-grabbing',
            )}
          >
            {gap === index || after ? (
              <span
                aria-hidden
                data-tab-insertion=""
                className={cn(
                  'pointer-events-none absolute inset-y-0 z-20 w-0.5 bg-ring',
                  after ? 'right-0' : 'left-0',
                )}
              />
            ) : null}
            <Icon
              aria-hidden
              className={cn(
                'size-4 shrink-0',
                active ? 'text-ink-faint' : 'text-ink-ghost',
              )}
            />
            <span className={TAB_LABEL}>{tab.label}</span>
            {/* The close shows on the tab on show, and on a pointer over
                (or focus in) any other; a finger always sees it. */}
            <span
              className={cn(
                'flex shrink-0',
                !active &&
                  'opacity-0 group-hover/pane-tab:opacity-100 group-focus-within/pane-tab:opacity-100 pointer-coarse:opacity-100',
              )}
            >
              {menu ? (
                <PaneTabMenu
                  tab={tab}
                  active={active}
                  index={index}
                  count={tabs.length}
                  onMove={onMove}
                  onTransfer={onTransfer}
                />
              ) : null}
              <IconButton
                label={`Close ${tab.label}`}
                tooltip={false}
                size="xs"
                tabIndex={-1}
                onClick={(event) => {
                  event.stopPropagation()
                  onClose(tab.id)
                }}
              >
                <X aria-hidden className="size-4" />
              </IconButton>
            </span>
          </div>
        )
      })}
    </div>
  )
}
