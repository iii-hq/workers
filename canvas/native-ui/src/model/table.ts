/**
 * The library as one table: every canvas at its place among the others, by
 * project, by tag or by when. The same canvases have the same ids in all
 * three, so they walk from one to the other.
 */

import type { Board, BoardFile, CanvasLabel } from '@iii-dev/native-ui'
import type { Canvas, Rect, SmallBoard } from './api'
import { type Group, inColumns, recent, tight } from './library'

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
/** As wide as one is before its lines go in columns. */
const USUAL = 620
const GAP = 90
const ROW = 230
const HEAD = 104
/** Under a heading: the outline of a canvas that is gone to stays clear of it. */
const AIR = 14
const COLUMN = 130
/** An older canvas, one of three in a pile: counted, and drawn once it is gone to. */
const SMALL = 102
const SMALL_WIDTH = 150
const SMALL_STEP = 117
/** What a letter of a name takes across, in dp however far the table is, and the most of them that count. */
const NAME = { letter: 7.6, most: 24 }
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

interface Alone {
  boards: readonly (Rect & { id: string })[]
  w: number
  h: number
}

/** A screen's place while it has none: an empty canvas is there too. */
const EMPTY: SmallBoard = { id: '', title: '', x: 0, y: 0, w: 390, h: 844, drawn: false, files: [] }
const boardsOf = (c: Canvas): readonly SmallBoard[] => (c.boards.length ? c.boards : [EMPTY])

/** A canvas laid out alone, from its top left corner, in its own size. Worked out once: the same canvas is asked for at every way to lay the table. */
const alone = new WeakMap<Canvas, Alone>()
function aloneOf(canvas: Canvas): Alone {
  const known = alone.get(canvas)
  if (known) return known
  const boards = inColumns(tight(boardsOf(canvas), BETWEEN), BETWEEN, { w: USUAL, h: TALL })
  const [x, y] = [Math.min(...boards.map((b) => b.x)), Math.min(...boards.map((b) => b.y))]
  const made = {
    boards: boards.map((b) => ({ id: b.id, x: b.x - x, y: b.y - y, w: b.w, h: b.h })),
    w: Math.max(...boards.map((b) => b.x + b.w)) - x,
    h: Math.max(...boards.map((b) => b.y + b.h)) - y,
  }
  alone.set(canvas, made)
  return made
}

/** The first screens of an older one, side by side on one line. */
function pileOf(canvas: Canvas, blocks: number): Alone {
  const first = boardsOf(canvas).slice(0, blocks)
  const tallest = Math.max(...first.map((b) => b.h))
  const across = first.reduce((w, b) => w + b.w, 0)
  const scale = Math.min(SMALL / tallest, SMALL_WIDTH / across)
  let x = 0
  const boards = first.map((b) => {
    const at = { id: b.id, x, y: SMALL - b.h * scale, w: b.w * scale, h: b.h * scale }
    x += at.w + 3
    return at
  })
  return { boards, w: x, h: SMALL }
}

/** A canvas's place on the table: how much smaller than itself it is there, or 0 in a pile. */
interface Place {
  canvas: Canvas
  scale: number
  x: number
  y: number
}

interface Way {
  places: readonly Place[]
  heads: readonly { group: Group; x: number; y: number }[]
  /** Under the piles that begin a line of their own: nothing beside them says what they are. */
  older: readonly { key: string; x: number; y: number }[]
  w: number
  h: number
}

/** A group, with the sizes of the ones of it that are drawn whole. */
interface Measured {
  group: Group
  whole: readonly { canvas: Canvas; w: number; h: number }[]
}
const measured = (group: Group, now: number): Measured => ({
  group,
  whole: group.canvases.slice(0, recent(group.canvases, now)).map((canvas) => {
    const { w, h } = aloneOf(canvas)
    return { canvas, w, h }
  }),
})

/**
 * One way to lay it, in so many columns and so wide: only where things go,
 * since most ways are not taken. Null as soon as it is taller than `most`:
 * another way shows it larger.
 */
function lay(groups: readonly Measured[], columns: number, total: number, most: number): Way | null {
  const width = (total - (columns - 1) * COLUMN) / columns
  const bottoms = Array.from({ length: columns }, () => 0)
  const places: Place[] = []
  const heads: { group: Group; x: number; y: number }[] = []
  const older: { key: string; x: number; y: number }[] = []
  let right = 0
  for (const { group, whole } of groups) {
    const column = bottoms.indexOf(Math.min(...bottoms))
    const left = column * (width + COLUMN)
    let [x, y] = [0, bottoms[column] + HEAD]
    heads.push({ group, x: left, y: y - AIR })
    const { canvases } = group
    for (const { canvas, w, h } of whole) {
      const scale = Math.min(TALL / h, Math.min(WIDEST, width) / w)
      if (x && x + w * scale > width) {
        x = 0
        y += TALL + ROW
      }
      places.push({ canvas, scale, x: left + x, y: y + TALL - h * scale })
      right = Math.max(right, left + x + w * scale)
      x += w * scale + GAP
    }
    for (let i = whole.length; i < canvases.length; i += 3) {
      if (i > whole.length) x += SMALL_WIDTH + 22
      if (x && x + SMALL_WIDTH > width) {
        x = 0
        y += TALL + ROW
      }
      const n = Math.min(3, canvases.length - i)
      for (let one = 0; one < n; one++)
        places.push({ canvas: canvases[i + one], scale: 0, x: left + x, y: y + one * SMALL_STEP })
      if (!x) older.push({ key: `${group.key} ${i}`, x: left, y: y + (n - 1) * SMALL_STEP + SMALL })
      right = Math.max(right, left + x + SMALL_WIDTH)
    }
    bottoms[column] = y + TALL + ROW + 60
    if (bottoms[column] - COLUMN > most) return null
  }
  return { places, heads, older, w: right, h: Math.max(...bottoms) - COLUMN }
}

/** The way that shows all of it as large as can be in a window of `box`, in dp. */
export interface Plan extends Way {
  /** Screens drawn of each older canvas. */
  blocks: number
}
export function planOf(canvases: readonly Group[], box: { w: number; h: number }, now: number): Plan | null {
  if (!canvases.length) return null
  const groups = canvases.map((group) => measured(group, now))
  const older = groups.reduce((n, { group, whole }) => n + group.canvases.length - whole.length, 0)
  let best: Way | null = null
  let zoom = 0
  for (const columns of COLUMNS) {
    if (columns > groups.length) break
    for (const total of WIDTHS) {
      const way = lay(groups, columns, total, zoom ? box.h / (zoom * 1.02) : Number.POSITIVE_INFINITY)
      if (!way) continue
      const fits = Math.min(box.w / Math.max(way.w, LEAST_WIDTH), box.h / way.h)
      if (!best || fits > zoom * 1.02) [best, zoom] = [way, fits]
    }
  }
  if (!best) return null
  // A name is as wide on screen however far it all is: the last ones have to be whole too.
  let { w } = best
  for (let i = 0; i < 2; i++) {
    const letter = NAME.letter / Math.min(box.w / Math.max(w, LEAST_WIDTH), box.h / best.h)
    for (const { canvas, scale, x } of best.places)
      if (scale) w = Math.max(w, x + Math.min(canvas.title.length, NAME.most) * letter)
  }
  return { ...best, w, blocks: older > 100 ? 1 : 3 }
}

export interface TableGiven {
  /** What stands under a canvas's name. */
  line: (c: Canvas) => string
  /** The screens with the words looked for and their pictures, by `boardId`: the others are only their outline. */
  lit: ReadonlyMap<string, readonly BoardFile[]> | null
  /** The canvas gone to, with its sharper pictures by screen: its name is in the bar. */
  picked: { id: string; files: ReadonlyMap<string, readonly BoardFile[]> } | null
}

/** The ones a Canvas has room for: first the ones seen whole, then of the older ones the last that changed. */
function drawn(plan: Plan): { place: Place; laid: Alone }[] {
  const all: { place: Place; laid: Alone }[] = []
  let count = 0
  const take = (places: readonly Place[], most: number, layOf: (c: Canvas) => Alone) => {
    for (const place of places) {
      const laid = layOf(place.canvas)
      if (count + laid.boards.length > most) continue
      count += laid.boards.length
      all.push({ place, laid })
    }
  }
  const older = plan.places.filter((p) => !p.scale)
  take(
    plan.places.filter((p) => p.scale > 0),
    MOST_WHOLE,
    aloneOf,
  )
  take(
    older.sort((a, b) => b.canvas.updatedAt - a.canvas.updatedAt),
    MOST_BOARDS,
    (canvas) => pileOf(canvas, plan.blocks),
  )
  return all
}

/** What a Canvas draws of it. */
export function tableOf(plan: Plan | null, given: TableGiven): Table {
  if (!plan) return { boards: [], labels: [], places: new Map(), whole: { x: 0, y: 0, w: 1, h: 1 } }
  const boards: Board[] = []
  const names: CanvasLabel[] = []
  const places = new Map<string, Rect>()
  for (const { place, laid } of drawn(plan)) {
    const { canvas, scale, x, y } = place
    const whole = scale > 0
    const size = scale || 1
    const rect = { x, y, w: laid.w * size, h: laid.h * size }
    places.set(canvas.id, rect)
    const of = boardsOf(canvas)
    const picked = given.picked?.id === canvas.id ? given.picked : null
    const line = given.line(canvas)
    laid.boards.forEach((at, i) => {
      const id = boardId(canvas.id, at.id)
      const dark = given.lit !== null && !given.lit.has(id)
      boards.push({
        id,
        x: x + at.x * size,
        y: y + at.y * size,
        w: at.w * size,
        h: at.h * size,
        radius: whole ? CORNERS.whole : CORNERS.pile,
        a11y: i ? `${canvas.title}, ${of[i].title}` : `${canvas.title}, ${line}`,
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
      detail: line,
      place: 'below',
      minZoom: 0.2,
    })
  }
  const heads = plan.heads.map(({ group, x, y }) => ({
    id: `head ${group.key}`,
    x,
    y,
    text: group.name,
    detail: String(group.count),
    hue: group.hue,
  }))
  const older = plan.older.map(({ key, x, y }) => ({
    id: `older ${key}`,
    x,
    y,
    text: 'older',
    role: 'small' as const,
    place: 'below' as const,
    minZoom: 0.2,
  }))
  const w = Math.max(plan.w, LEAST_WIDTH)
  return {
    boards,
    labels: [...heads, ...older, ...names].slice(0, MOST_LABELS),
    places,
    whole: { x: (plan.w - w) / 2, y: 0, w, h: plan.h },
  }
}
