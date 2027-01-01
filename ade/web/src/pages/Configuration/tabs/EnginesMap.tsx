import { Maximize, Minus, Plus } from '@iii-workers/icons'
import {
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
} from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { SearchField } from '@/components/ui/SearchField'
import {
  fitMap,
  layoutMap,
  type MapEngine,
  type MapLayout,
  type MapRect,
  type MapState,
  type MapView,
  mapCanvasHeight,
  mapFolds,
  mapLayoutWidth,
  mapShapeKey,
  READ_SCALE,
  searchMap,
  zoomMap,
} from '@/lib/engines-map'
import { cn } from '@/lib/utils'
import { EnginesMapScene, WIRE } from './EnginesMapScene'
import './EnginesMap.css'

/*
 * After T3 Code's `EnvironmentsMap`
 * (`apps/web/src/components/settings/EnvironmentsMap.tsx`): the same canvas,
 * keys and search, without what makes and shows links between machines.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

/** A tall map grows to this, then the fit shrinks it or it is panned. */
const HEIGHT = {
  min: 180,
  // A finger scrolls the page, not the map: nothing may lie below its edge.
  max:
    typeof window !== 'undefined' &&
    window.matchMedia?.('(pointer: coarse)').matches
      ? Number.POSITIVE_INFINITY
      : 720,
}

/** A view that isn't the fit: panned, zoomed, or kept while a fold opened. */
interface Held {
  /** The engines it was set on: it holds while they stay the same. */
  key: string
  view: MapView
  height: number
  /** Kept by opening a fold: what closing it returns to. `null` is the fit. */
  undo?: Held | null
}

const LEGEND: [MapState, string][] = [
  ['in-use', 'This tab'],
  ['reachable', 'Reachable'],
  ['failed', 'Can’t be used'],
]

export function EnginesMap({
  engines,
  states,
  selected,
  onSelect,
  onShowList,
  children,
}: {
  engines: readonly MapEngine[]
  /** Each engine's state in a word or two, by id. */
  states: ReadonlyMap<string, string>
  selected: string | null
  onSelect: (id: string | null) => void
  /** To an engine's row in the list. */
  onShowList: (id: string) => void
  /** The selected engine's details, under the map. */
  children?: ReactNode
}) {
  const canvas = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState<number | null>(null)
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set())
  const [held, setHeld] = useState<Held | null>(null)
  /** Whether the view eases to its next place; a drag or pinch doesn't. */
  const [glide, setGlide] = useState(false)
  const [dragging, setDragging] = useState(false)
  const [query, setQuery] = useState('')

  const folds = mapFolds(engines, open)
  // One that dissolved while it was open doesn't come back open.
  const still = [...open].filter((id) => folds.some((fold) => fold.id === id))
  if (still.length < open.size) setOpen(new Set(still))
  const shape = mapShapeKey(engines, folds)
  const layoutWidth = width === null ? undefined : mapLayoutWidth(width)
  // Only a new shape lays the map out again: a changed state moves nothing.
  // biome-ignore lint/correctness/useExhaustiveDependencies: shape is what the layout reads of engines and folds
  const layout = useMemo(
    () => layoutMap(engines, folds, layoutWidth),
    [shape, layoutWidth],
  )
  // Opening a fold is no other map: a held view stays. Another engine, or
  // another width, is, and drops it for good.
  const key = `${layoutWidth} ${mapShapeKey(
    engines,
    folds.map((fold) => ({ ...fold, expanded: false })),
  )}`
  if (held !== null && held.key !== key) setHeld(null)
  const mine = held?.key === key ? held : null
  const size =
    width === null
      ? null
      : {
          width,
          height: mine?.height ?? mapCanvasHeight(layout, width, HEIGHT),
        }
  const view = mine?.view ?? (size && fitMap(layout, size))

  const hold = (next: MapView, eased: boolean) => {
    if (!size) return
    setGlide(eased)
    setHeld({ key, view: next, height: size.height })
  }
  const zoom = (
    factor: number,
    at?: { x: number; y: number },
    eased = true,
  ) => {
    if (!view || !size) return
    hold(
      zoomMap(
        view,
        factor,
        at ?? { x: size.width / 2, y: size.height / 2 },
        fitMap(layout, size).scale,
      ),
      eased,
    )
  }
  const showAll = () => {
    setGlide(true)
    setHeld(null)
  }
  const center = (rect: MapRect, scale: number) => {
    if (!size) return
    hold(
      {
        scale,
        x: size.width / 2 - (rect.x + rect.width / 2) * scale,
        y: size.height / 2 - (rect.y + rect.height / 2) * scale,
      },
      true,
    )
  }

  const onWheel = useEffectEvent((event: WheelEvent) => {
    // Plain scrolling stays the page's; a pinch or Ctrl/Cmd + wheel zooms.
    if (!event.ctrlKey && !event.metaKey) return
    event.preventDefault()
    const box = canvas.current?.getBoundingClientRect()
    if (!box) return
    zoom(
      Math.exp(-event.deltaY * 0.01),
      { x: event.clientX - box.left, y: event.clientY - box.top },
      false,
    )
  })
  useEffect(() => {
    const node = canvas.current
    if (!node) return
    setWidth(node.clientWidth || null)
    const observer = new ResizeObserver(([entry]) =>
      setWidth(entry.contentRect.width || null),
    )
    observer.observe(node)
    // React's own wheel listener is passive: it can't stop the page's zoom.
    node.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      observer.disconnect()
      node.removeEventListener('wheel', onWheel)
    }
  }, [])

  const reveal = (rect: MapRect) => {
    if (!view || !size || quiet.current) return
    const left = rect.x * view.scale + view.x
    const top = rect.y * view.scale + view.y
    const inside =
      left >= 0 &&
      top >= 0 &&
      left + rect.width * view.scale <= size.width &&
      top + rect.height * view.scale <= size.height
    if (!inside) center(rect, view.scale)
  }

  const toggleFold = (id: string) => {
    if (!view || !size) return
    const next = new Set(open)
    const opened = !next.delete(id)
    if (opened) next.add(id)
    setOpen(next)
    setGlide(true)
    if (next.size === 0 && mine?.undo !== undefined) {
      // Nothing moved the view since it opened: back to how it was.
      setHeld(mine.undo)
      return
    }
    // The view stays, so the card stays under the pointer. The canvas makes
    // room for what opened, up to its bound, and gives it back.
    const after = layoutMap(engines, mapFolds(engines, next), layoutWidth)
    const end = Math.ceil(view.y + after.height * view.scale + 16)
    const height = Math.max(
      HEIGHT.min,
      Math.min(
        HEIGHT.max,
        opened ? Math.max(size.height, end) : Math.min(size.height, end),
      ),
    )
    // Past the bound it moves up by what is missing, its card still in view.
    let y = view.y
    const fold = opened ? after.folds.get(id) : undefined
    if (fold?.tray) {
      const below =
        (fold.tray.y + fold.tray.height) * view.scale + y + 16 - height
      const above = fold.face.y * view.scale + y - 16
      y -= Math.max(0, Math.min(below, above))
    }
    setHeld({
      key,
      view: { ...view, y },
      height,
      // The first fold to open knows the view to return to.
      undo: opened && !folds.some((f) => f.expanded) ? mine : mine?.undo,
    })
  }

  const found = searchMap(engines, query)
  const matches = query.trim() === '' ? null : new Set(found)
  /** Focus an engine's card, or the fold it is in, without moving the view. */
  const quiet = useRef(false)
  const focusCard = (id: string) => {
    const at = layout.nodes.has(id)
      ? id
      : folds.find((fold) => fold.memberIds.includes(id))?.id
    if (!at) return
    quiet.current = true
    canvas.current
      ?.querySelector<HTMLElement>(`[data-map-node="${CSS.escape(at)}"]`)
      ?.focus({ preventScroll: true })
    quiet.current = false
  }
  const goToFirst = () => {
    const first = found[0]
    if (!first) return
    onSelect(first)
    const fold = folds.find((f) => f.memberIds.includes(first))
    const rect =
      layout.nodes.get(first) ?? (fold && layout.folds.get(fold.id)?.face)
    if (!rect) return
    center(rect, Math.max(view?.scale ?? 1, READ_SCALE))
    focusCard(first)
  }

  const drag = useRef<{
    pointer: number
    x: number
    y: number
    from: MapView
    layout: MapLayout
    moved: boolean
  } | null>(null)
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    // One pointer owns a drag: a second finger neither restarts nor ends it.
    if (event.button !== 0 || !view || drag.current) return
    if ((event.target as Element).closest('[data-map-node]')) return
    drag.current = {
      pointer: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      from: view,
      layout,
      moved: false,
    }
    event.currentTarget.setPointerCapture(event.pointerId)
  }
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const now = drag.current
    if (!now || now.pointer !== event.pointerId) return
    if (now.layout !== layout) {
      // Laid out again meanwhile: the view it started from is gone.
      drag.current = null
      setDragging(false)
      return
    }
    const dx = event.clientX - now.x
    const dy = event.clientY - now.y
    if (!now.moved && Math.hypot(dx, dy) < 4) return
    now.moved = true
    setDragging(true)
    hold({ ...now.from, x: now.from.x + dx, y: now.from.y + dy }, false)
  }
  const endDrag = (event: PointerEvent<HTMLDivElement>, cancelled: boolean) => {
    const now = drag.current
    if (!now || now.pointer !== event.pointerId) return
    drag.current = null
    setDragging(false)
    if (!cancelled && !now.moved) onSelect(null)
  }

  // A dialog closes on Escape before React hears of it. While details are open
  // the key is theirs, and it is claimed on the window, as `SearchField` does.
  const root = useRef<HTMLDivElement>(null)
  const onEscape = useEffectEvent((event: globalThis.KeyboardEvent) => {
    const target = event.target
    if (event.key !== 'Escape' || selected === null) return
    if (!(target instanceof Element)) return
    // On the body is where the keyboard falls when its control went away.
    if (target !== document.body && !root.current?.contains(target)) return
    if (target instanceof HTMLInputElement) return
    event.preventDefault()
    event.stopPropagation()
    focusCard(selected)
    onSelect(null)
  })
  useEffect(() => {
    window.addEventListener('keydown', onEscape, true)
    return () => window.removeEventListener('keydown', onEscape, true)
  }, [])

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return
    if (event.key === '+' || event.key === '=') zoom(1.25)
    else if (event.key === '-') zoom(0.8)
    else if (event.key === '0') showAll()
    else return
    event.preventDefault()
  }

  return (
    <div
      ref={root}
      // A press on its text or its canvas keeps the keys here.
      tabIndex={-1}
      data-engines-map
      className="engines-map overflow-clip outline-none rounded-xl border border-border bg-card"
    >
      <div className="flex items-center gap-3 border-b border-border px-2 py-1.5">
        <SearchField
          value={query}
          onChange={setQuery}
          placeholder="Find an engine"
          aria-label="Find an engine on the map"
          className="w-52"
          onKeyDown={(event) => {
            // An Enter that ends a composition isn't a search.
            if (event.key !== 'Enter' || event.nativeEvent.isComposing) return
            event.preventDefault()
            goToFirst()
          }}
        />
        <p role="status" className="min-w-0 text-xs text-muted-foreground">
          {matches === null
            ? null
            : found.length === 0
              ? 'No engine by that name'
              : found.length === 1
                ? '1 match'
                : `${found.length} matches`}
        </p>
      </div>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: the canvas pans; every engine on it is a button */}
      <div
        ref={canvas}
        tabIndex={-1}
        data-dragging={dragging || undefined}
        data-glide={glide || undefined}
        data-held={mine !== null || undefined}
        style={
          view && size
            ? ({
                '--map-h': `${size.height}px`,
                '--map-x': `${view.x}px`,
                '--map-y': `${view.y}px`,
                '--map-s': view.scale,
                '--map-dot': `${24 * view.scale}px`,
              } as CSSProperties)
            : undefined
        }
        className="engines-map-canvas relative h-(--map-h) min-h-45 cursor-grab touch-pan-y overflow-clip outline-none data-held:touch-none bg-background select-none data-dragging:cursor-grabbing"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={(event) => endDrag(event, false)}
        onPointerCancel={(event) => endDrag(event, true)}
        onLostPointerCapture={(event) => endDrag(event, true)}
        // Safari focuses no clicked button, and the keys would miss the map.
        onClick={(event) =>
          (event.target as Element)
            .closest<HTMLElement>('button[data-map-node]')
            ?.focus({ preventScroll: true })
        }
        onKeyDown={onKeyDown}
      >
        {view ? (
          <div
            data-map-scene
            className="engines-map-scene absolute top-0 left-0 origin-top-left"
          >
            <EnginesMapScene
              engines={engines}
              folds={folds}
              layout={layout}
              states={states}
              selected={selected}
              matches={matches}
              onSelect={onSelect}
              onToggleFold={toggleFold}
              onReveal={reveal}
              onShowList={onShowList}
            />
          </div>
        ) : null}
      </div>
      <div className="flex items-center justify-between gap-3 border-t border-border px-3 py-1">
        <ul
          aria-label="How to read the lines"
          className="flex min-w-0 items-center gap-x-3 overflow-clip text-meta whitespace-nowrap text-muted-foreground"
        >
          {LEGEND.map(([state, label]) => (
            <li key={state} className="flex items-center gap-1.5">
              <svg
                aria-hidden="true"
                viewBox="0 0 18 4"
                className={cn('h-1 w-4.5', WIRE[state].wire)}
              >
                <path
                  d="M0 2H18"
                  stroke="currentColor"
                  strokeWidth={WIRE[state].width + 0.25}
                  strokeDasharray={WIRE[state].dash}
                />
              </svg>
              {label}
            </li>
          ))}
        </ul>
        <div className="flex shrink-0 items-center gap-0.5">
          <IconButton label="Zoom out" size="sm" onClick={() => zoom(0.8)}>
            <Minus aria-hidden />
          </IconButton>
          <IconButton label="Zoom in" size="sm" onClick={() => zoom(1.25)}>
            <Plus aria-hidden />
          </IconButton>
          <IconButton
            label="Fit the map"
            size="sm"
            disabled={!mine}
            onClick={() => {
              showAll()
              // The button switches itself off, and the keyboard with it.
              canvas.current?.focus({ preventScroll: true })
            }}
          >
            <Maximize aria-hidden />
          </IconButton>
        </div>
      </div>
      {children}
    </div>
  )
}
