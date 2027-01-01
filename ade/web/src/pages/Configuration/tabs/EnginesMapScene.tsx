import { ChevronDown, ChevronUp, Globe } from '@iii-workers/icons'
import {
  type CSSProperties,
  type FocusEvent,
  type KeyboardEvent,
  useEffect,
  useRef,
  useState,
} from 'react'
import { MachineIcon } from '@/components/engine/MachineIcon'
import { Pressable } from '@/components/ui/Pressable'
import { ENGINE_WAY_LABEL } from '@/lib/engine-way'
import {
  foldMoreId,
  MAP_BROWSER_ID,
  type MapDirection,
  type MapEngine,
  type MapFold,
  type MapFoldGroup,
  type MapLayout,
  type MapRect,
  type MapState,
  mapFocusRects,
  nextOnMap,
} from '@/lib/engines-map'
import { cn } from '@/lib/utils'

/*
 * What stands on the map, after T3 Code's `FleetScene`
 * (`apps/web/src/components/settings/EnvironmentsMap.tsx`), without the links
 * between machines.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

/** How each state is drawn: the engine in use stands out, the rest stay quiet. */
export const WIRE: Record<
  MapState,
  { wire: string; width: number; dash?: string; pill: string }
> = {
  'in-use': {
    wire: 'text-ok',
    width: 1.75,
    pill: 'border-ok/70 font-medium text-foreground',
  },
  reachable: {
    wire: 'text-muted-foreground/60',
    width: 1,
    pill: 'border-border',
  },
  checking: {
    wire: 'text-warn',
    width: 1,
    dash: '1 4',
    pill: 'border-warn/60',
  },
  failed: {
    wire: 'text-destructive/80',
    width: 1,
    dash: '4 4',
    pill: 'border-dashed border-destructive/60',
  },
  idle: {
    wire: 'text-muted-foreground/40',
    width: 1,
    dash: '4 4',
    pill: 'border-dashed',
  },
}

const FOLD_LABEL: Record<MapFoldGroup, string> = {
  failed: 'Can’t be used',
  off: 'Switched off',
}

const ARROW: Record<string, MapDirection> = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
}

const PLACED = 'absolute top-(--y) left-(--x) h-(--h) w-(--w)'
/** Where a card stands, for `PLACED`. */
const place = (rect: MapRect) => ({
  style: {
    '--x': `${rect.x}px`,
    '--y': `${rect.y}px`,
    '--w': `${rect.width}px`,
    '--h': `${rect.height}px`,
  } as CSSProperties,
})

/** What an opened fold adds fades in while the canvas makes room for it. */
const APPEAR =
  'transition-opacity duration-200 ease-out starting:opacity-0 motion-reduce:transition-none'

export function EnginesMapScene({
  engines,
  folds,
  layout,
  states,
  selected,
  matches,
  onSelect,
  onToggleFold,
  onReveal,
  onShowList,
}: {
  engines: readonly MapEngine[]
  folds: readonly MapFold[]
  layout: MapLayout
  /** Each engine's state in a word or two, by id. */
  states: ReadonlyMap<string, string>
  selected: string | null
  /** The engines a search names; the rest step back. */
  matches: ReadonlySet<string> | null
  onSelect: (id: string | null) => void
  onToggleFold: (id: string) => void
  onReveal: (rect: MapRect) => void
  /** To an engine's row in the list. */
  onShowList: (id: string) => void
}) {
  const [hover, setHover] = useState<string | null>(null)
  const [roving, setRoving] = useState(MAP_BROWSER_ID)
  const rects = mapFocusRects(layout)
  const tabStop = rects.has(roving) ? roving : MAP_BROWSER_ID
  // This browser reaches all of them: pointing at it puts nothing back.
  const focus =
    hover === null || hover === MAP_BROWSER_ID || !rects.has(hover)
      ? null
      : hover
  // The card with the keyboard can fold away: the keyboard goes to its fold.
  const root = useRef<HTMLDivElement>(null)
  const focused = useRef<string | null>(null)
  useEffect(() => {
    const id = focused.current
    if (id === null || mapFocusRects(layout).has(id)) return
    focused.current = null
    if (document.activeElement !== document.body) return
    const fold = folds.find(
      (f) => f.memberIds.includes(id) || foldMoreId(f.id) === id,
    )
    root.current
      ?.querySelector<HTMLElement>(
        `[data-map-node="${CSS.escape(fold?.id ?? MAP_BROWSER_ID)}"]`,
      )
      ?.focus({ preventScroll: true })
  }, [layout, folds])
  /** A search says which engines count; else what the pointer is on, and the
   *  engine in the details never steps back. */
  const lit = (ids: readonly string[]) =>
    matches !== null
      ? ids.some((id) => matches.has(id))
      : focus === null ||
        ids.includes(focus) ||
        (selected !== null && ids.includes(selected))
  const fade = (dimmed: boolean, amount = 'opacity-40') =>
    cn(
      'transition-opacity duration-150 motion-reduce:transition-none',
      dimmed && `${amount} forced-colors:opacity-60`,
    )

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return
    const direction = ARROW[event.key]
    const from = (event.target as HTMLElement).closest<HTMLElement>(
      '[data-map-node]',
    )?.dataset.mapNode
    if (!direction || !from) return
    event.preventDefault()
    const next = nextOnMap(rects, from, direction)
    const rect = next === null ? undefined : rects.get(next)
    if (next === null || !rect) return
    event.currentTarget
      .querySelector<HTMLElement>(`[data-map-node="${CSS.escape(next)}"]`)
      ?.focus({ preventScroll: true })
    onReveal(rect)
  }

  const item = (id: string, rect: MapRect) => ({
    'data-map-node': id,
    tabIndex: id === tabStop ? 0 : -1,
    ...place(rect),
    onPointerEnter: () => setHover(id),
    onPointerLeave: () => setHover(null),
    onBlur: () => {
      focused.current = null
      setHover(null)
    },
    onFocus: (event: FocusEvent<HTMLElement>) => {
      focused.current = id
      setRoving(id)
      if (!event.currentTarget.matches(':focus-visible')) return
      setHover(id)
      // Tabbing back in can land on a card panned out of view.
      onReveal(rect)
    },
  })

  const browser = layout.nodes.get(MAP_BROWSER_ID)
  return (
    // biome-ignore lint/a11y/useSemanticElements: a map is no fieldset
    <div
      ref={root}
      role="group"
      aria-label="Map of your engines"
      aria-description="Arrow keys move between engines. Enter opens an engine’s details. Plus and minus zoom, zero fits the map."
      onKeyDown={onKeyDown}
    >
      <svg
        width={layout.width}
        height={layout.height}
        className="absolute top-0 left-0 overflow-visible"
        fill="none"
        strokeLinecap="round"
        aria-hidden="true"
      >
        {engines.map((engine) => {
          const wire = layout.wires.get(engine.id)
          if (!wire) return null
          const style = WIRE[engine.state]
          return (
            <path
              key={engine.id}
              d={wire.d}
              stroke="currentColor"
              strokeWidth={style.width}
              strokeDasharray={style.dash}
              className={cn(style.wire, fade(!lit([engine.id]), 'opacity-25'))}
            />
          )
        })}
        {folds.map((fold) => (
          <path
            key={fold.id}
            d={layout.folds.get(fold.id)?.d}
            stroke="currentColor"
            strokeWidth={WIRE.idle.width}
            strokeDasharray={WIRE.idle.dash}
            className={cn(
              WIRE.idle.wire,
              fade(!lit([fold.id, ...fold.memberIds]), 'opacity-25'),
            )}
          />
        ))}
      </svg>
      {browser ? (
        <Pressable
          {...item(MAP_BROWSER_ID, browser)}
          className={cn(
            PLACED,
            'engines-map-card flex items-center gap-2 rounded-lg border border-border bg-card px-3 text-left',
          )}
          onClick={() => onSelect(null)}
        >
          <Globe className="size-4 shrink-0 text-muted-foreground" />
          <span className="truncate text-xs font-medium text-foreground">
            This browser
          </span>
        </Pressable>
      ) : null}
      {engines.map((engine) => {
        const wire = layout.wires.get(engine.id)
        if (!wire) return null
        const on = lit([engine.id])
        return (
          <span
            key={engine.id}
            aria-hidden
            {...place(wire.pill)}
            className={cn(
              PLACED,
              'flex items-center justify-center rounded-full border bg-background px-1.5 text-meta leading-none text-muted-foreground transition-colors duration-150 motion-reduce:transition-none',
              // The name covers its wire, so it steps back in colour, not in
              // opacity.
              on
                ? WIRE[engine.state].pill
                : 'border-border/50 text-muted-foreground/45',
            )}
          >
            <span className="truncate">{ENGINE_WAY_LABEL[engine.way]}</span>
          </span>
        )
      })}
      {folds.map((fold) => {
        const geometry = layout.folds.get(fold.id)
        if (!geometry) return null
        const { face, tray, more } = geometry
        const count = fold.memberIds.length
        const Chevron = fold.expanded ? ChevronUp : ChevronDown
        // One of its engines is in the details but not on the map.
        const holds =
          selected !== null &&
          !layout.nodes.has(selected) &&
          fold.memberIds.includes(selected)
        return (
          <div
            key={fold.id}
            className={fade(!lit([fold.id, ...fold.memberIds]))}
          >
            {tray ? (
              <div
                aria-hidden
                {...place(tray)}
                className={cn(
                  PLACED,
                  APPEAR,
                  'rounded-xl border border-border/70 bg-foreground/3',
                )}
              />
            ) : (
              <div
                aria-hidden
                {...place({ ...face, x: face.x + 8, y: face.y - 8 })}
                className={cn(
                  PLACED,
                  'rounded-lg border border-border bg-card',
                )}
              />
            )}
            <Pressable
              {...item(fold.id, face)}
              data-holds={holds || undefined}
              aria-expanded={fold.expanded}
              aria-label={`${count} engines: ${FOLD_LABEL[fold.group]}`}
              className={cn(
                PLACED,
                'engines-map-card flex items-center gap-1.5 rounded-lg border border-dashed border-foreground/25 bg-card px-2.5 text-left hover:border-foreground/50',
                holds && 'ring-2 ring-primary ring-inset',
              )}
              onClick={() => onToggleFold(fold.id)}
            >
              <span className="min-w-0 flex-1 truncate text-xs font-medium text-foreground">
                {FOLD_LABEL[fold.group]}
              </span>
              <span className="rounded-full bg-muted px-1.5 text-meta text-muted-foreground tabular-nums">
                {count}
              </span>
              <Chevron className="size-3.5 shrink-0 text-muted-foreground" />
            </Pressable>
            {more ? (
              <Pressable
                {...item(foldMoreId(fold.id), more)}
                className={cn(
                  PLACED,
                  APPEAR,
                  'engines-map-card flex items-center rounded-md border border-dashed border-border px-2 text-meta text-muted-foreground hover:text-foreground',
                )}
                onClick={() => onShowList(fold.memberIds[fold.shownIds.length])}
              >
                {count - fold.shownIds.length} more in the list
              </Pressable>
            ) : null}
          </div>
        )
      })}
      {engines.map((engine) => {
        const rect = layout.nodes.get(engine.id)
        if (!rect) return null
        const state = states.get(engine.id) ?? ''
        const fold = folds.find((f) => f.memberIds.includes(engine.id))
        const inFold = fold !== undefined
        // Pointing at an open fold points at what is in it.
        const on =
          lit([engine.id]) ||
          (matches === null && fold !== undefined && focus === fold.id)
        return (
          <Pressable
            key={engine.id}
            {...item(engine.id, rect)}
            aria-pressed={selected === engine.id}
            aria-label={`${engine.label}, ${state}, ${ENGINE_WAY_LABEL[engine.way]}`}
            className={cn(
              PLACED,
              'engines-map-card flex items-center gap-2 border bg-card text-left hover:border-foreground/40 aria-pressed:ring-2 aria-pressed:ring-primary aria-pressed:ring-inset',
              inFold ? 'rounded-md px-2' : 'rounded-lg px-3',
              engine.state === 'in-use' ? 'border-ok/60' : 'border-border',
              engine.state === 'failed' && 'border-destructive/50',
              engine.off && 'border-dashed',
              inFold && APPEAR,
              fade(!on),
            )}
            onClick={() => onSelect(selected === engine.id ? null : engine.id)}
          >
            <MachineIcon
              kind={engine.icon}
              className={cn(
                'shrink-0 text-muted-foreground',
                inFold ? 'size-3' : 'size-4',
              )}
            />
            <span className="min-w-0 flex-1">
              <span
                dir="auto"
                className={cn(
                  'text-xs text-foreground',
                  inFold
                    ? 'block truncate'
                    : 'line-clamp-2 font-medium wrap-anywhere',
                )}
              >
                {engine.label}
              </span>
              {inFold ? null : (
                <span
                  className={cn(
                    'block truncate text-meta text-muted-foreground',
                    engine.state === 'failed' && 'text-destructive-ink',
                  )}
                >
                  {state}
                </span>
              )}
            </span>
          </Pressable>
        )
      })}
    </div>
  )
}
