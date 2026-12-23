/** The arithmetic of `surface` in catalog.json, in plain JS: the reference of vectors/surface.json. */

export type Place = [x: number, y: number]
export type Size = [w: number, h: number]
export interface Rect {
  x: number
  y: number
  w: number
  h: number
}
export interface Camera {
  x: number
  y: number
  zoom: number
}
/** A board or a label, as Canvas takes them: only what the arithmetic reads. */
export interface WorldBoard extends Rect {
  id: string
  title?: string
  playable?: boolean
}
export interface WorldLabel {
  x: number
  y: number
  detail?: string
  role?: string
  place?: string
}
export interface World {
  boards: readonly WorldBoard[]
  labels: readonly WorldLabel[]
}
export type Inset = { top?: number; end?: number; bottom?: number; start?: number }
export type Lines = Readonly<Record<string, number>>
export type Arrow = 'left' | 'right' | 'up' | 'down'

export declare const MAX_ZOOM: number
export declare const TITLED: number
export declare const MAX_UNITS: number
export declare const LINES: Lines

export declare function placed<B extends Rect>(boards: readonly B[]): B[]
export declare function placedLabels<L extends { x: number; y: number }>(labels: readonly L[]): L[]
export declare function around(rects: readonly { x: number; y: number; w?: number; h?: number }[]): Rect | null
export declare function wholeBox(world: World): Rect | null
export declare function freeArea(box: Size, inset?: Inset, rtl?: boolean): Rect
export declare function drawn(camera: Camera, x: number, y: number): Place
export declare function under(camera: Camera, px: number, py: number): Place
export declare function drawnRect(camera: Camera, rect: Rect): Rect
export declare function regionOf(camera: Camera, free: Rect): [x: number, y: number, w: number, h: number, zoom: number]
export declare function zoomWithin(zoom: number, world: World, free: Rect, lines?: Lines): number
export declare function hold(camera: Camera, world: World, free: Rect): Camera
export declare function enlarge(camera: Camera, n: number, at: Place, world: World, free: Rect, lines?: Lines): Camera
export declare function goTo(
  view: unknown,
  given: {
    world: World
    free: Rect
    from?: Camera
    selected?: readonly string[]
    bar?: number
    kept?: number
    lines?: Lines
    most?: number
  },
): Camera | null
export declare function barRoom(
  view: unknown,
  given: { world: { boards: readonly WorldBoard[] }; selected?: readonly string[]; bar?: number; kept?: number },
): number
export declare function pageZoom(board: { w: number }, page?: { w: number; h?: number } | null): number
export declare function toPlay(
  camera: Camera,
  board: WorldBoard,
  page: { w: number; h?: number } | null | undefined,
  given: { world: World; free: Rect; selected?: readonly string[]; bar?: number; lines?: Lines },
): Camera
export declare function drag(camera: Camera, by: Place, world: World, free: Rect): Camera
export declare function scroll(camera: Camera, by: Place, world: World, free: Rect): Camera
export declare function wheelDp(turn: number, counts?: 'notches' | 'lines' | null): number
export declare function wheelZoom(dy: number): number
export declare function pinch(
  camera: Camera,
  from: [Place, Place],
  to: [Place, Place],
  world: World,
  free: Rect,
  lines?: Lines,
): Camera
export declare function resized(camera: Camera, before: Rect, after: Rect, world: World): Camera
export declare function bringIn(camera: Camera, board: Rect, world: World, free: Rect): Camera
export declare function pressAt(
  camera: Camera,
  boards: readonly WorldBoard[],
  at: Place,
): [board: string | null, x: number, y: number]
export declare function tapAt(
  camera: Camera,
  on: {
    boards: readonly WorldBoard[]
    pins?: readonly { id: string; board: string; x: number; y: number }[]
  },
  at: Place,
  given?: { hears?: readonly string[]; playing?: string | null },
): [event: 'press', board: string | null, x: number, y: number] | [event: 'open' | 'play' | 'select', id: string]
export declare function nearest(
  boards: readonly WorldBoard[],
  selected: readonly string[],
  way: Arrow,
  middle?: Place,
): string | null
export declare function pictureFor(
  widths: readonly number[],
  board: { w: number },
  zoom: number,
  density: number,
  has?: readonly number[],
): { need: number; takes: number | null; asks: number | null; draws: number | null }
export declare function outlineOf(camera: Camera, boards: readonly WorldBoard[], lines?: Lines): Rect | null
export declare function barAt(
  camera: Camera,
  board: WorldBoard,
  size: Size,
  free: Rect,
  given?: { playing?: boolean; lines?: Lines },
): Rect | null
export declare function placePage(
  box: Size,
  page: { w: number; h?: number },
  given?: { resize?: boolean },
): { w: number; h: number; scale: number; at: Rect }
export declare function resizeTo(
  page: { w: number; h?: number },
  scale: number,
  moved: number,
  resize: { min: number; max: number; stops?: readonly { w: number; h?: number }[] },
): { w: number; h?: number }

export declare const MAX_PICTURE_ZOOM: number
export declare function readRegion(region: unknown): [x: number, y: number, w: number, h: number] | null
export declare function placeRegion(
  box: Size,
  picture: Size,
  region: unknown,
): { scale: number; x: number; y: number; view: [x: number, y: number, w: number, h: number] }
export declare function placeCompare(
  box: [w: number, h: number | null],
  shapes: { before?: number | null; after?: number | null },
  given?: { region?: unknown; fit?: string | null; aspect?: number | null },
): { frame: Size; before: Rect | null; after: Rect | null }
