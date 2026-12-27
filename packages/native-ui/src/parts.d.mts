/** The arithmetic of `parts` in catalog.json (catalogue 8), in plain JS: the reference of vectors/parts.json. */

export type PartState = 'done' | 'review' | 'doing' | 'todo'
export interface PartIn {
  state?: string | null
  value?: number | null
}
export type Counts = Record<PartState | 'total', number>
export type Least = Record<'done' | 'review' | 'doing', number>
/** What each state takes, in dp, or the one state all of it is drawn in. */
export type Share = (Record<PartState, number> & { one?: undefined }) | { one: PartState }

export declare const STATES: readonly PartState[]
export declare const MIN_RING: number
export declare const MAX_RING: number
export declare const CHIPS_FROM: number
export declare const LARGE_RING: number

export declare function stateOf(name: unknown): PartState
export declare function countsOf(parts: readonly PartIn[] | null | undefined, total?: number | null): Counts
export declare function largestOf(counts: Counts): PartState
export declare function stretch(length: number, counts: Counts, least: Least): Share
export declare function capsuleParts(
  width: number,
  parts: readonly PartIn[] | null | undefined,
  total?: number | null,
): { state: PartState; x: number; w: number }[]

/** A part of a ring's line, in turns; `ends`: which of its two ends is round. */
export interface RingPart {
  state: PartState
  from: number
  to: number
  ends: [boolean, boolean]
}
export interface ArcIn {
  id: string
  parts?: readonly PartIn[]
  total?: number
  value?: number
  tone?: string
  n?: number
}
export interface PlacedArc {
  id: string
  from: number
  to: number
  mid: number
  /** The directions a tap is its. */
  holds: [number, number]
  /** Too short for its ends: a dot in this state's colour. */
  dot?: PartState
  tone?: string
  parts: RingPart[]
}
export interface PlacedRing {
  z: number
  w: number
  v: number
  c: number
  p: number
  R: number
  r: number
  h: number
  chip: number
  inside: RingPart[]
  arcs: PlacedArc[] | null
  chips: { id: string; n: number; at: number }[]
}
export declare function placeRing(
  width: number,
  props?: {
    arcs?: readonly ArcIn[] | null
    parts?: readonly PartIn[] | null
    total?: number | null
    numbers?: boolean
    selected?: string | null
  },
  limit?: number,
): PlacedRing
export declare function arcAt(ring: Pick<PlacedRing, 'h' | 'arcs'>, x: number, y: number): string | null
export declare function middleOf(
  ring: Pick<PlacedRing, 'z' | 'h'>,
  words: { text?: number; unit?: number; detail?: [w: number, h: number] | null },
): { size: number; detail: boolean }

export declare function dayOf(at: number, zone?: string | null): string
export declare function isLate(
  lands: number | null | undefined,
  due: number | null | undefined,
  zone?: string | null,
): boolean
export interface PlacedRoad {
  start: number
  end: number
  now: number
  due: number | null
  lands: number | null
  hue: number
  dash: [from: number, to: number] | null
  how: 'late' | 'early' | 'plain' | null
}
export declare function placeRoad(
  w: number,
  days: { from?: number | null; due?: number | null; lands?: number | null; now: number },
  zone?: string | null,
): PlacedRoad

export interface SpanIn {
  id: string
  from?: number
  to?: number
  due?: number
  lands?: number
  open?: boolean
  line?: number
  parts?: readonly PartIn[]
  total?: number
  items?: readonly { state?: string }[]
}
export declare function heldBy(span: SpanIn, zone?: string | null): [from: number, to: number] | null
export declare function linesOf(
  spans: readonly SpanIn[] | null | undefined,
  zone?: string | null,
  limit?: number,
): { lines: number; at: (number | null)[] }
export declare function placeWords(
  ends: readonly [from: number, to: number],
  over: { now?: number | null; faces?: readonly [from: number, to: number] | null },
  wide: { label: number; detail?: number },
): { x: number; label: number; detail: boolean } | null
export declare function writtenOf(
  spans: readonly SpanIn[],
  at: readonly (number | null)[],
  words: readonly (readonly [from: number, to: number] | null)[],
): boolean[]
export interface PlacedLane {
  h: number
  step: number
  one: number
  height: number
  middles: number[]
}
export declare function laneOf(
  lines: number,
  form: 'wide' | 'narrow' | 'dense',
  given?: { words?: number; small?: number; given?: number },
): PlacedLane
export interface PlacedSpan {
  box: [x: number, w: number] | null
  whole?: [x: number, w: number]
  radius?: number
  cut: [boolean, boolean]
  blocks: [x: number, w: number][] | null
  corner?: number
  parts: { state: PartState; x: number; w: number }[]
  due: number | null
  lands: number | null
  way: [x: number, w: number] | null
  open: [from: number, to: number] | null
  end: number
}
export declare function placeSpan(
  span: SpanIn,
  strip: { from: number; to: number; w: number; h: number; now: number; zone?: string | null; dense?: boolean },
): PlacedSpan | null

export interface CellIn {
  tiles?: readonly string[]
  w?: number
  width?: number
  grow?: string
}
export interface LayoutIn {
  from?: number
  rows: readonly {
    cells?: readonly CellIn[]
    each?: readonly string[]
    min?: number
    grow?: boolean
    height?: number
  }[]
}
export interface PlacedTile {
  id: string
  x: number
  y: number
  w: number
  h: number
}
export declare function layoutAt(layouts: readonly LayoutIn[] | null | undefined, width: number): number | null
export declare function cellWidths(cells: readonly CellIn[], width: number, gap: number): number[]
export declare function placeTiles(
  width: number,
  props: {
    ids: readonly string[]
    layouts?: readonly LayoutIn[] | null
    gap?: number
    height?: number | null
    there?: (id: string) => boolean
  },
  heightOf: (id: string, width: number) => number,
): { layout: number | null; height: number; tiles: PlacedTile[] }

export declare function blockGap(height: number): number
export declare function blockCorner(height: number): number
