import {
  AppWindow,
  Check,
  ChevronDown,
  type LucideIcon,
  Plus,
  X,
} from '@iii-workers/icons'
import {
  Fragment,
  type KeyboardEvent as ReactKeyboardEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { Button } from '@/components/shadcn/button'
import { Kbd } from '@/components/shadcn/kbd'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { NeedsCount } from '@/components/workspace/NeedsCount'
import { shortcutChord } from '@/lib/keybindings/chord'
import { cn } from '@/lib/utils'
import {
  CHAT_SCREEN,
  isChatScreen,
  tabLabel,
  tabNeeds,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

interface TabStripProps {
  tabs: WorkspaceTab[]
  activeTabId: string
  /** ext page id -> title, for tab labels. */
  extPageTitles: ReadonlyMap<string, string>
  /**
   * screen -> glyph, for the favicon-style mark a tab wears: its first
   * attached screen's icon, the chat mark for any chat session, a window
   * glyph while nothing is attached yet.
   */
  screenIcons?: ReadonlyMap<string, LucideIcon>
  /** Page id -> how many things on it need the person. */
  pageNeeds?: ReadonlyMap<string, number>
  onActivate: (id: string) => void
  onClose: (id: string) => void
  /** Create an EMPTY single-column tab (panes grow via the edge zones). */
  onCreate: () => void
  /** The configured tab limit is reached: the `+` disables and says why. */
  createDisabled?: boolean
  /** Hover title for the disabled `+` (defaults to the limit-reached copy). */
  createDisabledTitle?: string
  onRename: (id: string, name: string) => void
  /** Move the tab at `from` to position `to` (indexes into `tabs`). */
  onReorder: (from: number, to: number) => void
}

/** Touch: hold a tab still this long to pick it up for reordering (a
 mouse/pen drag starts on movement alone — see the slop check). */
const TOUCH_PICKUP_MS = 500
/**
 * Pointer travel that decides the press: with a mouse/pen it BEGINS the
 * reorder drag; on touch it cancels the pickup so the strip can scroll.
 */
const PRESS_SLOP_PX = 6

/** A press that may become a reorder drag once the timer fires. */
interface PendingPress {
  timer: number
  pointerId: number
  pointerType: string
  x: number
  y: number
  index: number
  el: HTMLElement
}

/** Mirror of the `drag` render state, mutable for pointer handlers. */
interface ActiveDrag {
  from: number
  to: number
  dx: number
  startX: number
  pointerId: number
  el: HTMLElement
}

interface Overflow {
  overflowing: boolean
  start: boolean
  end: boolean
}

const NO_NEEDS: ReadonlyMap<string, number> = new Map()

const NO_OVERFLOW: Overflow = { overflowing: false, start: false, end: false }

/** The glyph a tab wears, from its first attached screen. */
function tabIcon(
  tab: WorkspaceTab,
  screenIcons: ReadonlyMap<string, LucideIcon> | undefined,
): LucideIcon {
  const first = tab.screens.find((screen) => screen !== null)
  if (!first) return AppWindow
  const key = isChatScreen(first) ? CHAT_SCREEN : first
  return screenIcons?.get(key) ?? AppWindow
}

/**
 * The active tab's two flares — the browser-tab silhouette: a square of the
 * canvas colour just outside each bottom corner, with a quarter circle cut
 * out of its far top corner, so the tab appears to curve down into the
 * canvas below the bar.
 */
/**
 * An inactive tab's hover: not the tab silhouette (that is the active tab's
 * shape) but a pill inset a few pixels on every side, drawn behind the
 * label, so the wash floats inside the tab rather than butting against the
 * bar's bottom edge.
 */
const INACTIVE_WASH =
  'after:pointer-events-none after:absolute after:inset-x-0.5 after:inset-y-1 after:-z-10 after:rounded-lg after:transition-colors after:duration-(--motion-duration-control)'

/**
 * A label that fades out at the tab's edge when the tab is too narrow for
 * it, the way a browser's does — never an ellipsis. The fade covers only
 * the label's own trailing padding: a label with room to spare ends before
 * it and shows whole, while a squeezed label overflows into the padding
 * (overflow clips at the padding edge) and fades there. The negative
 * margin folds that padding into the gap before the close.
 */
export const TAB_LABEL =
  '-mr-2 min-w-0 flex-1 overflow-hidden whitespace-nowrap pr-3 [mask-image:linear-gradient(to_right,black,black_calc(100%-0.75rem),transparent)]'

/**
 * The active tab: the chrome's own fill (the sidebar tone), flared at its feet, so it runs straight down into the
 * chat list beneath it as one sheet. The header draws a divider along its
 * foot (an inset shadow, so this tab paints over it); the tab breaks that
 * line and carries it up its sides and round its flares as a 1px hairline
 * (`--tab-edge`). The flares stroke a full pixel (radius 11 to 12) so the
 * curve matches the sides' weight instead of thinning to half.
 */
const TAB_ACTIVE = [
  'z-10 shrink-0 text-foreground',
  '[--tab-fill:var(--sidebar)] bg-(--tab-fill)',
  // Opaque (the header's own edge): the dark theme's translucent border
  // doubled where a flare met the header's foot line, a brighter seam.
  '[--tab-edge:var(--chrome-edge,var(--border))]',
  'shadow-[inset_1px_1px_0_var(--tab-edge),inset_-1px_0_0_var(--tab-edge)]',
  'before:pointer-events-none before:absolute before:bottom-0 before:-left-2.75 before:h-3 before:w-3 before:bg-[radial-gradient(circle_at_0_0,transparent_10.5px,var(--tab-edge)_11px,var(--tab-edge)_11.75px,var(--tab-fill)_12.25px)]',
  'after:pointer-events-none after:absolute after:bottom-0 after:-right-2.75 after:h-3 after:w-3 after:bg-[radial-gradient(circle_at_100%_0,transparent_10.5px,var(--tab-edge)_11px,var(--tab-edge)_11.75px,var(--tab-fill)_12.25px)]',
].join(' ')

/** Where the next focused/activated tab lands for a tablist key. */
export function tabIndexForKey(
  key: string,
  current: number,
  count: number,
): number | null {
  if (count === 0) return null
  switch (key) {
    case 'ArrowRight':
      return (current + 1) % count
    case 'ArrowLeft':
      return (current - 1 + count) % count
    case 'Home':
      return 0
    case 'End':
      return count - 1
    default:
      return null
  }
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  )
}

/**
 * The header's workspace tab strip: one pill per saved tab (active carries
 * the selection tint), a close affordance while more than one tab exists,
 * and a `+` button that creates an empty single-column tab (screens attach
 * from the empty pane; splits grow via the workspace edge zones).
 *
 * Tabs share the strip the way a browser's do — each shrinks from its
 * natural width toward a floor that keeps the glyph and the close, and a
 * label that no longer fits fades out at the edge rather than being cut —
 * so the strip never scrolls at the configured limit. Past that floor it
 * clips, with edge fades and an "All workspaces" menu; arrow keys,
 * Home, End and Delete work inside the strip; middle click closes.
 * Double-click (or the right-click menu) renames — Enter or clicking away
 * commits, Escape cancels.
 *
 * Dragging a tab reorders it: a mouse/pen picks it up as soon as the
 * press moves, touch picks it up after a short hold (so the strip can
 * still scroll). The tab follows the pointer, neighbours slide out of the
 * way, and releasing commits the new order through `onReorder` (Escape
 * drops it in place). Layout is only reordered on commit, so the rects
 * captured at pickup stay valid for the whole drag.
 */
export function TabStrip({
  tabs,
  activeTabId,
  extPageTitles,
  pageNeeds = NO_NEEDS,
  screenIcons,
  onActivate,
  onClose,
  onCreate,
  createDisabled = false,
  createDisabledTitle,
  onRename,
  onReorder,
}: TabStripProps) {
  const [renamingId, setRenamingId] = useState<string | null>(null)
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(
    null,
  )
  const [drag, setDrag] = useState<{
    from: number
    to: number
    dx: number
  } | null>(null)
  const [overflow, setOverflow] = useState<Overflow>(NO_OVERFLOW)
  const stripRef = useRef<HTMLDivElement>(null)
  const pressRef = useRef<PendingPress | null>(null)
  const dragRef = useRef<ActiveDrag | null>(null)
  /** Tab rects (and the flex gap) captured when a drag begins. */
  const geomRef = useRef<{ rects: DOMRect[]; gap: number }>({
    rects: [],
    gap: 0,
  })
  const suppressClickRef = useRef(false)
  const focusActiveRef = useRef(false)
  const pendingCloseRef = useRef<string | null>(null)

  const measureOverflow = useCallback(() => {
    const strip = stripRef.current
    if (!strip) return
    const max = strip.scrollWidth - strip.clientWidth
    const overflowing = max > 1
    const next: Overflow = {
      overflowing,
      start: overflowing && strip.scrollLeft > 1,
      end: overflowing && strip.scrollLeft < max - 1,
    }
    setOverflow((current) =>
      current.overflowing === next.overflowing &&
      current.start === next.start &&
      current.end === next.end
        ? current
        : next,
    )
  }, [])

  useLayoutEffect(() => {
    const strip = stripRef.current
    if (!strip) return
    measureOverflow()
    const observer =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(measureOverflow)
    observer?.observe(strip)
    strip.addEventListener('scroll', measureOverflow, { passive: true })
    return () => {
      observer?.disconnect()
      strip.removeEventListener('scroll', measureOverflow)
    }
  }, [measureOverflow])

  // The active tab stays in view whatever selected it; labels remeasure
  // overflow when a rename or a page title changes a tab's width.
  const labels = tabs
    .map((tab) => `${tabLabel(tab, extPageTitles)} ${tabNeeds(tab, pageNeeds)}`)
    .join('\n')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the labels are the trigger, not a value read here.
  useLayoutEffect(() => {
    const pending = pendingCloseRef.current
    if (pending !== null) {
      pendingCloseRef.current = null
      if (!tabs.some((tab) => tab.id === pending)) focusActiveRef.current = true
    }
    const strip = stripRef.current
    if (!strip || tabs.length === 0) return
    const el = strip.querySelector<HTMLElement>(
      `[data-tab-id="${CSS.escape(activeTabId)}"]`,
    )
    if (!el) return
    const left = el.offsetLeft
    const right = left + el.offsetWidth
    const viewStart = strip.scrollLeft
    const viewEnd = viewStart + strip.clientWidth
    const target =
      left < viewStart
        ? left
        : right > viewEnd
          ? right - strip.clientWidth
          : null
    if (target !== null) {
      strip.scrollTo({
        left: target,
        behavior: prefersReducedMotion() ? 'auto' : 'smooth',
      })
    }
    if (focusActiveRef.current) {
      focusActiveRef.current = false
      el.focus()
    }
    measureOverflow()
  }, [activeTabId, tabs, labels, measureOverflow])

  const cancelPress = useCallback(() => {
    const press = pressRef.current
    if (!press) return
    clearTimeout(press.timer)
    pressRef.current = null
    try {
      press.el.releasePointerCapture(press.pointerId)
    } catch {
      // Never captured (or already released by a pointercancel).
    }
  }, [])

  const beginDrag = useCallback(() => {
    const press = pressRef.current
    const strip = stripRef.current
    pressRef.current = null
    if (!press || !strip || dragRef.current) return
    const rects = Array.from(
      strip.querySelectorAll<HTMLElement>('[role="tab"]'),
    ).map((el) => el.getBoundingClientRect())
    geomRef.current = {
      rects,
      gap: rects.length > 1 ? rects[1].left - rects[0].right : 0,
    }
    // The pointer was captured at pointerdown, so moves keep flowing to
    // the pressed tab for the whole drag.
    dragRef.current = {
      from: press.index,
      to: press.index,
      dx: 0,
      startX: press.x,
      pointerId: press.pointerId,
      el: press.el,
    }
    setDrag({ from: press.index, to: press.index, dx: 0 })
    navigator.vibrate?.(15)
  }, [])

  const endDrag = useCallback(
    (commit: boolean) => {
      const d = dragRef.current
      if (!d) return
      dragRef.current = null
      try {
        d.el.releasePointerCapture(d.pointerId)
      } catch {
        // Already released (pointercancel / element gone).
      }
      // The pointerup ending a drag still clicks the tab — swallow it so
      // dropping never doubles as activate.
      suppressClickRef.current = true
      setDrag(null)
      if (commit && d.to !== d.from) onReorder(d.from, d.to)
    },
    [onReorder],
  )

  const dragging = drag !== null
  useEffect(() => {
    if (!dragging) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') endDrag(false)
    }
    // Non-passive so a touch drag pans the tab, not the page.
    const onTouchMove = (e: TouchEvent) => e.preventDefault()
    document.addEventListener('keydown', onKeyDown)
    document.addEventListener('touchmove', onTouchMove, { passive: false })
    return () => {
      document.removeEventListener('keydown', onKeyDown)
      document.removeEventListener('touchmove', onTouchMove)
    }
  }, [dragging, endDrag])

  // A pending long-press timer must not fire into an unmounted strip.
  useEffect(
    () => () => {
      if (pressRef.current) clearTimeout(pressRef.current.timer)
    },
    [],
  )

  const closeTab = useCallback(
    (id: string) => {
      if (tabs.length <= 1) return
      onClose(id)
    },
    [onClose, tabs.length],
  )

  const onTablistKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLDivElement>) => {
      if (renamingId !== null || dragRef.current) return
      const target = (e.target as HTMLElement).closest<HTMLElement>(
        '[data-tab-id]',
      )
      const focusedId = target?.dataset.tabId
      if (!focusedId) return
      const current = tabs.findIndex((tab) => tab.id === focusedId)
      if (current < 0) return
      if (e.key === 'Delete' || e.key === 'Backspace') {
        if (tabs.length <= 1) return
        e.preventDefault()
        pendingCloseRef.current = focusedId
        closeTab(focusedId)
        return
      }
      if (e.key === 'F2') {
        e.preventDefault()
        setRenamingId(focusedId)
        return
      }
      const next = tabIndexForKey(e.key, current, tabs.length)
      if (next === null) return
      e.preventDefault()
      const id = tabs[next].id
      if (id === activeTabId) {
        stripRef.current
          ?.querySelector<HTMLElement>(`[data-tab-id="${CSS.escape(id)}"]`)
          ?.focus()
        return
      }
      focusActiveRef.current = true
      onActivate(id)
    },
    [activeTabId, closeTab, onActivate, renamingId, tabs],
  )

  const maskImage = overflow.overflowing
    ? `linear-gradient(to right, ${
        overflow.start ? 'transparent, black 24px' : 'black, black'
      }, ${overflow.end ? 'black calc(100% - 24px), transparent' : 'black, black'})`
    : undefined

  return (
    // learn-iii-workspaces: tour anchor (workers/learn-iii) — the tabs and
    // the + together. Do not remove.
    <div className="learn-iii-workspaces flex min-w-0 items-end gap-1">
      <div
        ref={stripRef}
        role="tablist"
        aria-label="Workspace tabs"
        aria-orientation="horizontal"
        onKeyDown={onTablistKeyDown}
        data-overflow-start={overflow.start || undefined}
        data-overflow-end={overflow.end || undefined}
        style={
          maskImage ? { maskImage, WebkitMaskImage: maskImage } : undefined
        }
        /* learn-iii-tabs: tour anchor (workers/learn-iii). Do not remove. */
        className="learn-iii-tabs workspace-tab-strip flex min-w-0 flex-1 items-end overflow-hidden px-3"
      >
        {tabs.map((tab, index) => {
          const active = tab.id === activeTabId
          const label = tabLabel(tab, extPageTitles)
          const Icon = tabIcon(tab, screenIcons)
          const isDragged = drag !== null && drag.from === index
          // A hairline between two inactive tabs; none beside the active
          // tab (its flares own that edge) or the one being dragged.
          const divider =
            index > 0 &&
            !active &&
            tabs[index - 1].id !== activeTabId &&
            drag === null
          // Dragged tab follows the pointer; tabs between its old and
          // prospective slots slide one tab-width toward the vacancy.
          let transform: string | undefined
          if (drag) {
            if (isDragged) {
              transform = `translateX(${drag.dx}px)`
            } else {
              const { rects, gap } = geomRef.current
              const w = (rects[drag.from]?.width ?? 0) + gap
              if (drag.from < index && index <= drag.to) {
                transform = `translateX(${-w}px)`
              } else if (drag.to <= index && index < drag.from) {
                transform = `translateX(${w}px)`
              }
            }
          }
          return (
            <Fragment key={tab.id}>
              <span
                aria-hidden
                className={cn(
                  'h-4 w-px shrink-0 self-center bg-secondary transition-opacity duration-(--motion-duration-control)',
                  !divider && 'opacity-0',
                )}
              />
              <div
                role="tab"
                data-tab-id={tab.id}
                aria-selected={active}
                tabIndex={active ? 0 : -1}
                title={index < 9 ? `${label} (${index + 1})` : label}
                onClick={() => {
                  if (suppressClickRef.current) {
                    suppressClickRef.current = false
                    return
                  }
                  onActivate(tab.id)
                }}
                onAuxClick={(e) => {
                  if (e.button !== 1 || renamingId === tab.id) return
                  e.preventDefault()
                  closeTab(tab.id)
                }}
                onKeyDown={(e) => {
                  if (renamingId === tab.id) return
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault()
                    onActivate(tab.id)
                  }
                }}
                onDoubleClick={() => {
                  if (renamingId === tab.id || dragRef.current) return
                  cancelPress()
                  setRenamingId(tab.id)
                }}
                onPointerDown={(e) => {
                  if (e.button === 1) e.preventDefault()
                  if (
                    e.button !== 0 ||
                    renamingId === tab.id ||
                    dragRef.current
                  )
                    return
                  // Presses on the close affordance never arm a drag.
                  if ((e.target as Element).closest('button')) return
                  suppressClickRef.current = false
                  cancelPress()
                  // Capture up front so slight drift off the tab during the
                  // 2s hold neither hides moves from the slop check nor
                  // strands the eventual drag without events.
                  try {
                    e.currentTarget.setPointerCapture(e.pointerId)
                  } catch {
                    // Best-effort; the press still works in place.
                  }
                  pressRef.current = {
                    pointerId: e.pointerId,
                    pointerType: e.pointerType,
                    x: e.clientX,
                    y: e.clientY,
                    index,
                    el: e.currentTarget,
                    // Touch keeps a short-hold pickup (movement scrolls the
                    // strip). Mouse/pen picks up on movement — the timer is a
                    // stationary-hold fallback.
                    timer: window.setTimeout(
                      beginDrag,
                      e.pointerType === 'touch' ? TOUCH_PICKUP_MS : 2000,
                    ),
                  }
                }}
                onPointerMove={(e) => {
                  const press = pressRef.current
                  if (
                    press &&
                    Math.hypot(e.clientX - press.x, e.clientY - press.y) >
                      PRESS_SLOP_PX
                  ) {
                    if (press.pointerType === 'touch') {
                      // Let the finger scroll the strip.
                      cancelPress()
                    } else {
                      // Mouse/pen: movement IS the drag gesture.
                      clearTimeout(press.timer)
                      beginDrag()
                    }
                  }
                  const d = dragRef.current
                  if (!d) return
                  const { rects } = geomRef.current
                  const own = rects[d.from]
                  // Clamp to the tab row so the strip never gains overflow.
                  const dx = Math.max(
                    rects[0].left - own.left,
                    Math.min(
                      rects[rects.length - 1].right - own.right,
                      e.clientX - d.startX,
                    ),
                  )
                  // Drop slot from the POINTER, not the (clamped) tab: the
                  // insertion index is how many other tabs' centers sit left
                  // of it.
                  let to = 0
                  for (let i = 0; i < rects.length; i++) {
                    if (i === d.from) continue
                    if (e.clientX > rects[i].left + rects[i].width / 2) to++
                  }
                  d.dx = dx
                  d.to = to
                  setDrag({ from: d.from, to, dx })
                }}
                onPointerUp={() => {
                  cancelPress()
                  endDrag(true)
                }}
                onPointerCancel={() => {
                  cancelPress()
                  endDrag(false)
                }}
                onContextMenu={(e) => {
                  e.preventDefault()
                  if (dragRef.current) return
                  // Touch long-press fires the browser context menu well
                  // before the 2s pickup — swallow it so a continued hold
                  // reaches reorder mode.
                  if (pressRef.current?.pointerType === 'touch') return
                  cancelPress()
                  setMenu({ id: tab.id, x: e.clientX, y: e.clientY })
                }}
                style={transform ? { transform } : undefined}
                className={cn(
                  'group/tab relative isolate flex h-12 min-w-14 max-w-56 shrink basis-auto cursor-pointer select-none items-center gap-2 whitespace-nowrap rounded-t-xl pl-4 font-inter text-sm font-medium transition-colors duration-(--motion-duration-control) ease-[var(--motion-ease-standard)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset sm:h-9 sm:gap-2 sm:pl-3',
                  tabs.length > 1 ? 'pr-2 sm:pr-1.5' : 'pr-4 sm:pr-3',
                  // The active tab keeps its natural width and the others
                  // absorb the squeeze, so its label is always whole.
                  active
                    ? TAB_ACTIVE
                    : cn(
                        'text-muted-foreground hover:text-foreground',
                        INACTIVE_WASH,
                        'hover:after:bg-surface-hover',
                      ),
                  dragging && !isDragged && 'transition-transform',
                  isDragged && 'z-20 cursor-grabbing transition-none',
                  isDragged && !active && 'text-foreground after:bg-accent',
                )}
              >
                <Icon
                  className="size-4 shrink-0 text-muted-foreground"
                  aria-hidden
                />
                {renamingId === tab.id ? (
                  <RenameInput
                    initial={tab.name ?? label}
                    onCommit={(name) => {
                      setRenamingId(null)
                      if (name.trim() !== (tab.name ?? label).trim()) {
                        onRename(tab.id, name)
                      }
                    }}
                    onCancel={() => setRenamingId(null)}
                  />
                ) : (
                  <>
                    <span className={TAB_LABEL}>{label}</span>
                    <NeedsCount count={tabNeeds(tab, pageNeeds)} />
                  </>
                )}
                {tabs.length > 1 && renamingId !== tab.id ? (
                  // An inactive tab's close waits for the tab's hover or
                  // focus where a pointer aims; under a finger it shows.
                  <span
                    className={cn(
                      'flex',
                      !active &&
                        'pointer-fine:opacity-0 pointer-fine:group-hover/tab:opacity-100 pointer-fine:group-focus-within/tab:opacity-100',
                    )}
                  >
                    <Tooltip>
                      <TooltipTrigger
                        render={
                          <Button
                            variant="quiet"
                            size="icon-xs"
                            tabIndex={-1}
                            aria-label={`Close ${label}`}
                            onClick={(e) => {
                              e.stopPropagation()
                              closeTab(tab.id)
                            }}
                            className="icon-host relative"
                          >
                            <span
                              className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
                              aria-hidden="true"
                            />
                            <X
                              className="icon-motion icon-motion--x size-4 shrink-0"
                              aria-hidden
                            />
                          </Button>
                        }
                      />
                      <TooltipContent side="bottom">
                        Close workspace
                        {tab.id === activeTabId ? (
                          <Kbd>{shortcutChord('workspace.close')}</Kbd>
                        ) : null}
                      </TooltipContent>
                    </Tooltip>
                  </span>
                ) : null}
              </div>
            </Fragment>
          )
        })}
      </div>

      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              variant="quiet"
              size="icon"
              aria-label="New workspace"
              aria-disabled={createDisabled || undefined}
              disabled={createDisabled}
              // A disabled control takes no pointer events, so the tooltip cannot
              // say why; the native title still can.
              title={
                createDisabled
                  ? (createDisabledTitle ?? 'Tab limit reached')
                  : undefined
              }
              onClick={onCreate}
              /* learn-iii-new-tab: tour anchor (workers/learn-iii). Do not remove. */
              className="learn-iii-new-tab icon-host relative self-center"
            >
              <span
                className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
                aria-hidden="true"
              />
              <Plus
                className="icon-motion icon-motion--plus size-4 shrink-0"
                aria-hidden
              />
            </Button>
          }
        />
        <TooltipContent side="bottom">
          {createDisabled
            ? (createDisabledTitle ?? 'Tab limit reached')
            : 'New workspace'}
          {createDisabled ? null : (
            <Kbd>{shortcutChord('workspace.create')}</Kbd>
          )}
        </TooltipContent>
      </Tooltip>

      {overflow.overflowing ? (
        <OverflowMenu
          tabs={tabs}
          activeTabId={activeTabId}
          extPageTitles={extPageTitles}
          pageNeeds={pageNeeds}
          onActivate={onActivate}
        />
      ) : null}

      {menu ? (
        <TabContextMenu
          x={menu.x}
          y={menu.y}
          canClose={tabs.length > 1}
          onRename={() => {
            setRenamingId(menu.id)
            setMenu(null)
          }}
          onClose={() => {
            closeTab(menu.id)
            setMenu(null)
          }}
          onDismiss={() => setMenu(null)}
        />
      ) : null}
    </div>
  )
}

interface OverflowMenuProps {
  tabs: WorkspaceTab[]
  activeTabId: string
  extPageTitles: ReadonlyMap<string, string>
  pageNeeds: ReadonlyMap<string, number>
  onActivate: (id: string) => void
}

/** Every workspace by name when the strip cannot show them all. */
function OverflowMenu({
  tabs,
  activeTabId,
  extPageTitles,
  pageNeeds,
  onActivate,
}: OverflowMenuProps) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton
          label="All workspaces"
          tooltip={`All workspaces (${tabs.length})`}
          className="icon-host shrink-0"
        >
          <ChevronDown
            className="icon-motion icon-motion--chevron size-4"
            aria-hidden
          />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        className="max-h-[60dvh] overflow-y-auto"
      >
        <DropdownMenuGroup>
          <DropdownMenuLabel>Workspaces</DropdownMenuLabel>
          {tabs.map((tab, index) => (
            <DropdownMenuCheckboxItem
              key={tab.id}
              checked={tab.id === activeTabId}
              onSelect={() => onActivate(tab.id)}
              indicator={
                <Check aria-hidden className="size-4" strokeWidth={2.5} />
              }
            >
              <span className="min-w-0 flex-1 truncate">
                {tabLabel(tab, extPageTitles)}
              </span>
              <NeedsCount count={tabNeeds(tab, pageNeeds)} />
              {index < 9 ? (
                <span className="ml-4 font-mono text-xs text-ink-faint">
                  {index + 1}
                </span>
              ) : null}
            </DropdownMenuCheckboxItem>
          ))}
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

interface RenameInputProps {
  initial: string
  onCommit: (name: string) => void
  onCancel: () => void
}

function RenameInput({ initial, onCommit, onCancel }: RenameInputProps) {
  const [draft, setDraft] = useState(initial)
  const inputRef = useRef<HTMLInputElement>(null)
  const settledRef = useRef(false)
  useEffect(() => {
    inputRef.current?.focus()
    inputRef.current?.select()
  }, [])
  const settle = (commit: boolean) => {
    if (settledRef.current) return
    settledRef.current = true
    if (commit) onCommit(draft)
    else onCancel()
  }
  return (
    <input
      ref={inputRef}
      value={draft}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Enter') settle(true)
        else if (e.key === 'Escape') settle(false)
      }}
      onBlur={() => settle(true)}
      aria-label="Rename workspace"
      name="tab-name"
      className="w-40 bg-transparent font-inter text-sm text-foreground outline-none"
    />
  )
}

interface TabContextMenuProps {
  x: number
  y: number
  canClose: boolean
  onRename: () => void
  onClose: () => void
  onDismiss: () => void
}

/**
 * Hand-rolled context menu (Radix dropdowns anchor to a trigger element,
 * not a pointer position). Portaled to body; dismissed by any outside
 * pointer-down or Escape.
 */
function TabContextMenu({
  x,
  y,
  canClose,
  onRename,
  onClose,
  onDismiss,
}: TabContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const onPointerDown = (e: PointerEvent) => {
      if (menuRef.current?.contains(e.target as Node)) return
      onDismiss()
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onDismiss()
    }
    document.addEventListener('pointerdown', onPointerDown)
    document.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown)
      document.removeEventListener('keydown', onKeyDown)
    }
  }, [onDismiss])

  const itemCls =
    'flex w-full cursor-pointer items-center gap-2 rounded-sm px-2 py-1.5 text-left font-inter text-sm text-muted-foreground transition-colors hover:bg-surface-hover hover:text-foreground'

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      style={{
        position: 'fixed',
        top: Math.min(y, window.innerHeight - 96),
        left: Math.min(x, window.innerWidth - 160),
        zIndex: 60,
      }}
      className="min-w-37.5 rounded-lg bg-popover p-1 font-inter shadow-floating ring-1 ring-popover-edge"
    >
      <Pressable role="menuitem" className={itemCls} onClick={onRename}>
        Rename
      </Pressable>
      {canClose ? (
        <Pressable role="menuitem" className={itemCls} onClick={onClose}>
          Close workspace
        </Pressable>
      ) : null}
    </div>,
    document.body,
  )
}
