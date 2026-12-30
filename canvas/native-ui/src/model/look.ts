/** What of an open canvas is looked at: all of it at first when it can be read from there, else its beginning, or what something is said about. */

import type { CanvasView } from '@iii-dev/native-ui'
import type { Rect } from './api'

/** The width of a phone's screen: how large one is drawn says how well the others can be read. */
const PHONE = 390
/** On a phone, one is a third of the surface and never narrower than this. */
const THIRD = 104
/** Where there is room, no screen of the first section is narrower than this: under it its name can't be read. */
const NAMED = 72
/** Where there is room, from this on every screen of a canvas can be read, and all of it is shown. */
const READ = 1 / 4
/** Its beginning is shown between these two: under the first a screen loses its title, over the second only one is seen. */
const [LEAST, MOST] = [64 / PHONE, 1 / 2]

/** The words over a line of screens, in dp, as the host draws them at the person's text size 1: a section's name over the titles of its screens. */
const WORDS = { gap: 6, title: 16, heading: 22, letter: 9 }
const TITLES = WORDS.gap + WORDS.title
const NAME = TITLES + WORDS.gap + WORDS.heading
/** Between the bar of the page and the first of those words, and the least at the sides. */
const UNDER_BAR = 12
/** What a surface keeps free where the zoom is over it: the bar of what is picked, too, stays out of its way. */
export const ZOOM_ROOM = { bottom: 56 }
/** Free around everything. */
const AROUND = { across: 36, along: 64 }
/** Beside a screen that takes the whole width of a phone. */
const EDGE = 16

const around = (some: readonly Rect[]): Rect => {
  const [x, y] = [Math.min(...some.map((r) => r.x)), Math.min(...some.map((r) => r.y))]
  return { x, y, w: Math.max(...some.map((r) => r.x + r.w)) - x, h: Math.max(...some.map((r) => r.y + r.h)) - y }
}

export interface Size {
  w: number
  h: number
}

/** A screen, and the section it is in. */
export type Placed = Rect & { section?: string | null }

/** Along x: everything in the middle when it goes in, else `from` at the start, and never past the end. */
function across(all: Rect, from: number, room: number, free: number): number {
  if (all.w + free * 2 <= room) return all.x - (room - all.w) / 2
  return Math.max(all.x - free, Math.min(from, all.x + all.w + free - room))
}

/**
 * How a canvas opens. All of it, when it can be read from there. Else, on a
 * phone, a screen of a phone takes a third of the width, and where there is
 * room the first section is whole, unless its names couldn't be read then:
 * what is looked at is at the top, and the map has the rest. `said`: the
 * screens something is said about, which go before the first ones.
 */
export function firstLook(
  boards: readonly Placed[],
  said: readonly Placed[],
  box: Size,
  compact: boolean,
  named = boards.some((b) => b.section),
): CanvasView {
  const all = around(boards)
  const first = boards.reduce((a, b) => (b.y < a.y || (b.y === a.y && b.x < a.x) ? b : a))
  const mine = said[0] ?? first
  const line = boards.filter((b) => (mine.section ? b.section === mine.section : sameLine(b, mine)))
  const section = around(line)
  const whole = Math.min((box.w - AROUND.across * 2) / all.w, (box.h - AROUND.along * 2) / all.h)
  const over = UNDER_BAR + (named ? NAME : TITLES)
  const fits = (side: number) => Math.min(MOST, (box.w - side * 2) / section.w, (box.h - over - UNDER_BAR) / section.h)
  const zoom = Math.max(
    LEAST,
    compact
      ? Math.min(Math.max(THIRD, box.w / 3) / PHONE, MOST, (box.w - EDGE * 2) / mine.w)
      : // The free room at its sides goes before its size does.
        Math.max(
          Math.min(READ, fits(UNDER_BAR)),
          fits(AROUND.across),
          Math.min(MOST, NAMED / Math.min(...line.map((b) => b.w))),
        ),
  )
  if (whole >= (compact ? zoom : READ)) return { all: true }
  const [w, h] = [box.w / zoom, box.h / zoom]
  const beside = (box.w - section.w * zoom) / 2
  const free = (compact ? EDGE : Math.max(UNDER_BAR, Math.min(AROUND.across, beside))) / zoom
  const on = compact ? around(together(said.length ? said : [first], box, zoom)) : begins(section, mine, box, zoom)
  // Several that something is said about are in the middle; what is wider begins at its start.
  const x = compact && said.length && on.w <= w ? on.x + on.w / 2 - w / 2 : on.x - free
  const end = all.y + all.h + AROUND.along / zoom - h
  return {
    x: across(all, x, w, free),
    y: Math.min(on.y - over / zoom, Math.max(end, all.y - over / zoom)),
    w,
    h,
    pad: 0,
  }
}

/** A section that isn't whole at `zoom` begins at its start, or where `mine` is when that would be out of view. */
function begins(section: Rect, mine: Rect, box: Size, zoom: number): Rect {
  const past = (from: number, to: number, room: number) => (to - from) * zoom > room - AROUND.across
  return {
    ...section,
    x: past(section.x, mine.x + mine.w, box.w) ? mine.x : section.x,
    y: past(section.y, mine.y + mine.h, box.h - NAME) ? mine.y : section.y,
  }
}

const sameLine = (a: Rect, b: Rect): boolean => a.y < b.y + b.h && b.y < a.y + a.h

/** The first of `some`, with as many of the next ones as are seen with it at `zoom`. */
export function together<T extends Rect>(some: readonly T[], box: Size, zoom: number): T[] {
  const kept = some.slice(0, 1)
  for (const b of some.slice(1)) {
    const { w, h } = around([...kept, b])
    if (w * zoom <= box.w && h * zoom <= box.h) kept.push(b)
  }
  return kept
}

/**
 * The part of a screen that is seen from near, before and now, around `at`: a
 * phone's whole width, half of a computer's. In fractions of it, with the
 * shape of `room`; what is taller than the screen ends with it.
 */
export function closeUp(
  screen: Size,
  at: { x: number; y: number } | null,
  room: Size,
): [number, number, number, number] {
  const w = screen.w > PHONE * 2 ? 1 / 2 : 1
  const h = Math.min(1, (room.h / room.w) * w * (screen.w / screen.h))
  const from = (middle: number, size: number) => Math.min(Math.max(0, middle - size / 2), 1 - size)
  return at ? [from(at.x, w), from(at.y, h), w, h] : [0, 0, w, h]
}

/** What a round did, `done` with the most wanted first: on a phone the first screen, whole; where there is room, with the ones of its line that can be read with it. */
export function doneLook(
  boards: readonly Placed[],
  done: readonly (Placed & { id: string })[],
  box: Size,
  compact: boolean,
): CanvasView {
  const [first] = done
  if (compact) return { boards: [first.id], pad: 24 }
  const over = UNDER_BAR + (first.section ? NAME : TITLES)
  const room = { w: box.w - AROUND.across * 2, h: box.h - over - AROUND.across }
  const some = together(
    done.filter((b) => sameLine(b, first)),
    room,
    READ,
  )
  const on = around(some)
  const zoom = Math.min(1, room.w / on.w, room.h / on.h)
  const [w, h] = [box.w / zoom, box.h / zoom]
  // Under the bar, as a canvas opens, and in the middle across.
  const x = across(around(boards), on.x + on.w / 2 - w / 2, w, AROUND.across / zoom)
  return { x, y: on.y - over / zoom, w, h, pad: 0 }
}

/** What stays around the place that is written about, in dp: so much of its screen, and past the screen's edge the pin. */
const [NEAR, PIN] = [72, 14]

/**
 * The least that brings a place of a screen in sight, with what is around it: across only when it is out of view, and
 * down into the middle `high` dp of the surface, which are what the keyboard leaves. Null: it is there. `begins`: what
 * is gone to from somewhere else is large enough to be read. A line of the world is asked for, not all that is seen:
 * then the keyboard that comes or goes leaves the size alone.
 */
export function inSight(now: Region, of: Rect, at: Rect, high: number, begins = false): CanvasView | null {
  const zoom = begins ? Math.max(now.zoom, READ) : now.zoom
  const w = (now.w * now.zoom) / zoom
  const near = (middle: number, size: number, at: number, from: number, to: number) => {
    const [least, most] = [Math.max(at - NEAR / zoom, from - PIN / zoom), Math.min(at + NEAR / zoom, to + PIN / zoom)]
    return most - least > size ? at : Math.max(most - size / 2, Math.min(middle, least + size / 2))
  }
  const [x, y] = [now.x + now.w / 2, now.y + now.h / 2]
  const isAcross = Math.abs(at.x - x) <= w / 2 - PIN / zoom
  const to = { x: isAcross ? x : near(x, w, at.x, of.x, of.x + of.w), y: near(y, high / zoom, at.y, of.y, of.y + of.h) }
  if (to.x === x && to.y === y && zoom === now.zoom) return null
  return lineAt(to.x, to.y, w)
}

/** A line of the world, `w` wide, with this place in its middle: it says how large, and not how much is seen over it. */
export const lineAt = (x: number, y: number, w: number): CanvasView => ({ x: x - w / 2, y: y - 0.5, w, h: 1, pad: 0 })
export const isLineOf = (view: CanvasView): boolean => 'h' in view && view.h === 1

/** Over the screens that are gone to, and under them: at the most what a host keeps free for titles and the bar. */
const ITS_OWN = 60
/** No host draws anything larger, and none leaves less than this for what it shows: then it keeps nothing free. */
const [LARGEST, ROOM] = [4, 48]
/**
 * Whether the surface came to rest where `view` asks: then nobody moved it since. That all of it is in sight says
 * nothing: a person who made it smaller by hand sees all of it too.
 */
export function restsAt(view: CanvasView, region: Region, boards: readonly Rect[]): boolean {
  const { x, y, w, h, zoom } = region
  if ('all' in view || 'boards' in view) {
    const on = around(
      'all' in view ? boards : boards.filter((b) => view.boards.includes((b as { id?: string }).id ?? '')),
    )
    const pad = 2 * (view.pad ?? 24)
    const free = (side: number, less: number) => (side - less < ROOM ? side : side - less)
    // Titles and the bar have room of their own over them and under: how much of it only the host knows.
    const [wide, high] = [w * zoom, h * zoom]
    const across = Math.min(LARGEST, free(wide, pad) / on.w)
    const most = (high - pad - 2 * ITS_OWN < ROOM ? high : high - pad) / on.h
    const least = Math.max(ROOM, high - pad - 2 * ITS_OWN) / on.h
    const isThere =
      Math.abs(x + w / 2 - on.x - on.w / 2) * zoom < 3 && Math.abs(y + h / 2 - on.y - on.h / 2) * zoom < ITS_OWN
    return isThere && zoom < Math.min(across, most) * 1.02 && zoom > Math.min(across, least) * 0.98
  }
  if (!('w' in view)) return false
  const asked = Math.min((w * zoom) / view.w, (h * zoom) / view.h)
  const far = Math.max(Math.abs(x + w / 2 - view.x - view.w / 2), Math.abs(y + h / 2 - view.y - view.h / 2))
  return Math.abs(asked / zoom - 1) < 0.02 && far * zoom < 3
}

/**
 * From which zoom on a section's name is drawn: its words keep their size
 * while the lines come close, and under it they would lie on the screens
 * above. Null: at none.
 */
export function nameZoom(name: { x: number; y: number; text: string }, boards: readonly Rect[]): number | null {
  const long = name.text.length * WORDS.letter
  let least = 0
  for (const b of boards) {
    if (b.y >= name.y || b.x + b.w <= name.x) continue
    // It goes over it with enough room between the lines, or ends before it.
    const gap = name.y - b.y - b.h
    const over = gap > 0 ? (NAME + WORDS.gap) / gap : Number.POSITIVE_INFINITY
    const before = b.x > name.x ? long / (b.x - name.x) : Number.POSITIVE_INFINITY
    least = Math.max(least, Math.min(over, before))
  }
  return least < 8 ? least : null
}

/** The part of the world in view, in units, and how many dp one takes. */
export interface Region extends Rect {
  zoom: number
}

/** Whether all of `a` is in `b`. */
export const inside = (a: Rect, b: Rect): boolean =>
  a.x >= b.x && a.y >= b.y && a.x + a.w <= b.x + b.w && a.y + a.h <= b.y + b.h

const meet = (a: Rect, b: Rect): boolean => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h

export const inView = <T extends Rect>(boards: readonly T[], region: Region): T[] =>
  boards.filter((b) => meet(b, region))

/** The small map of a surface, as the host draws it: its longer side, the plate around it, and its distance to the edges. */
const MAP = { side: 132, small: 96, room: 600, plate: 8, edge: 12 }

/** Whether the map lies on `board`. */
export function mapCovers(boards: readonly Rect[], region: Region, board: Rect, wide: boolean): boolean {
  if (!region.w || !boards.length) return false
  const box = { w: region.w * region.zoom, h: region.h * region.zoom }
  const all = around(boards)
  const scale = (box.w < MAP.room ? MAP.small : MAP.side) / Math.max(all.w, all.h)
  const [w, h] = [all.w * scale + MAP.plate * 2, all.h * scale + MAP.plate * 2]
  const map = { x: wide ? MAP.edge : box.w - MAP.edge - w, y: box.h - MAP.edge - h, w, h }
  const { x, y, zoom } = region
  return meet(map, { x: (board.x - x) * zoom, y: (board.y - y) * zoom, w: board.w * zoom, h: board.h * zoom })
}
