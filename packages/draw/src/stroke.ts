/** The geometry of a freehand line while it is drawn, one point at a time. `startStroke`, `addStrokePoint` and `openStrokePath` are T3 Code's. */
/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 77d75577866), MIT License,
    Copyright (c) 2026 T3 Tools Inc.; see packages/draw/NOTICE. */

export interface Point {
  readonly x: number
  readonly y: number
}

// Setting a path's `d` makes Chromium parse the whole string again, so a long
// stroke is drawn as a run of paths and only the last one is rewritten per move.
const STROKE_SEGMENTS_PER_PATH = 100

export interface StrokeGeometry {
  readonly points: Point[]
  // The curve through the newest point is still open: where it ends depends on
  // the point after it. This holds only the settled segments of the last path.
  openPath: string
  openSegments: number
}

export function startStroke(point: Point): StrokeGeometry {
  return { points: [point], openPath: `M ${point.x} ${point.y}`, openSegments: 0 }
}

/** The final `d` of the path this point filled, if it filled one. */
export function addStrokePoint(geometry: StrokeGeometry, point: Point): string | null {
  const previous = geometry.points[geometry.points.length - 1]!
  let closedPath: string | null = null
  if (geometry.points.length > 1) {
    const midX = (previous.x + point.x) / 2
    const midY = (previous.y + point.y) / 2
    geometry.openPath += ` Q ${previous.x} ${previous.y} ${midX} ${midY}`
    geometry.openSegments += 1
    if (geometry.openSegments === STROKE_SEGMENTS_PER_PATH) {
      closedPath = geometry.openPath
      geometry.openPath = `M ${midX} ${midY}`
      geometry.openSegments = 0
    }
  }
  geometry.points.push(point)
  return closedPath
}

export function openStrokePath(geometry: StrokeGeometry): string {
  const last = geometry.points[geometry.points.length - 1]!
  return `${geometry.openPath} L ${last.x} ${last.y}`
}

/** The whole line as one path, as it looked while it was drawn. */
export function strokePath(points: readonly Point[]): string {
  const [first, ...rest] = points
  if (!first) return ''
  const geometry = startStroke(first)
  const closed: string[] = []
  for (const point of rest) {
    const path = addStrokePoint(geometry, point)
    if (path !== null) closed.push(path)
  }
  return [...closed, openStrokePath(geometry)].join(' ')
}

/** Points closer together than this (page pixels) say nothing new. */
export const STROKE_GAP = 2
/** The most points a line keeps, however long it was drawn. */
export const MAX_STROKE_POINTS = 1500

export function farEnough(from: Point, to: Point, gap = STROKE_GAP): boolean {
  return Math.hypot(to.x - from.x, to.y - from.y) >= gap
}

/** The line with fewer points, its ends as they were. A very long one gives up
 * detail evenly until it is small enough to keep. */
export function thinStroke(points: readonly Point[], max = MAX_STROKE_POINTS): Point[] {
  let kept = [...points]
  for (let gap = STROKE_GAP * 2; kept.length > max; gap *= 2) {
    const last = kept[kept.length - 1]!
    const thinner: Point[] = []
    for (const point of kept) {
      const previous = thinner[thinner.length - 1]
      if (!previous || farEnough(previous, point, gap)) thinner.push(point)
    }
    if (thinner[thinner.length - 1] !== last) thinner.push(last)
    kept = thinner
  }
  return kept
}
