import { Dialog as DialogPrimitive } from '@base-ui/react/dialog'
import {
  ChevronLeft,
  ChevronRight,
  ImageOff,
  Maximize,
  X,
  ZoomIn,
  ZoomOut,
} from '@iii-workers/icons'
import * as React from 'react'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'
import { IconButton } from './IconButton'
import {
  centred,
  clampOffset,
  clampScale,
  dataUrlBytes,
  fitScale,
  MAX_PREVIEW_BYTES,
  type PointerPoint,
  panBy,
  pinchGeometry,
  type Size,
  steppedScale,
  type ViewTransform,
  wheelDeltaPixels,
  zoomAbout,
  zoomPercent,
} from './image-viewer-math'

export interface ImageViewerProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Image source; `null`/`undefined` renders the unavailable state. */
  src?: string | null
  /** Accessible description of the picture. */
  alt: string
  /** Caption: the attachment name or the file's relative path, never a host path. */
  title?: string
  /** Secondary caption, e.g. a byte size or MIME type. */
  description?: string
  /** Why the source is unavailable, when it is. */
  unavailableReason?: string
  /** The source is still being fetched: without one it says so. */
  loading?: boolean
  /** Extra controls rendered in the toolbar before Close. */
  actions?: React.ReactNode
  /** The pictures this one is among: arrows lead to the next, past the last
      to the first. None for a picture on its own. */
  steps?: ImageViewerSteps
}

export interface ImageViewerSteps {
  /** Counted from 0. */
  index: number
  count: number
  onStep: (index: number) => void
}

type Phase =
  | { kind: 'loading' }
  | { kind: 'ready'; image: Size }
  | { kind: 'error'; message: string }
  | { kind: 'unavailable'; message: string }

type Gesture =
  | {
      kind: 'pan'
      press: { x: number; y: number }
      last: { x: number; y: number }
      moved: boolean
    }
  | {
      kind: 'pinch'
      startView: ViewTransform
      startDistance: number
      startMid: { x: number; y: number }
    }

const KEY_PAN_PX = 48
const DRAG_SLOP_PX = 3
const ANNOUNCE_DELAY_MS = 250
const FALLBACK_INTRINSIC: Size = { width: 300, height: 150 }
/** Rough height of the loading / error card the bar sits above before an image is ready. */
const STATUS_CARD_PX = 112

function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  )
}

function releasePointer(el: HTMLElement, pointerId: number): void {
  try {
    el.releasePointerCapture(pointerId)
  } catch {
    return
  }
}

function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false
  const tag = target.tagName
  return (
    tag === 'INPUT' ||
    tag === 'TEXTAREA' ||
    tag === 'SELECT' ||
    target.isContentEditable
  )
}

/** The shared full-screen image viewer; see ade/skills/design-system.md ("Overlays") for the interaction contract. */
export function ImageViewer({
  open,
  onOpenChange,
  src,
  alt,
  title,
  description,
  unavailableReason,
  loading,
  actions,
  steps,
}: ImageViewerProps) {
  const openerRef = React.useRef<HTMLElement | null>(null)
  const popupRef = React.useRef<HTMLDivElement>(null)
  React.useLayoutEffect(() => {
    if (open) {
      const active = document.activeElement
      openerRef.current = active instanceof HTMLElement ? active : null
    }
  }, [open])
  return (
    <DialogPrimitive.Root
      open={open}
      onOpenChange={(next) => onOpenChange(next)}
    >
      <DialogPrimitive.Portal>
        <PortalScope>
          <DialogPrimitive.Backdrop className="iii-ui-motion-overlay fixed inset-0 z-50 bg-scrim-strong" />
          <DialogPrimitive.Popup
            ref={popupRef}
            className="iii-ui-motion-panel fixed inset-0 z-50 flex flex-col font-sans text-ink focus-visible:outline-none"
            // The stage, not the first button, takes focus as the viewer opens;
            // the control that opened it gets focus back when it closes.
            initialFocus={() =>
              popupRef.current?.querySelector<HTMLElement>(
                '[data-image-viewer-root]',
              ) ?? null
            }
            finalFocus={() => {
              const opener = openerRef.current
              return opener?.isConnected ? opener : null
            }}
          >
            <DialogPrimitive.Title className="sr-only">
              {title ? `Image viewer: ${title}` : 'Image viewer'}
            </DialogPrimitive.Title>
            <DialogPrimitive.Description className="sr-only">
              {alt}
            </DialogPrimitive.Description>
            <Stage
              src={src ?? null}
              alt={alt}
              title={title}
              description={description}
              unavailableReason={unavailableReason}
              loading={loading}
              actions={actions}
              steps={steps}
              onClose={() => onOpenChange(false)}
            />
          </DialogPrimitive.Popup>
        </PortalScope>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}

interface StageProps {
  src: string | null
  alt: string
  title?: string
  description?: string
  unavailableReason?: string
  loading?: boolean
  actions?: React.ReactNode
  steps?: ImageViewerSteps
  onClose: () => void
}

function Stage({
  src,
  alt,
  title,
  description,
  unavailableReason,
  loading,
  actions,
  steps,
  onClose,
}: StageProps) {
  const stageRef = React.useRef<HTMLDivElement>(null)
  const imageRef = React.useRef<HTMLImageElement>(null)
  const viewRef = React.useRef<ViewTransform>(centred(1))
  const frameRef = React.useRef<number | null>(null)
  const pointersRef = React.useRef<Map<number, PointerPoint>>(new Map())
  const gestureRef = React.useRef<Gesture | null>(null)
  const loadGenerationRef = React.useRef(0)
  const [phase, setPhase] = React.useState<Phase>(() =>
    initialPhase(src, unavailableReason, loading),
  )
  const [stageSize, setStageSize] = React.useState<Size>({
    width: 0,
    height: 0,
  })
  const [scale, setScale] = React.useState(1)
  const [announced, setAnnounced] = React.useState('')
  const [animated, setAnimated] = React.useState(false)
  const [dragging, setDragging] = React.useState(false)

  const image = phase.kind === 'ready' ? phase.image : null
  const fit = image ? fitScale(image, stageSize) : 1

  const firstPhaseRef = React.useRef(true)
  React.useEffect(() => {
    if (firstPhaseRef.current) {
      firstPhaseRef.current = false
      return
    }
    loadGenerationRef.current += 1
    setPhase(initialPhase(src, unavailableReason, loading))
  }, [src, unavailableReason, loading])

  React.useLayoutEffect(() => {
    const stage = stageRef.current
    if (!stage) return
    const commit = (width: number, height: number) =>
      setStageSize((current) =>
        current.width === width && current.height === height
          ? current
          : { width, height },
      )
    commit(stage.clientWidth, stage.clientHeight)
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect
      if (rect) commit(Math.round(rect.width), Math.round(rect.height))
    })
    observer.observe(stage)
    return () => observer.disconnect()
  }, [])

  const paint = React.useCallback(() => {
    frameRef.current = null
    const el = imageRef.current
    if (!el) return
    const view = viewRef.current
    el.style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.scale})`
    setScale(view.scale)
  }, [])

  const schedulePaint = React.useCallback(() => {
    if (frameRef.current !== null) return
    frameRef.current = requestAnimationFrame(paint)
  }, [paint])

  React.useEffect(
    () => () => {
      if (frameRef.current !== null) cancelAnimationFrame(frameRef.current)
    },
    [],
  )

  React.useEffect(() => {
    if (!image) return
    const timer = window.setTimeout(
      () => setAnnounced(zoomPercent(scale)),
      ANNOUNCE_DELAY_MS,
    )
    return () => window.clearTimeout(timer)
  }, [scale, image])

  const apply = React.useCallback(
    (view: ViewTransform, animate = false) => {
      viewRef.current = view
      setAnimated(animate && !prefersReducedMotion())
      schedulePaint()
    },
    [schedulePaint],
  )

  const fitKey = image ? `${image.width}x${image.height}` : ''
  const lastFitKeyRef = React.useRef('')
  const lastFitRef = React.useRef(1)
  React.useLayoutEffect(() => {
    if (!image || stageSize.width === 0) return
    const wasAtFit = Math.abs(viewRef.current.scale - lastFitRef.current) < 1e-3
    lastFitRef.current = fit
    if (lastFitKeyRef.current === fitKey && !wasAtFit) {
      apply(clampOffset(viewRef.current, image, stageSize))
      return
    }
    lastFitKeyRef.current = fitKey
    apply(centred(fit))
  }, [image, stageSize, fit, fitKey, apply])

  const stagePoint = React.useCallback((clientX: number, clientY: number) => {
    const rect = stageRef.current?.getBoundingClientRect()
    if (!rect) return { x: 0, y: 0 }
    return {
      x: clientX - rect.left - rect.width / 2,
      y: clientY - rect.top - rect.height / 2,
    }
  }, [])

  const zoomTo = React.useCallback(
    (scale: number, focus = { x: 0, y: 0 }, animate = false) => {
      if (!image) return
      apply(
        zoomAbout(viewRef.current, scale, focus, image, stageSize, fit),
        animate,
      )
    },
    [apply, image, stageSize, fit],
  )

  const zoomStep = React.useCallback(
    (direction: 1 | -1) => {
      zoomTo(steppedScale(viewRef.current.scale, direction))
    },
    [zoomTo],
  )

  const toggleFitActual = React.useCallback(
    (focus = { x: 0, y: 0 }) => {
      const atFit = Math.abs(viewRef.current.scale - fit) < 1e-3
      zoomTo(atFit && fit < 1 ? 1 : fit, focus, true)
    },
    [fit, zoomTo],
  )

  React.useEffect(() => {
    const stage = stageRef.current
    if (!stage) return
    const onWheel = (event: WheelEvent) => {
      event.preventDefault()
      if (!image) return
      const delta = wheelDeltaPixels(
        event.deltaY,
        event.deltaMode,
        stage.clientHeight,
      )
      const factor = Math.exp(-delta * (event.ctrlKey ? 0.01 : 0.002))
      zoomTo(
        viewRef.current.scale * factor,
        stagePoint(event.clientX, event.clientY),
      )
    }
    stage.addEventListener('wheel', onWheel, { passive: false })
    return () => stage.removeEventListener('wheel', onWheel)
  }, [image, stagePoint, zoomTo])

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!image || event.button !== 0) return
    event.currentTarget.setPointerCapture(event.pointerId)
    pointersRef.current.set(event.pointerId, {
      id: event.pointerId,
      x: event.clientX,
      y: event.clientY,
    })
    const pinch = pinchGeometry([...pointersRef.current.values()])
    if (pinch) {
      gestureRef.current = {
        kind: 'pinch',
        startView: viewRef.current,
        startDistance: pinch.distance,
        startMid: stagePoint(pinch.midpoint.x, pinch.midpoint.y),
      }
      return
    }
    const point = { x: event.clientX, y: event.clientY }
    gestureRef.current = {
      kind: 'pan',
      press: point,
      last: point,
      moved: false,
    }
  }

  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const gesture = gestureRef.current
    if (!gesture || !image) return
    const point = pointersRef.current.get(event.pointerId)
    if (!point) return
    point.x = event.clientX
    point.y = event.clientY
    if (gesture.kind === 'pinch') {
      const pinch = pinchGeometry([...pointersRef.current.values()])
      if (!pinch || gesture.startDistance === 0) return
      const scale = clampScale(
        gesture.startView.scale * (pinch.distance / gesture.startDistance),
        fit,
      )
      const mid = stagePoint(pinch.midpoint.x, pinch.midpoint.y)
      const zoomed = zoomAbout(
        gesture.startView,
        scale,
        gesture.startMid,
        image,
        stageSize,
        fit,
      )
      apply(
        panBy(
          zoomed,
          mid.x - gesture.startMid.x,
          mid.y - gesture.startMid.y,
          image,
          stageSize,
        ),
      )
      return
    }
    if (!gesture.moved) {
      const travelled = Math.hypot(
        event.clientX - gesture.press.x,
        event.clientY - gesture.press.y,
      )
      if (travelled < DRAG_SLOP_PX) return
      gesture.moved = true
      setDragging(true)
    }
    const dx = event.clientX - gesture.last.x
    const dy = event.clientY - gesture.last.y
    gesture.last = { x: event.clientX, y: event.clientY }
    apply(panBy(viewRef.current, dx, dy, image, stageSize))
  }

  const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!pointersRef.current.delete(event.pointerId)) return
    releasePointer(event.currentTarget, event.pointerId)
    const gesture = gestureRef.current
    if (pointersRef.current.size === 0) {
      gestureRef.current = null
      setDragging(false)
      return
    }
    if (gesture?.kind === 'pinch' && pointersRef.current.size === 1) {
      const [remaining] = pointersRef.current.values()
      const point = { x: remaining.x, y: remaining.y }
      gestureRef.current = {
        kind: 'pan',
        press: point,
        last: point,
        moved: true,
      }
    }
  }

  const several = steps && steps.count > 1 ? steps : null
  const step = (direction: 1 | -1) =>
    several?.onStep((several.index + direction + several.count) % several.count)

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return
    if (isEditable(event.target)) return
    const sideways = { ArrowLeft: -1, ArrowRight: 1 } as const
    // A picture wider than the window is moved by the same keys.
    const wider = image && image.width * viewRef.current.scale > stageSize.width
    if (several && !wider && event.key in sideways) {
      step(sideways[event.key as keyof typeof sideways])
      event.preventDefault()
      return
    }
    if (!image) return
    switch (event.key) {
      case '+':
      case '=':
        zoomStep(1)
        break
      case '-':
      case '_':
        zoomStep(-1)
        break
      case '0':
        zoomTo(fit, { x: 0, y: 0 }, true)
        break
      case '1':
        zoomTo(1, { x: 0, y: 0 }, true)
        break
      case 'ArrowLeft':
        apply(panBy(viewRef.current, KEY_PAN_PX, 0, image, stageSize))
        break
      case 'ArrowRight':
        apply(panBy(viewRef.current, -KEY_PAN_PX, 0, image, stageSize))
        break
      case 'ArrowUp':
        apply(panBy(viewRef.current, 0, KEY_PAN_PX, image, stageSize))
        break
      case 'ArrowDown':
        apply(panBy(viewRef.current, 0, -KEY_PAN_PX, image, stageSize))
        break
      default:
        return
    }
    event.preventDefault()
  }

  const onLoad = (event: React.SyntheticEvent<HTMLImageElement>) => {
    const el = event.currentTarget
    const generation = loadGenerationRef.current
    const intrinsic =
      el.naturalWidth > 0 && el.naturalHeight > 0
        ? { width: el.naturalWidth, height: el.naturalHeight }
        : el.width > 0 && el.height > 0
          ? { width: el.width, height: el.height }
          : FALLBACK_INTRINSIC
    const decode = el.decode ? el.decode() : Promise.resolve()
    decode
      .then(() => {
        if (generation !== loadGenerationRef.current) return
        setPhase({ kind: 'ready', image: intrinsic })
      })
      .catch(() => {
        if (generation !== loadGenerationRef.current) return
        setPhase({ kind: 'error', message: 'The image could not be decoded.' })
      })
  }

  const zoomable = image !== null
  const atFit = Math.abs(scale - fit) < 1e-3
  const atActual = Math.abs(scale - 1) < 1e-3
  const pannable =
    zoomable &&
    (image.width * scale > stageSize.width ||
      image.height * scale > stageSize.height)
  // The picture's box at fit (the loading/error card's, before it is
  // known): the bar matches its width and drops to just above it.
  const frameWidth = image ? image.width * fit : 0
  const frameHeight = image ? image.height * fit : STATUS_CARD_PX
  const frameVars = {
    '--viewer-frame-w': `${Math.round(frameWidth)}px`,
    '--viewer-bar-drop': `${Math.max(0, Math.round((stageSize.height - frameHeight) / 2))}px`,
  } as React.CSSProperties

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: focusable root (tabIndex -1) that owns the viewer keys.
    <div
      data-image-viewer-root
      data-image-zoom-exempt
      tabIndex={-1}
      className="@container relative flex min-h-0 flex-1 flex-col outline-none"
      onKeyDown={onKeyDown}
    >
      {/* The caption and controls are one bar attached to the picture: as
          wide as the picture at fit (never narrower than the bar needs) and
          dropped to sit just above it, so on a large screen the name and
          Close stay next to the file instead of in the window's corners. */}
      <div
        className="relative z-10 flex shrink-0 translate-y-(--viewer-bar-drop) justify-center px-3 pt-3 pb-2 @2xl:px-4 @2xl:pt-4"
        style={frameVars}
      >
        <div
          data-image-viewer-bar
          className={cn(
            'pointer-events-auto flex w-full flex-wrap items-center rounded-md bg-panel-raised/95 shadow-floating',
            // Room for the name beside the controls, and for a few more.
            actions
              ? 'max-w-[max(var(--viewer-frame-w),36rem)]'
              : 'max-w-[max(var(--viewer-frame-w),28rem)]',
          )}
        >
          <div className="min-w-0 grow basis-48 px-3 py-2">
            <div className="truncate font-sans text-body font-medium text-ink">
              {title ?? 'Image'}
              {several ? (
                <span className="text-ink-faint tabular-nums">
                  {` (${several.index + 1}/${several.count})`}
                </span>
              ) : null}
            </div>
            {description || image ? (
              <div className="truncate font-mono text-meta text-ink-faint tabular-nums">
                {[
                  image ? `${image.width} × ${image.height}` : null,
                  description,
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </div>
            ) : null}
          </div>
          {/* viewport: phone chrome — the 44px touch targets below */}
          <div className="ml-auto flex shrink-0 items-center gap-0.5 p-1">
            <ImageViewerAction
              label="Zoom out"
              tooltip="Zoom out (-)"
              disabled={!zoomable}
              onClick={() => zoomStep(-1)}
            >
              <ZoomOut aria-hidden />
            </ImageViewerAction>
            <output
              aria-live="off"
              aria-label="Zoom"
              className="min-w-[3.5rem] text-center font-mono text-xs text-ink tabular-nums"
            >
              {zoomable ? zoomPercent(scale) : '–'}
            </output>
            <span role="status" aria-live="polite" className="sr-only">
              {zoomable ? `Zoom ${announced}` : ''}
            </span>
            <ImageViewerAction
              label="Zoom in"
              tooltip="Zoom in (+)"
              disabled={!zoomable}
              onClick={() => zoomStep(1)}
            >
              <ZoomIn aria-hidden />
            </ImageViewerAction>
            <ImageViewerAction
              label="Fit to screen"
              tooltip="Fit to screen (0)"
              disabled={!zoomable}
              aria-pressed={zoomable && atFit}
              onClick={() => zoomTo(fit, { x: 0, y: 0 }, true)}
              className={cn(
                zoomable && atFit && 'bg-surface-selected text-ink',
              )}
            >
              <Maximize aria-hidden />
            </ImageViewerAction>
            <ImageViewerAction
              label="Actual size"
              tooltip="Actual size (1)"
              disabled={!zoomable}
              aria-pressed={zoomable && atActual}
              onClick={() => zoomTo(1, { x: 0, y: 0 }, true)}
              className={cn(
                'font-mono text-meta font-semibold tracking-tight',
                zoomable && atActual && 'bg-surface-selected text-ink',
              )}
            >
              <span aria-hidden>1:1</span>
            </ImageViewerAction>
            {actions}
            <ImageViewerAction
              label="Close"
              tooltip="Close (Esc)"
              onClick={onClose}
            >
              <X aria-hidden />
            </ImageViewerAction>
          </div>
        </div>
      </div>

      {several ? (
        <>
          <span role="status" className="sr-only">
            {`${title ?? 'Image'}, ${several.index + 1} of ${several.count}`}
          </span>
          <StepButton side="left" onClick={() => step(-1)} />
          <StepButton side="right" onClick={() => step(1)} />
        </>
      ) : null}

      {/* biome-ignore lint/a11y/noStaticElementInteractions: pointer surface; the keyboard lives on the root above. */}
      <div
        ref={stageRef}
        data-image-viewer-stage
        className={cn(
          'relative flex min-h-0 flex-1 select-none items-center justify-center overflow-hidden',
          zoomable && (pannable || dragging)
            ? dragging
              ? 'cursor-grabbing'
              : 'cursor-grab'
            : 'cursor-default',
        )}
        style={{ touchAction: 'none' }}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onDoubleClick={(event) => {
          if (!image) return
          toggleFitActual(stagePoint(event.clientX, event.clientY))
        }}
      >
        {src && phase.kind !== 'unavailable' ? (
          <img
            ref={imageRef}
            src={src}
            alt={alt}
            draggable={false}
            onLoad={onLoad}
            onError={() =>
              setPhase({
                kind: 'error',
                message: 'The image could not be loaded.',
              })
            }
            // Paint transparent pixels (Mermaid SVGs, PNG diagrams) on the
            // theme surface they were rendered for, not on the black scrim:
            // light-theme diagrams draw dark strokes and text.
            className={cn(
              'outline -outline-offset-1 outline-foreground/10',
              'max-w-none shrink-0 origin-center select-none bg-bg',
              phase.kind === 'ready' ? 'opacity-100' : 'opacity-0',
              animated &&
                'transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard)',
            )}
            style={{ willChange: 'transform' }}
            onTransitionEnd={() => setAnimated(false)}
          />
        ) : null}
        {phase.kind === 'loading' ? (
          <div
            role="status"
            className="absolute rounded-md bg-panel-raised/95 px-3 py-2 font-sans text-xs text-ink-faint shadow-floating"
          >
            Loading image…
          </div>
        ) : null}
        {phase.kind === 'error' || phase.kind === 'unavailable' ? (
          <div
            role="status"
            className="absolute flex max-w-sm flex-col items-center gap-2 rounded-md bg-panel-raised px-5 py-4 text-center shadow-floating"
          >
            <ImageOff aria-hidden className="size-5 text-ink-faint" />
            <div className="font-sans text-body font-medium text-ink">
              {phase.kind === 'error'
                ? 'Cannot show this image'
                : 'Image not available'}
            </div>
            <div className="font-sans text-xs text-ink-faint">
              {phase.message}
            </div>
          </div>
        ) : null}
      </div>
    </div>
  )
}

/** A control in the viewer's bar, the caller's in `actions` too. */
export function ImageViewerAction({
  className,
  ...props
}: React.ComponentProps<typeof IconButton>) {
  return (
    <IconButton
      className={cn('size-11 sm:size-[30px]', className)}
      {...props}
    />
  )
}

function StepButton({
  side,
  onClick,
}: {
  side: 'left' | 'right'
  onClick: () => void
}) {
  const label = side === 'left' ? 'Previous picture' : 'Next picture'
  return (
    <IconButton
      label={label}
      tooltip={`${label} (${side === 'left' ? '←' : '→'})`}
      onClick={onClick}
      className={cn(
        'absolute bottom-3 z-10 size-11 bg-panel-raised/95 shadow-floating @2xl:top-1/2 @2xl:bottom-auto @2xl:-translate-y-1/2',
        side === 'left' ? 'left-3' : 'right-3',
      )}
    >
      {side === 'left' ? (
        <ChevronLeft aria-hidden />
      ) : (
        <ChevronRight aria-hidden />
      )}
    </IconButton>
  )
}

function initialPhase(
  src: string | null,
  unavailableReason?: string,
  loading?: boolean,
): Phase {
  if (!src && loading) return { kind: 'loading' }
  if (!src) {
    return {
      kind: 'unavailable',
      message:
        unavailableReason ?? 'The image bytes were not kept with this item.',
    }
  }
  const bytes = dataUrlBytes(src)
  if (bytes !== null && bytes > MAX_PREVIEW_BYTES) {
    return {
      kind: 'unavailable',
      message: `This image is ${(bytes / (1024 * 1024)).toFixed(0)} MB, above the ${MAX_PREVIEW_BYTES / (1024 * 1024)} MB preview limit.`,
    }
  }
  return { kind: 'loading' }
}

export interface ImageThumbnailButtonProps
  extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'title'> {
  /** What opens: the viewer's caption. */
  title: string
}

/** The opener: a button around a thumbnail, with the zoom cursor and a name. */
export const ImageThumbnailButton = React.forwardRef<
  HTMLButtonElement,
  ImageThumbnailButtonProps
>(({ title, className, children, ...props }, ref) => (
  <button
    ref={ref}
    type="button"
    aria-label={`View ${title}`}
    className={cn(
      'iii-ui-motion-control inline-flex cursor-zoom-in items-center justify-center rounded-xs focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
      className,
    )}
    {...props}
  >
    {children}
  </button>
))
ImageThumbnailButton.displayName = 'ImageThumbnailButton'

/** Open/close state plus the opener wiring for one image. */
export function useImageViewer(): {
  open: boolean
  setOpen: (open: boolean) => void
  show: () => void
} {
  const [open, setOpen] = React.useState(false)
  const show = React.useCallback(() => setOpen(true), [])
  return { open, setOpen, show }
}
