/**
 * The library as one table: every canvas at its place among the others, by
 * project, by tag or by when. The same canvases have the same ids in all
 * three, so they walk from one to the other.
 */

import type { Board, BoardFile, CanvasLabel } from '@iii-dev/native-ui'
import type { Canvas, Rect, SmallBoard } from './api'
import { type Group, recent, tight } from './library'

export interface Table {
  boards: readonly Board[]
  labels: readonly CanvasLabel[]
  /** Where each canvas is, by its id. */
  places: ReadonlyMap<string, Rect>
  /** What to show of it at first: all, and never closer than the pictures are sharp. */
  whole: Rect
}

/** In units: a canvas's screens, the room between two, the names under them, the heading over them. */
const TALL = 340
const WIDEST = 1000
const GAP = 90
const ROW = 230
const HEAD = 90
const COLUMN = 130
/** An older canvas, one of three in a pile: counted, and drawn once it is gone to. */
const SMALL = 102
const SMALL_WIDTH = 150
const SMALL_STEP = 117
/** What a letter of a name takes across when all of the table is seen, and the most of them that count. */
const NAME = { letter: 27, most: 24 }
const CORNERS = { whole: 14, pile: 6 }
/** Between the screens of a canvas, before they are made small. */
const BETWEEN = 36

/** What a Canvas takes at most, with some left for the ones that are only counted. */
const MOST_BOARDS = 1000
const MOST_WHOLE = 700
const MOST_LABELS = 200

/** The table is never seen closer than this at first. */
const LEAST_WIDTH = 2600
const WIDTHS = [1360, 2100, 2850, 3500, 4300, 5600, 7200]
const COLUMNS = [1, 2, 3, 4]

export const boardId = (canvas: string, board: string): string => `${canvas}/${board}`
/** The canvas a board of the table belongs to. Its own id has no `/`. */
export const canvasOf = (board: string): string => board.slice(0, board.indexOf('/'))

/** A canvas laid out alone, from its top left corner. */
function small(
  given: readonly SmallBoard[],
  most: number,
): { boards: (Rect & { id: string })[]; w: number; h: number } {
  const boards = tight(given, BETWEEN)
  const [x, y] = [Math.min(...boards.map((b) => b.x)), Math.min(...boards.map((b) => b.y))]
  const w = Math.max(...boards.map((b) => b.x + b.w)) - x
  const h = Math.max(...boards.map((b) => b.y + b.h)) - y
  const scale = Math.min(TALL / h, most / w)
  return {
    boards: boards.map((b) => ({
      id: b.id,
      x: (b.x - x) * scale,
      y: (b.y - y) * scale,
      w: b.w * scale,
      h: b.h * scale,
    })),
    w: w * scale,
    h: h * scale,
  }
}

/** The first three screens of an older one, side by side on one line. */
function pile(boards: readonly SmallBoard[], blocks: number): { boards: (Rect & { id: string })[]; w: number } {
  const first = boards.slice(0, blocks)
  const tallest = Math.max(...first.map((b) => b.h))
  const across = first.reduce((w, b) => w + b.w, 0)
  const scale = Math.min(SMALL / tallest, SMALL_WIDTH / across)
  let x = 0
  const laid = first.map((b) => {
    const at = { id: b.id, x, y: SMALL - b.h * scale, w: b.w * scale, h: b.h * scale }
    x += at.w + 3
    return at
  })
  return { boards: laid, w: x }
}

/** A screen's place while it has none: an empty canvas is there too. */
const EMPTY: SmallBoard = { id: '', title: '', x: 0, y: 0, w: 390, h: 844, drawn: false, files: [] }
const boardsOf = (c: Canvas): readonly SmallBoard[] => (c.boards.length ? c.boards : [EMPTY])

interface Placed {
  canvas: Canvas
  whole: boolean
  rect: Rect
  boards: readonly (Rect & { id: string })[]
}

function lay(groups: readonly Group[], columns: number, total: number, now: number) {
  const width = (total - (columns - 1) * COLUMN) / columns
  const bottoms = Array.from({ length: columns }, () => 0)
  const placed: Placed[] = []
  const heads: { group: Group; x: number; y: number }[] = []
  let right = 0
  const older = groups.reduce((n, g) => n + g.canvases.length - recent(g.canvases, now), 0)
  const blocks = older > 100 ? 1 : 3
  for (const group of groups) {
    const column = bottoms.indexOf(Math.min(...bottoms))
    const left = column * (width + COLUMN)
    let [x, y] = [0, bottoms[column] + HEAD]
    heads.push({ group, x: left, y })
    const whole = recent(group.canvases, now)
    let inPile = 0
    group.canvases.forEach((canvas, i) => {
      if (i < whole) {
        const laid = small(boardsOf(canvas), Math.min(WIDEST, width))
        if (x && x + laid.w > width) {
          x = 0
          y += TALL + ROW
        }
        const rect = { x: left + x, y: y + TALL - laid.h, w: laid.w, h: laid.h }
        placed.push({ canvas, whole: true, rect, boards: laid.boards })
        right = Math.max(right, rect.x + Math.max(rect.w, Math.min(canvas.title.length, NAME.most) * NAME.letter))
        x += laid.w + GAP
        return
      }
      if (inPile === 3) {
        inPile = 0
        x += SMALL_WIDTH + 22
      }
      if (!inPile && x && x + SMALL_WIDTH > width) {
        x = 0
        y += TALL + ROW
      }
      const laid = pile(boardsOf(canvas), blocks)
      const rect = { x: left + x, y: y + inPile * SMALL_STEP, w: laid.w, h: SMALL }
      placed.push({ canvas, whole: false, rect, boards: laid.boards })
      right = Math.max(right, rect.x + rect.w)
      inPile++
    })
    bottoms[column] = y + TALL + ROW + 60
  }
  return { placed, heads, w: right, h: Math.max(...bottoms) - COLUMN }
}

export interface TableGiven {
  now: number
  /** What stands under a canvas's name. */
  line: (c: Canvas) => string
  /** The screens with the words looked for and their pictures, by `boardId`: the others are only their outline. */
  lit: ReadonlyMap<string, readonly BoardFile[]> | null
  /** The canvas gone to, with its sharper pictures by screen: its name is in the bar. */
  picked: { id: string; files: ReadonlyMap<string, readonly BoardFile[]> } | null
}

/** Lays the table so that all of it is as large as it can be in a window of `box`. */
export function tableOf(groups: readonly Group[], box: { w: number; h: number }, given: TableGiven): Table {
  if (!groups.length) return { boards: [], labels: [], places: new Map(), whole: { x: 0, y: 0, w: 1, h: 1 } }
  let best = lay(groups, 1, WIDTHS[0], given.now)
  let zoom = 0
  for (const columns of COLUMNS) {
    if (columns > groups.length) break
    for (const total of WIDTHS) {
      const laid = lay(groups, columns, total, given.now)
      const fits = Math.min(box.w / Math.max(laid.w, LEAST_WIDTH), box.h / laid.h)
      if (fits > zoom * 1.02) [best, zoom] = [laid, fits]
    }
  }
  const boards: Board[] = []
  const names: CanvasLabel[] = []
  const places = new Map<string, Rect>()
  for (const { canvas, whole, rect, boards: laid } of best.placed) {
    if (boards.length + laid.length > (whole ? MOST_WHOLE : MOST_BOARDS)) continue
    places.set(canvas.id, rect)
    const of = boardsOf(canvas)
    const picked = given.picked?.id === canvas.id ? given.picked : null
    laid.forEach((at, i) => {
      const id = boardId(canvas.id, at.id)
      const dark = given.lit !== null && !given.lit.has(id)
      boards.push({
        id,
        x: rect.x + at.x,
        y: rect.y + at.y,
        w: at.w,
        h: at.h,
        radius: whole ? CORNERS.whole : CORNERS.pile,
        a11y: i ? `${canvas.title}, ${of[i].title}` : `${canvas.title}, ${given.line(canvas)}`,
        ...(dark || !of[i].drawn
          ? { state: 'planned' as const }
          : whole || picked || given.lit
            ? { files: picked?.files.get(at.id) ?? of[i].files }
            : {}),
      })
    })
    if (!whole || picked) continue
    names.push({
      id: canvas.id,
      x: rect.x,
      y: rect.y + rect.h,
      text: canvas.title,
      detail: given.line(canvas),
      place: 'below',
      minZoom: 0.2,
    })
  }
  const heads = best.heads.map(({ group, x, y }) => ({
    id: `head ${group.key}`,
    x,
    y,
    text: group.name,
    detail: String(group.canvases.length),
    hue: group.hue,
  }))
  const w = Math.max(best.w, LEAST_WIDTH)
  return {
    boards,
    labels: [...heads, ...names].slice(0, MOST_LABELS),
    places,
    whole: { x: (best.w - w) / 2, y: 0, w, h: best.h },
  }
}
