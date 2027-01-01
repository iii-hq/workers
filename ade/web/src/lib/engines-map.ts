/**
 * The map of engines without any drawing: which cards there are, where they
 * stand and how the view moves over them.
 *
 * Cut from T3 Code's `packages/client-runtime/src/environmentsMap.ts`, with
 * its measures. T3's also draws the links between machines and the machines
 * behind them; engines have no links, so this has its first two columns.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

import type { EngineWay } from './engine-way'
import type { MachineKind } from './machine-kind'

/** The card for this browser, where every line starts. */
export const MAP_BROWSER_ID = 'browser'

/** How an engine is doing, as its line shows it. */
export type MapState =
  /** This tab's. */
  | 'in-use'
  | 'reachable'
  | 'checking'
  | 'failed'
  /** Not known, or switched off. */
  | 'idle'

export interface MapEngine {
  id: string
  label: string
  icon: MachineKind
  way: EngineWay
  state: MapState
  /** This tab's: always a card of its own. */
  current: boolean
  off: boolean
  /** Its last answer was no use, also while it is asked again. */
  failed: boolean
}

/** Why engines are folded into one card. */
export type MapFoldGroup = 'failed' | 'off'

export interface MapFold {
  id: `fold:${MapFoldGroup}`
  group: MapFoldGroup
  /** In name order. */
  memberIds: readonly string[]
  expanded: boolean
  /** What an open one draws; the rest are in the list only. */
  shownIds: readonly string[]
}

export interface MapRect {
  x: number
  y: number
  width: number
  height: number
}

export interface MapWire {
  /** From this browser to the card. */
  d: string
  /** Where the way is named, on the wire just before the card. */
  pill: MapRect
}

export interface MapFoldGeometry {
  /** The card. Opening the fold leaves it where it is. */
  face: MapRect
  d: string
  /** The panel an open one draws its engines in, below its card. */
  tray: MapRect | null
  /** In an open one, the card for the engines it does not draw. */
  more: MapRect | null
}

export interface MapLayout {
  /** Every engine drawn on its own, and this browser. */
  nodes: ReadonlyMap<string, MapRect>
  folds: ReadonlyMap<string, MapFoldGeometry>
  wires: ReadonlyMap<string, MapWire>
  width: number
  height: number
}

const nameOrder = new Intl.Collator('en', {
  numeric: true,
  sensitivity: 'base',
})

/** Engines fold only once there are more than this many. */
const FOLD_OVER = 12
/** A fold needs at least this many; fewer stay as cards. */
const FOLD_MIN = 3
/** An open fold draws this many at most, then one card for the rest. */
export const MAP_FOLD_SHOWN_MAX = 24

export function foldMoreId(foldId: string): string {
  return `more:${foldId}`
}

function foldGroup(engine: MapEngine): MapFoldGroup | null {
  if (engine.current) return null
  if (engine.off) return 'off'
  return engine.failed ? 'failed' : null
}

/** Engines nobody can use right now, one card for each reason, once there are many. */
export function mapFolds(
  engines: readonly MapEngine[],
  expanded: ReadonlySet<string>,
): MapFold[] {
  if (engines.length <= FOLD_OVER) return []
  return (['failed', 'off'] as const).flatMap((group) => {
    const memberIds = engines
      .filter((engine) => foldGroup(engine) === group)
      .sort((a, b) => nameOrder.compare(a.label, b.label))
      .map((engine) => engine.id)
    if (memberIds.length < FOLD_MIN) return []
    const id = `fold:${group}` as const
    return [
      {
        id,
        group,
        memberIds,
        expanded: expanded.has(id),
        shownIds: memberIds.slice(0, MAP_FOLD_SHOWN_MAX),
      },
    ]
  })
}

/** Changes exactly when the layout would: not when only a state does. */
export function mapShapeKey(
  engines: readonly MapEngine[],
  folds: readonly MapFold[],
): string {
  return JSON.stringify([
    engines.map(({ id, label }) => [id, label]),
    folds.map(({ id, expanded, memberIds }) => [id, expanded, memberIds]),
  ])
}

const HEADER = 28
const BROWSER_HEIGHT = 44
const PILL_HEIGHT = 18
/** `nameLine` is the most characters the narrowest card sets on one line. */
const CARD = { height: 56, twoLines: 68, nameLine: 13 }
const FOLD = { height: 50, lift: 8 }
const CHIP_HEIGHT = 26
const CHIP_GAP = 6
const TRAY_PAD = 8
const TRAY_GAP = 4
const CARD_GAP = 28

/** Every width the map can give up or take. Heights never follow the width. */
interface Metrics {
  browser: number
  /** The run from it to the names of the ways. */
  wire: number
  pill: number
  pillGap: number
  card: number
}

const REGULAR: Metrics = {
  browser: 136,
  wire: 72,
  pill: 88,
  pillGap: 20,
  card: 164,
}
/** The least each can be with its text still whole. */
const COMPACT: Metrics = {
  browser: 124,
  wire: 28,
  pill: 84,
  pillGap: 14,
  card: 148,
}
/** Past this the map is enlarged instead. */
const ROOMY: Metrics = {
  browser: 148,
  wire: 112,
  pill: 92,
  pillGap: 26,
  card: 180,
}

const METRICS = ['browser', 'wire', 'pill', 'pillGap', 'card'] as const
const widthOf = (metrics: Metrics) =>
  METRICS.reduce((sum, key) => sum + metrics[key], 0)

/** The measures that fill `canvasWidth` before the fit has to scale the map. */
function metricsFor(canvasWidth: number | undefined): Metrics {
  if (canvasWidth === undefined) return REGULAR
  const room = canvasWidth - fitPadding(canvasWidth) * 2
  const regular = widthOf(REGULAR)
  const narrow = room < regular
  // Narrower than regular it fits at full size; wider, it is enlarged first.
  const wanted = narrow ? room : room / FIT_MAX_SCALE
  if (!narrow && wanted <= regular) return REGULAR
  const limit = narrow ? COMPACT : ROOMY
  const t = Math.min(1, (wanted - regular) / (widthOf(limit) - regular))
  const mixed = { ...REGULAR }
  for (const key of METRICS) {
    mixed[key] = Math.floor(REGULAR[key] + (limit[key] - REGULAR[key]) * t)
  }
  return mixed
}

/** A curve that leaves and arrives level. */
function curve(x0: number, y0: number, x1: number, y1: number): string {
  const reach = (x1 - x0) / 2
  return `M${x0} ${y0}C${x0 + reach} ${y0} ${x1 - reach} ${y1} ${x1} ${y1}`
}

/**
 * This browser on the left, a line to each engine's card, folds at the end.
 * Cards stand where they would with every fold closed, so opening one moves
 * only what its tray would cover.
 */
export function layoutMap(
  engines: readonly MapEngine[],
  folds: readonly MapFold[] = [],
  canvasWidth?: number,
): MapLayout {
  const metrics = metricsFor(canvasWidth)
  const pillX = metrics.browser + metrics.wire
  const cardX = pillX + metrics.pill + metrics.pillGap
  const width = widthOf(metrics)
  const nodes = new Map<string, MapRect>()
  const geometry = new Map<string, MapFoldGeometry>()
  const wires = new Map<string, MapWire>()
  /** Where each line arrives, top to bottom. */
  const arrivals: { id: string; fold: boolean; y: number }[] = []
  const folded = new Set(folds.flatMap((fold) => fold.memberIds))

  /** The next card's top, and where it would be with every fold closed. */
  let y = HEADER
  let rest = HEADER
  const centers: number[] = []
  for (const engine of engines) {
    if (folded.has(engine.id)) continue
    // A card's size follows its name alone, so no state change moves anything.
    const height =
      engine.label.length > CARD.nameLine ? CARD.twoLines : CARD.height
    nodes.set(engine.id, { x: cardX, y, width: metrics.card, height })
    arrivals.push({ id: engine.id, fold: false, y: y + height / 2 })
    centers.push(rest + height / 2)
    y += height + CARD_GAP
    rest += height + CARD_GAP
  }
  for (const fold of folds) {
    const face = {
      x: cardX,
      y: y + FOLD.lift,
      width: metrics.card - FOLD.lift,
      height: FOLD.height,
    }
    const cells =
      fold.shownIds.length +
      Number(fold.memberIds.length > fold.shownIds.length)
    const cell = (index: number): MapRect => ({
      x: face.x + TRAY_PAD,
      y:
        face.y +
        face.height +
        TRAY_GAP +
        TRAY_PAD +
        index * (CHIP_HEIGHT + CHIP_GAP),
      width: metrics.card - TRAY_PAD * 2,
      height: CHIP_HEIGHT,
    })
    const trayHeight =
      TRAY_PAD * 2 + cells * (CHIP_HEIGHT + CHIP_GAP) - CHIP_GAP
    if (fold.expanded) {
      for (const [index, id] of fold.shownIds.entries()) {
        nodes.set(id, cell(index))
      }
    }
    geometry.set(fold.id, {
      face,
      d: '',
      tray: fold.expanded
        ? {
            x: face.x,
            y: face.y + face.height + TRAY_GAP,
            width: metrics.card,
            height: trayHeight,
          }
        : null,
      more:
        fold.expanded && cells > fold.shownIds.length
          ? cell(fold.shownIds.length)
          : null,
    })
    arrivals.push({ id: fold.id, fold: true, y: face.y + face.height / 2 })
    centers.push(rest + FOLD.lift + face.height / 2)
    const closed = FOLD.lift + FOLD.height + CARD_GAP
    y += closed + (fold.expanded ? TRAY_GAP + trayHeight : 0)
    rest += closed
  }

  const middle =
    centers.length === 0
      ? HEADER + BROWSER_HEIGHT / 2
      : (centers[0] + centers[centers.length - 1]) / 2
  nodes.set(MAP_BROWSER_ID, {
    x: 0,
    y: middle - BROWSER_HEIGHT / 2,
    width: metrics.browser,
    height: BROWSER_HEIGHT,
  })
  // Lines leave a little apart, in the order they arrive, so none cross.
  const fan = Math.min(BROWSER_HEIGHT - 20, (arrivals.length - 1) * 4)
  arrivals.forEach((arrival, index) => {
    const start =
      middle +
      (arrivals.length < 2 ? 0 : (index / (arrivals.length - 1) - 0.5) * fan)
    const d = `${curve(metrics.browser, start, pillX, arrival.y)}H${cardX}`
    if (arrival.fold) {
      const fold = geometry.get(arrival.id)
      if (fold) geometry.set(arrival.id, { ...fold, d })
      return
    }
    wires.set(arrival.id, {
      d,
      pill: {
        x: pillX,
        y: arrival.y - PILL_HEIGHT / 2,
        width: metrics.pill,
        height: PILL_HEIGHT,
      },
    })
  })
  return {
    nodes,
    folds: geometry,
    wires,
    width,
    height: Math.max(HEADER + BROWSER_HEIGHT, y - CARD_GAP),
  }
}

/** What the arrow keys move between: every card, and each fold's. */
export function mapFocusRects(layout: MapLayout): ReadonlyMap<string, MapRect> {
  const rects = new Map(layout.nodes)
  for (const [id, fold] of layout.folds) {
    rects.set(id, fold.face)
    if (fold.more) rects.set(foldMoreId(id), fold.more)
  }
  return rects
}

function plain(text: string): string {
  return text
    .normalize('NFKD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/\s+/g, ' ')
    .trim()
}

/** Engines whose name holds the words, drawn or folded, in name order. */
export function searchMap(
  engines: readonly MapEngine[],
  query: string,
): string[] {
  const needle = plain(query)
  if (!needle) return []
  return engines
    .filter((engine) => plain(engine.label).includes(needle))
    .sort((a, b) => nameOrder.compare(a.label, b.label))
    .map((engine) => engine.id)
}

export type MapDirection = 'up' | 'down' | 'left' | 'right'

/** The nearest card in that direction. Sideways distance counts double. */
export function nextOnMap(
  rects: ReadonlyMap<string, MapRect>,
  fromId: string,
  direction: MapDirection,
): string | null {
  const from = rects.get(fromId)
  if (!from) return null
  const horizontal = direction === 'left' || direction === 'right'
  const sign = direction === 'left' || direction === 'up' ? -1 : 1
  const center = (rect: MapRect) => ({
    x: rect.x + rect.width / 2,
    y: rect.y + rect.height / 2,
  })
  const origin = center(from)
  let best: { id: string; score: number } | null = null
  for (const [id, rect] of rects) {
    if (id === fromId) continue
    const point = center(rect)
    const along = sign * (horizontal ? point.x - origin.x : point.y - origin.y)
    const across = Math.abs(
      horizontal ? point.y - origin.y : point.x - origin.x,
    )
    // Cards of one column differ by a few pixels: that is no step sideways.
    if (along < 8) continue
    const score = along + across * 2
    if (best === null || score < best.score) best = { id, score }
  }
  return best?.id ?? null
}

export interface MapView {
  x: number
  y: number
  scale: number
}

type Size = Pick<MapRect, 'width' | 'height'>

const MIN_SCALE = 0.3
const MAX_SCALE = 2
/** Few engines fill the canvas, but not until two look like a poster. */
const FIT_MAX_SCALE = 1.15
/** The smallest scale at which a card's text can be read. */
export const READ_SCALE = 0.85

/** The width a layout is made for, in steps, so a dragged window edge lays it
 *  out rarely. */
export function mapLayoutWidth(canvasWidth: number): number {
  return Math.floor(canvasWidth / 16) * 16
}

function fitPadding(canvasWidth: number): number {
  return canvasWidth < 720 ? 16 : 28
}

function fitScale(available: number, extent: number, padding: number): number {
  return Math.max(0.01, (available - padding * 2) / Math.max(1, extent))
}

/**
 * The whole map in the middle, as large as shows all of it. A tall one stops
 * shrinking where its text stops being readable, and starts at its top.
 */
export function fitMap(layout: Size, canvas: Size): MapView {
  const padding = fitPadding(canvas.width)
  const across = fitScale(canvas.width, layout.width, padding)
  const down = fitScale(canvas.height, layout.height, padding)
  const scale = Math.min(FIT_MAX_SCALE, across, Math.max(READ_SCALE, down))
  return {
    scale,
    x: (canvas.width - layout.width * scale) / 2,
    y: Math.max(padding, (canvas.height - layout.height * scale) / 2),
  }
}

/** How tall the canvas wants to be at this width. */
export function mapCanvasHeight(
  layout: Size,
  width: number,
  bounds: { min: number; max: number },
): number {
  const padding = fitPadding(width)
  const scale = Math.min(FIT_MAX_SCALE, fitScale(width, layout.width, padding))
  const wanted = Math.ceil(layout.height * scale + padding * 2)
  return Math.max(bounds.min, Math.min(bounds.max, wanted))
}

/** Zooms by `factor`, keeping the point under `anchor` where it is. */
export function zoomMap(
  view: MapView,
  factor: number,
  anchor: Pick<MapRect, 'x' | 'y'>,
  fitted: number,
): MapView {
  // The fit of very many engines is below the minimum: zooming out stops there.
  const floor = Math.min(MIN_SCALE, fitted, view.scale)
  const scale = Math.max(floor, Math.min(MAX_SCALE, view.scale * factor))
  const ratio = scale / view.scale
  return {
    scale,
    x: anchor.x - (anchor.x - view.x) * ratio,
    y: anchor.y - (anchor.y - view.y) * ratio,
  }
}
