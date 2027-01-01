/**
 * Pane chrome for the workspace columns: the drag-to-resize divider
 * between adjacent panes, and the screen-edge zones that grow the split.
 *
 * The edge zones live in the panes container's responsive horizontal gutter
 * (12px on narrow screens, 16px from `sm` up), so they never sit over pane
 * content or its scrollbars. Each edge always shows a slim handle at
 * mid-height. When a mouse comes near the edge, the handle grows into a `+`
 * tab, a target big enough to hit without hunting for the gutter. Only
 * resting on that tab for a beat (or clicking/tapping the edge) reveals a
 * preview of the pane a click would add on that side.
 */

import { Plus } from '@iii-workers/icons'
import {
  AnimatePresence,
  motion,
  type Transition,
  useReducedMotion,
  type Variants,
} from 'motion/react'
import {
  type DragEvent,
  type FocusEvent,
  type KeyboardEvent,
  type MutableRefObject,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { KeyCombo } from '@/components/ui/KeyCombo'
import { Pressable } from '@/components/ui/Pressable'
import { bindingsFor, hoverTitle } from '@/lib/keybindings/registry'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/** Mouse dwell on the edge's `+` tab before the split preview reveals. */
const EDGE_REVEAL_MS = 200
/** Revealed preview auto-hides after the pointer leaves it. */
const EDGE_HIDE_MS = 150
/*
 * Edge motion (Motion / Framer Motion). Curves mirror the console tokens:
 * `--motion-ease-enter` for things coming out, `--motion-ease-standard` for
 * things going back. Transforms are full strings, not `x` / `scale`
 * shorthands, so they stay on the compositor while a pane is loading.
 */
const EASE_ENTER = [0.16, 1, 0.3, 1] as const
const EASE_STANDARD = [0.2, 0, 0, 1] as const
/** The `+` tab sliding out of the wall: snappy (`control`, 160ms). */
const TAB_OUT: Transition = { duration: 0.16, ease: EASE_ENTER }
/** …and back in, quicker (`fast`, 120ms). */
const TAB_IN: Transition = { duration: 0.12, ease: EASE_STANDARD }
/** First-run shake: ~0.8s of ±2px once every 10s. */
const NUDGE: Transition = {
  duration: 0.8,
  ease: 'easeInOut',
  times: [0, 0.125, 0.375, 0.625, 0.875, 1],
  repeat: Number.POSITIVE_INFINITY,
  repeatDelay: 9.2,
}
const NO_MOTION: Transition = { duration: 0 }
/** How close (px) a mouse has to come to an edge before its handle grows
 into the `+` tab. */
const EDGE_NEAR_PX = 48
/** Existing columns the split schematic draws; more would not fit the card. */
const SCHEMATIC_MAX = 3
/** Keyboard resize step, as a fraction of the container width. */
const KEY_STEP = 0.02

/** The way back from an expanded pane, in a row of its own: not every page has
    a header, and nothing may cover the ones that do. */
export function ExpandedPaneBar({
  count,
  onShowAll,
}: {
  count: number
  onShowAll: () => void
}) {
  const key = bindingsFor('panel.full')[0]
  return (
    <div className="flex h-7 shrink-0 items-center gap-2 px-3 text-xs text-ink-faint">
      <span>1 of {count} panels</span>
      <Button variant="quiet" size="sm" onClick={onShowAll}>
        Show all panels
        {key ? <KeyCombo binding={key} /> : null}
      </Button>
    </div>
  )
}

interface PanelDragHandleProps {
  index: number
  count: number
  disabled?: boolean
  dragging?: boolean
  onDragStart: (event: DragEvent<HTMLButtonElement>) => void
  onDragEnd: () => void
  onMove: (nextIndex: number) => void
}

/**
 * How long after a keyboard move the handle holds on to the focus. Moving a
 * pane moves its DOM; a page in it can take the focus as it settles (the
 * chat composer re-applies its selection and takes the caret), which left
 * the next arrow, Home or End typing into the composer instead of moving
 * the pane again.
 */
export const HANDLE_FOCUS_HOLD_MS = 600

/**
 * Desktop-only panel reorder handle. Native drag keeps the gesture isolated
 * from the hosted page, while arrow/Home/End keys offer the same operation
 * without a pointer, and the handle keeps the focus between moves, so
 * ArrowRight then Home moves the same pane twice.
 */
export function PanelDragHandle({
  index,
  count,
  disabled = false,
  dragging = false,
  onDragStart,
  onDragEnd,
  onMove,
}: PanelDragHandleProps) {
  const button = useRef<HTMLButtonElement>(null)
  // Until when a focus loss is the move settling, not the person leaving.
  const holdUntil = useRef(0)
  useEffect(() => {
    // Any pointer press or key elsewhere is the person moving on: let go.
    const release = (event: Event) => {
      if (event.target !== button.current) holdUntil.current = 0
    }
    window.addEventListener('pointerdown', release, true)
    window.addEventListener('keydown', release, true)
    return () => {
      window.removeEventListener('pointerdown', release, true)
      window.removeEventListener('keydown', release, true)
    }
  }, [])
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return
    let next: number | null = null
    if (event.key === 'ArrowLeft' && index > 0) next = index - 1
    else if (event.key === 'ArrowRight' && index < count - 1) next = index + 1
    else if (event.key === 'Home' && index > 0) next = 0
    else if (event.key === 'End' && index < count - 1) next = count - 1
    if (next === null) return
    event.preventDefault()
    holdUntil.current = performance.now() + HANDLE_FOCUS_HOLD_MS
    onMove(next)
  }
  const onBlur = () => {
    if (performance.now() > holdUntil.current) return
    // Once the browser has finished moving the focus away, take it back,
    // frame by frame while the pane is still settling (a handle disabled
    // mid-motion cannot take it yet).
    const reclaim = () => {
      const element = button.current
      if (!element?.isConnected || performance.now() > holdUntil.current) {
        return
      }
      if (document.activeElement === element) return
      if (!element.disabled) element.focus({ preventScroll: true })
      if (document.activeElement !== element) {
        window.requestAnimationFrame(reclaim)
      }
    }
    window.requestAnimationFrame(reclaim)
  }

  return (
    <Pressable
      ref={button}
      draggable={!disabled}
      disabled={disabled}
      aria-label={`reorder panel ${index + 1}`}
      aria-keyshortcuts="ArrowLeft ArrowRight Home End"
      title="drag to reorder (arrow keys also work)"
      onDragStart={onDragStart}
      onDragEnd={onDragEnd}
      onKeyDown={onKeyDown}
      onBlur={onBlur}
      // A slim pill on the pane's top edge, shown while the pane is
      // hovered: it used to hang a 20px tab into every header's middle,
      // over whatever control sat there. The 12px box is the grab area.
      className={cn(
        'group/grip absolute top-0 left-1/2 z-30 hidden h-3 w-12 -translate-x-1/2 items-start justify-center pt-1 outline-none sm:flex',
        'cursor-grab opacity-0 transition-opacity group-hover/panel:opacity-100 focus-visible:opacity-100 active:cursor-grabbing',
        disabled && 'cursor-default opacity-0 group-hover/panel:opacity-0',
        dragging && 'cursor-grabbing opacity-100',
      )}
    >
      <span
        aria-hidden
        className={cn(
          'h-1 w-8 rounded-full bg-ink-ghost transition-colors group-hover/grip:bg-ink-faint group-focus-visible/grip:bg-ring',
          dragging && 'bg-ink-faint',
        )}
      />
    </Pressable>
  )
}

interface ResizeHandleProps {
  /** Left pane's share in percent — the separator's aria value. */
  value: number
  /** Live fraction drag: positive deltas widen the left pane. */
  onResize: (leftDelta: number) => void
  /** Gesture over — persist the current fractions. */
  onCommit: () => void
  /** Double-click: every pane back to the same width. */
  onReset?: () => void
  /** Container width in px, for px→fraction conversion. */
  containerWidth: () => number
  /** Temporarily remove all resize interaction during panel presence motion. */
  disabled?: boolean
  /** Collapse/expand with the panel that owns this boundary. */
  motionState?: 'entering' | 'exiting'
  /** Notify the workspace controller while pointer resize owns the layout. */
  onResizeStart?: () => void
  onResizeEnd?: () => void
}

/**
 * The 6px gap between two panes, promoted to a col-resize grip. Deltas
 * are reported as FRACTIONS of the container width; the parent clamps
 * and re-renders, so the handle itself stays stateless. Focusable:
 * arrow keys nudge the split by 2% a press. A double-click (or Enter while
 * focused) evens every pane out, the way an editor's sash does.
 */
export function ResizeHandle({
  value,
  onResize,
  onCommit,
  containerWidth,
  disabled = false,
  motionState,
  onResizeStart,
  onResizeEnd,
  onReset,
}: ResizeHandleProps) {
  const [active, setActive] = useState(false)
  const pointerIdRef = useRef<number | null>(null)
  const startXRef = useRef(0)
  const resizeEndRef = useRef(onResizeEnd)
  resizeEndRef.current = onResizeEnd

  useEffect(
    () => () => {
      if (pointerIdRef.current === null) return
      pointerIdRef.current = null
      resizeEndRef.current?.()
    },
    [],
  )

  const finishResize = (
    element: HTMLDivElement,
    pointerId: number,
    commit = true,
  ) => {
    if (pointerIdRef.current !== pointerId) return
    // Clear ownership before release: releasing capture can synchronously
    // emit lostpointercapture, which must not commit/end the gesture twice.
    pointerIdRef.current = null
    setActive(false)
    try {
      if (element.hasPointerCapture(pointerId)) {
        element.releasePointerCapture(pointerId)
      }
    } catch {
      // already released
    }
    if (commit) onCommit()
    onResizeEnd?.()
  }

  return (
    // biome-ignore lint/a11y/useSemanticElements: a separator with slider behavior — div + ARIA is the accurate shape
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="resize panels"
      aria-keyshortcuts={onReset ? 'ArrowLeft ArrowRight Enter' : undefined}
      title={
        disabled || motionState
          ? undefined
          : onReset
            ? 'Drag to resize. Double-click to even out.'
            : 'Drag to resize'
      }
      aria-valuenow={Math.round(value)}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-disabled={disabled || undefined}
      aria-hidden={motionState ? true : undefined}
      tabIndex={disabled || motionState ? -1 : 0}
      className={cn(
        'relative hidden w-1.5 shrink-0 cursor-col-resize touch-none select-none focus-visible:outline-none sm:block',
        'after:absolute after:inset-y-0 after:left-1/2 after:w-0.5 after:-translate-x-1/2 after:rounded-full after:transition-colors',
        // Easier to grab than it is wide: 12 px, over the panes' edges.
        'before:absolute before:inset-y-0 before:-inset-x-0.75 before:z-10',
        disabled && 'pointer-events-none cursor-default',
        motionState === 'entering' &&
          'workspace-panel-divider-enter pointer-events-none',
        motionState === 'exiting' &&
          'workspace-panel-divider-exit pointer-events-none',
        active
          ? 'after:bg-accent'
          : 'after:bg-transparent hover:after:bg-edge focus-visible:after:bg-accent',
      )}
      onDoubleClick={() => {
        if (!disabled) onReset?.()
      }}
      onKeyDown={(e) => {
        if (disabled) return
        if (e.key === 'Enter' && onReset) {
          e.preventDefault()
          onReset()
          return
        }
        if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
        e.preventDefault()
        onResize(e.key === 'ArrowLeft' ? -KEY_STEP : KEY_STEP)
        onCommit()
      }}
      onPointerDown={(e) => {
        if (disabled) return
        if (e.button !== 0) return
        if (pointerIdRef.current !== null) return
        e.preventDefault()
        try {
          e.currentTarget.setPointerCapture(e.pointerId)
        } catch {
          return
        }
        pointerIdRef.current = e.pointerId
        startXRef.current = e.clientX
        setActive(true)
        onResizeStart?.()
      }}
      onPointerMove={(e) => {
        if (pointerIdRef.current !== e.pointerId) return
        const width = containerWidth()
        if (width <= 0) return
        const delta = (e.clientX - startXRef.current) / width
        if (delta === 0) return
        startXRef.current = e.clientX
        onResize(delta)
      }}
      onPointerUp={(e) => {
        finishResize(e.currentTarget, e.pointerId)
      }}
      onPointerCancel={(e) => {
        finishResize(e.currentTarget, e.pointerId)
      }}
      onLostPointerCapture={(e) => {
        finishResize(e.currentTarget, e.pointerId)
      }}
    />
  )
}

type PreviewPhase = 'idle' | 'open' | 'closing'

/** Where the `+` tab sits, as a slide + clip pair: the tab is always the full
 20×48px; tucked into the wall, the part past the screen edge is clipped
 away (clip-path clips hit-testing too, so the tucked part takes no
 pointer). */
function tabPose(side: 'left' | 'right', tuck: number) {
  const offset = side === 'right' ? tuck : -tuck
  return {
    transform: `translateX(${offset}px)`,
    clipPath:
      side === 'right'
        ? `inset(0px ${tuck}px 0px 0px)`
        : `inset(0px 0px 0px ${tuck}px)`,
  }
}

/** The split card grows out of the `+` tab: from its edge, a short slide,
 a fade. It tucks back on dismissal — unless the pane just became real or
 the zone was disabled (`custom` = instant), when it simply goes. */
function previewVariants(side: 'left' | 'right', reduced: boolean): Variants {
  const dir = side === 'right' ? 1 : -1
  const at = (px: number, scale: number) =>
    reduced ? 'none' : `translateX(${px * dir}px) scale(${scale})`
  return {
    hidden: { opacity: 0, transform: at(8, 0.96) },
    shown: {
      opacity: 1,
      transform: at(0, 1),
      transition: reduced
        ? { duration: 0.12, ease: EASE_STANDARD }
        : { duration: 0.22, ease: EASE_ENTER },
    },
    exit: (instant = false) =>
      instant
        ? { opacity: 0, transition: NO_MOTION }
        : {
            opacity: 0,
            transform: at(6, 0.98),
            transition: { duration: 0.12, ease: EASE_STANDARD },
          },
  }
}

function clearTimer(ref: MutableRefObject<number | null>) {
  if (ref.current != null) window.clearTimeout(ref.current)
  ref.current = null
}

interface SplitPreviewProps {
  side: 'left' | 'right'
  /** Columns the tab has now — the icon draws them beside the new one. */
  columns: number
  /** First-run hint: the other edge works too. */
  nudge?: boolean
  disabled?: boolean
  /** Opened from the keyboard: appear at once, no entrance motion. */
  instant?: boolean
  buttonRef?: RefObject<HTMLButtonElement | null>
  onAdd: () => void
  onKeyDown?: (event: KeyboardEvent<HTMLButtonElement>) => void
  onBlur?: (event: FocusEvent<HTMLButtonElement>) => void
}

/**
 * The card a workspace edge reveals: a floating, pane-shaped surface that
 * previews the split — a schematic of the columns the tab will have, with
 * the new one drawn in ink on the side it will appear — under the action's
 * name and its key. It is the desktop counterpart of the phone's "swipe to
 * split" screen: same `bg-surface` tile, same words.
 */
export function SplitPreview({
  side,
  columns,
  nudge = false,
  disabled = false,
  instant = false,
  buttonRef,
  onAdd,
  onKeyDown,
  onBlur,
}: SplitPreviewProps) {
  const splitLabel = `Split ${side}`
  const action = side === 'left' ? 'panel.splitLeft' : 'panel.split'
  const binding = bindingsFor(action)[0]
  const existing = Math.min(Math.max(Math.trunc(columns), 1), SCHEMATIC_MAX)
  const newColumn = side === 'left' ? 0 : existing
  const reduced = useReducedMotion() ?? false
  const dir = side === 'right' ? 1 : -1
  return (
    // Presence (enter / exit) is driven by the zone's AnimatePresence; the
    // card on its own (a story, a test) just grows in.
    <motion.button
      ref={buttonRef}
      type="button"
      disabled={disabled}
      aria-label={splitLabel}
      title={hoverTitle(splitLabel, action)}
      onClick={onAdd}
      onKeyDown={onKeyDown}
      onBlur={onBlur}
      className={cn(
        'group/preview absolute top-0 bottom-1.5 flex w-[7.25rem] flex-col items-center justify-center gap-2.5 px-3 text-center',
        // Overlay grammar: one surface step up and the floating shadow — no
        // frame. It sits over the neighbouring pane, not beside it.
        'rounded-sm bg-panel-raised font-inter shadow-floating select-none',
        'focus-visible:ring-3 focus-visible:outline-none focus-visible:ring-inset focus-visible:ring-ring/50',
        // Grows from (and tucks back toward) its own edge.
        side === 'left' ? 'left-1.5 origin-left' : 'right-1.5 origin-right',
      )}
      data-side={side}
      variants={previewVariants(side, reduced)}
      initial={instant ? false : 'hidden'}
      animate="shown"
      exit="exit"
      // Press feedback: the commit action answers the press.
      whileTap={
        disabled || reduced
          ? undefined
          : {
              transform: 'translateX(0px) scale(0.98)',
              transition: { duration: 0.1, ease: EASE_STANDARD },
            }
      }
    >
      {/* The schematic: today's columns in alpha ink, the new one solid —
 it arrives a beat after the card, the way the real pane will. */}
      <span
        aria-hidden
        className={cn(
          'iii-ui-motion-control flex h-9 items-center gap-0.75 rounded-sm bg-surface px-2.5 transition-colors',
          'group-hover/preview:bg-surface-hover group-active/preview:bg-surface-active',
        )}
      >
        {Array.from({ length: existing + 1 }, (_, index) => (
          <motion.span
            // biome-ignore lint/suspicious/noArrayIndexKey: position is the identity
            key={index}
            className={cn(
              'h-5 w-3 shrink-0',
              index === newColumn ? 'bg-ink' : 'bg-ink/20',
            )}
            {...(index === newColumn
              ? {
                  initial: instant
                    ? false
                    : {
                        opacity: 0,
                        transform: reduced
                          ? 'none'
                          : `translateX(${6 * dir}px)`,
                      },
                  animate: {
                    opacity: 1,
                    transform: reduced ? 'none' : 'translateX(0px)',
                  },
                  transition: { duration: 0.22, ease: EASE_ENTER, delay: 0.08 },
                }
              : {})}
          />
        ))}
      </span>
      <span className="text-body leading-tight font-semibold text-ink">
        {splitLabel}
      </span>
      {binding ? <KeyCombo binding={binding} /> : null}
      {nudge ? (
        <span className="text-meta leading-snug text-ink-faint">
          The {side === 'left' ? 'right' : 'left'} edge works too.
        </span>
      ) : null}
    </motion.button>
  )
}

interface EdgeAddZoneProps {
  side: 'left' | 'right'
  onAdd: () => void
  /** Columns the tab has now — the split preview draws them beside the new
 one. */
  columns?: number
  /** Suspend interaction (and dismiss an open preview) during panel motion. */
  disabled?: boolean
  /** First-run discoverability: until the user grows a split once (either
 side) the `+` tab stays out and shakes now and then, and the preview
 mentions the other edge. Afterwards the edge rests as a slim handle
 that grows into the tab when a mouse comes near. */
  nudge?: boolean
}

/**
 * The far-left / far-right sliver of the workspace. A slim handle at
 * mid-height marks it at rest and grows into a `+` tab as a mouse
 * approaches. A mouse resting on the tab (not the sliver) reveals the SPLIT
 * PREVIEW, a floating, pane-shaped card sliding in from the edge. A tap or a
 * keyboard activation reveals it immediately, since touch has no hover to
 * dwell on. Activating the preview makes the pane real.
 * Render while the tab is under the workspace's defensive safety ceiling.
 */
export function EdgeAddZone({
  side,
  onAdd,
  columns = 1,
  disabled = false,
  nudge = false,
}: EdgeAddZoneProps) {
  const splitLabel = `Split ${side}`
  const [phase, setPhase] = useState<PreviewPhase>('idle')
  const [near, setNear] = useState(false)
  const zoneRef = useRef<HTMLDivElement>(null)
  const reduced = useReducedMotion() ?? false
  // The next card exit skips its tuck-back: the pane just became real, or
  // the zone is suspended for panel motion.
  const [instantExit, setInstantExit] = useState(false)
  // Keyboard-initiated opens skip the entrance (and Escape the exit): a key
  // press should land immediately, never wait on motion.
  const [instantEnter, setInstantEnter] = useState(false)
  const [edgeFocused, setEdgeFocused] = useState(false)
  const dwellRef = useRef<number | null>(null)
  const hideRef = useRef<number | null>(null)
  const previewRef = useRef<HTMLButtonElement>(null)
  const targetRef = useRef<HTMLButtonElement>(null)
  // Where focus lands once the next phase renders: the preview after a
  // keyboard activation (a dwell or a click never moves focus away from the
  // page), the bare target after Escape.
  const focusRef = useRef<'preview' | 'target' | null>(null)
  const revealed = phase !== 'idle'

  useEffect(
    () => () => {
      clearTimer(dwellRef)
      clearTimer(hideRef)
    },
    [],
  )
  useEffect(() => {
    if (!disabled) return
    clearTimer(dwellRef)
    clearTimer(hideRef)
    focusRef.current = null
    setInstantExit(true)
    setPhase('idle')
  }, [disabled])
  // Proximity: watch the workspace (the zone's positioning parent) without
  // taking any events from the panes. Iframes swallow their own pointer
  // moves, so over a hosted page the handle simply stays slim.
  useEffect(() => {
    const host = zoneRef.current?.parentElement
    if (!host || disabled) {
      setNear(false)
      return
    }
    const onMove = (event: PointerEvent) => {
      if (event.pointerType !== 'mouse' && event.pointerType !== 'pen') return
      const rect = host.getBoundingClientRect()
      const distance =
        side === 'left' ? event.clientX - rect.left : rect.right - event.clientX
      setNear(distance >= 0 && distance <= EDGE_NEAR_PX)
    }
    const onLeave = () => setNear(false)
    host.addEventListener('pointermove', onMove, { passive: true })
    host.addEventListener('pointerleave', onLeave)
    return () => {
      host.removeEventListener('pointermove', onMove)
      host.removeEventListener('pointerleave', onLeave)
    }
  }, [disabled, side])
  useEffect(() => {
    const wanted = focusRef.current
    if (wanted === 'preview' && phase === 'open') {
      focusRef.current = null
      previewRef.current?.focus()
    } else if (wanted === 'target' && phase === 'idle') {
      focusRef.current = null
      targetRef.current?.focus()
    }
  }, [phase])

  const clearTimers = () => {
    clearTimer(dwellRef)
    clearTimer(hideRef)
  }
  const reveal = (focusPreview: boolean) => {
    clearTimers()
    focusRef.current = focusPreview ? 'preview' : null
    setInstantExit(false)
    setInstantEnter(focusPreview)
    // From `closing` this re-adds the card while it is still exiting, so
    // Motion turns it around from wherever it is — no blink from zero.
    setPhase('open')
  }
  const hide = (focusTarget = false) => {
    clearTimers()
    focusRef.current = focusTarget ? 'target' : null
    setInstantExit(focusTarget)
    // The card's exit runs; AnimatePresence settles the phase to idle.
    setPhase((current) => (current === 'idle' ? current : 'closing'))
  }
  const tabAwake = (near || nudge || edgeFocused) && !revealed
  const tabTuck = revealed ? 20 : tabAwake ? 0 : 12

  return (
    <div
      ref={zoneRef}
      className={cn(
        'absolute inset-y-0 hidden pb-1.5 sm:flex',
        // Revealed, the card rides above the panes' own chrome (their z-30
        // reorder tabs).
        revealed ? 'z-40' : 'z-20',
        disabled && 'pointer-events-none',
        side === 'left' ? 'left-0' : 'right-0',
        // Idle, the strip is the 4px gutter plus the panel's outermost
        // 4px (the edge button below) — nothing interactive lives under
        // that sliver of panel. Revealed, it widens to hold the card.
        revealed ? 'w-32' : 'w-1.5 sm:w-2',
      )}
      // The sliver itself never reveals on hover — only the `+` tab does
      // (below). Coming back onto a preview that is open or still fading
      // out keeps it.
      onPointerEnter={() => {
        if (disabled) return
        clearTimer(hideRef)
        if (phase === 'closing') reveal(false)
      }}
      onPointerLeave={() => {
        if (disabled) return
        clearTimer(dwellRef)
        if (phase !== 'open') return
        // A preview the keyboard opened stays until Escape or blur; a pointer
        // merely passing through must not take it away.
        if (document.activeElement === previewRef.current) return
        hideRef.current = window.setTimeout(() => {
          hideRef.current = null
          hide()
        }, EDGE_HIDE_MS)
      }}
    >
      {/* The tab stays mounted under the card: as the card grows out of it,
 the tab tucks back into the wall, so the edge never blinks empty. */}
      <Pressable
        ref={targetRef}
        disabled={disabled}
        aria-label={`show ${splitLabel} control`}
        // Touch (and impatient mice): first tap reveals, second adds. A
        // keyboard activation (detail 0) also hands the preview focus.
        onClick={(event) => reveal(event.detail === 0)}
        // While the card is out it owns the focus; the edge leaves the order.
        tabIndex={revealed ? -1 : undefined}
        onFocus={(event) =>
          setEdgeFocused(event.currentTarget.matches(':focus-visible'))
        }
        onBlur={() => setEdgeFocused(false)}
        className={cn(
          // Focus shows on the pull tab inside, not as a ring on the sliver.
          'group/edge absolute inset-y-0 w-1.5 cursor-default bg-transparent focus-visible:ring-0 disabled:opacity-100 sm:w-2',
          side === 'left' ? 'left-0' : 'right-0',
        )}
      >
        {/* The handle: a small pull tab at rest (the edge-side twin of the
 reorder tab hanging from each pane's top), growing into a `+`
 tab when a mouse is near, the edge has focus, or discovery is
 still running. Hovering the tab (and only the tab) dwells into
 the preview; clicking anywhere on the edge reveals it at once. */}
        {/* Outer: holds the tab at mid-height and carries the first-run
 shake. Inner: the tab itself, sliding out of / back into the wall. */}
        <motion.span
          aria-hidden
          className={cn(
            'pointer-events-none absolute top-1/2 h-12 w-5 -translate-y-1/2',
            side === 'left' ? 'left-0' : 'right-0',
          )}
          data-nudge={nudge && !revealed ? '' : undefined}
          initial={false}
          animate={{
            transform:
              nudge && !revealed && !reduced
                ? [
                    'translateX(0px)',
                    'translateX(-2px)',
                    'translateX(2px)',
                    'translateX(-2px)',
                    'translateX(2px)',
                    'translateX(0px)',
                  ]
                : 'translateX(0px)',
          }}
          transition={
            nudge && !revealed && !reduced
              ? { ...NUDGE, delay: side === 'right' ? 5 : 0 }
              : NO_MOTION
          }
        >
          <motion.span
            data-side={side}
            data-awake={tabAwake ? '' : undefined}
            initial={false}
            animate={tabPose(side, tabTuck)}
            transition={reduced ? NO_MOTION : tabAwake ? TAB_OUT : TAB_IN}
            // Only resting on the tab itself reveals the preview: a mouse
            // passing along the edge gets the tab, never the card.
            onPointerEnter={(event) => {
              if (disabled || revealed || dwellRef.current != null) return
              if (event.pointerType !== 'mouse') return
              dwellRef.current = window.setTimeout(() => {
                dwellRef.current = null
                reveal(false)
              }, EDGE_REVEAL_MS)
            }}
            onPointerLeave={() => clearTimer(dwellRef)}
            className={cn(
              'pointer-events-auto flex size-full items-center justify-center overflow-hidden',
              'border border-edge bg-panel-raised text-transparent',
              'iii-ui-motion-control transition-colors',
              // Flat against the screen edge, bordered on the other three.
              side === 'left'
                ? 'rounded-r-sm border-l-0'
                : 'rounded-l-sm border-r-0',
              'data-[awake]:text-ink-faint',
              'group-focus-visible/edge:border-accent group-focus-visible/edge:text-accent-ink',
              'hover:bg-surface-hover hover:text-ink',
            )}
          >
            <Plus className="size-4 shrink-0" />
          </motion.span>
        </motion.span>
      </Pressable>
      <AnimatePresence
        custom={instantExit}
        onExitComplete={() =>
          setPhase((current) => (current === 'closing' ? 'idle' : current))
        }
      >
        {phase === 'open' ? (
          <SplitPreview
            key="preview"
            side={side}
            columns={columns}
            instant={instantEnter}
            nudge={nudge}
            disabled={disabled}
            buttonRef={previewRef}
            onAdd={() => {
              clearTimers()
              focusRef.current = null
              // The pane is real now: the card goes at once, no tuck-back.
              setInstantExit(true)
              setPhase('idle')
              onAdd()
            }}
            onKeyDown={(event) => {
              if (event.key !== 'Escape') return
              event.preventDefault()
              event.stopPropagation()
              hide(true)
            }}
            onBlur={() => hide()}
          />
        ) : null}
      </AnimatePresence>
    </div>
  )
}
