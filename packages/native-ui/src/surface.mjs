/**
 * The arithmetic of `surface` in catalog.json, in plain JS: where things are
 * drawn on a Canvas, where its camera goes, which file of a picture is
 * taken, the board an arrow takes, and how large an HtmlView's page is
 * drawn. It is the reference that vectors/surface.json is made with
 * (scripts/gen-vectors.mjs), and what the test host and the web preview use:
 * no host of the iii app runs it, and no bundle has it unless it imports it.
 *
 * A place is [x, y], a rectangle {x, y, w, h}, a box [w, h], a camera
 * {x, y, zoom}. `box` and everything drawn are in dp, the world in units.
 */

/** `limits` of catalog.json that these rules use (a test holds them to it). */
export const MAX_ZOOM = 4
export const MAX_UNITS = 1_000_000
const MIN_PAGE = [240, 40]
const MAX_PAGE = [3840, 16384]
const MAX_STOPS = 8
export const MAX_PICTURE_ZOOM = 8
/** Under it a page that starts to play is too small to read and to touch. */
const LEAST_SCALE = 0.5

/** What stays in view of the whole box, and the least room that insets and pads may leave. */
const LEAST = 48
/** What is left free around a view by default. */
const PAD = 24
/** Between a board and its title, a title and a label over it, a place and the label under it. */
const OVER = 6
const UNDER = 10
/** Under this a board has no title. */
export const TITLED = 64
/** Under this a board has no pins; and how far from its middle one is tapped. */
const PINNED = 28
const NEAR_PIN = 24
/** The strip over a board that is its title's to tap, and how much of it, from the left, is the arrow's. */
const STRIP = 32
const ARROW = 40
/** Between the bar and its board, and the bar and the edges. */
const BAR = 12
/** Beside a page with handles. */
const HANDLE = 44

/** The line heights of the app's text roles (enums.textRole) at the default text size, as surface.words says them. */
export const LINES = Object.freeze({
  body: 20,
  strong: 20,
  large: 24,
  small: 16,
  smallStrong: 16,
  micro: 14,
  heading: 22,
  title: 24,
  display: 32,
  code: 18,
  codeSmall: 16,
  id: 18,
  idSmall: 16,
})

const clamp = (v, min, max) => Math.min(max, Math.max(min, v))
const isNumber = (v) => typeof v === 'number' && Number.isFinite(v)
const inWorld = (v) => isNumber(v) && Math.abs(v) <= MAX_UNITS
const titled = (b) => Boolean(b.title) || b.playable === true

// ── The world ───────────────────────────────────────────────────────────────

/** The boards that have a place: the others are skipped (surface.world). */
export function placed(boards) {
  return (Array.isArray(boards) ? boards : []).filter(
    (b) => b && [b.x, b.y, b.w, b.h].every(inWorld) && b.w > 0 && b.h > 0,
  )
}

/** The labels that have one. */
export const placedLabels = (labels) =>
  (Array.isArray(labels) ? labels : []).filter((l) => l && inWorld(l.x) && inWorld(l.y))

/** The smallest rectangle around `rects`; null with none. */
export function around(rects) {
  if (!rects.length) return null
  const x = Math.min(...rects.map((r) => r.x))
  const y = Math.min(...rects.map((r) => r.y))
  const right = Math.max(...rects.map((r) => r.x + (r.w ?? 0)))
  const bottom = Math.max(...rects.map((r) => r.y + (r.h ?? 0)))
  return { x, y, w: right - x, h: bottom - y }
}

/** The whole box: every board, and the place of every label. */
export const wholeBox = ({ boards, labels }) => around([...placed(boards), ...placedLabels(labels)])

// ── The camera ──────────────────────────────────────────────────────────────

/** The box less inset. A side that isn't above 0 is 0, and an axis left with less than 48 dp has none; start is at the right in `rtl`. */
export function freeArea([w, h], inset = {}, rtl = false) {
  const side = (name) => (inset?.[name] > 0 ? inset[name] : 0)
  let [left, right] = rtl ? [side('end'), side('start')] : [side('start'), side('end')]
  let [top, bottom] = [side('top'), side('bottom')]
  if (w - left - right < LEAST) left = right = 0
  if (h - top - bottom < LEAST) top = bottom = 0
  return { x: left, y: top, w: w - left - right, h: h - top - bottom }
}

/** Where a place of the world is drawn in the box. */
export const drawn = (camera, x, y) => [(x - camera.x) * camera.zoom, (y - camera.y) * camera.zoom]
/** The place of the world under a point of the box. */
export const under = (camera, px, py) => [camera.x + px / camera.zoom, camera.y + py / camera.zoom]

/** Where a rectangle of the world is drawn. */
export function drawnRect(camera, { x, y, w, h }) {
  const [left, top] = drawn(camera, x, y)
  return { x: left, y: top, w: w * camera.zoom, h: h * camera.zoom }
}

/** What the event `region` says of a camera: the part of the world in the free area, and the zoom. */
export function regionOf(camera, free) {
  const [x, y] = under(camera, free.x, free.y)
  return [x, y, free.w / camera.zoom, free.h / camera.zoom, camera.zoom]
}

/** The camera that shows `rect` as large as all of it fits in the free area, less pad on every side and `top` and `bottom` more. */
function fit(free, rect, { pad, top = 0, bottom = 0 }) {
  let [sides, over, below] = [pad, pad + top, pad + bottom]
  if (free.w - 2 * sides < LEAST) sides = 0
  if (free.h - over - below < LEAST) over = below = 0
  const room = { x: free.x + sides, y: free.y + over, w: free.w - 2 * sides, h: free.h - over - below }
  return { room, zoom: Math.min(room.w / rect.w, room.h / rect.h) }
}

/**
 * What the words take, in dp, over a y of the world and under one: [y, dp].
 * Of those that take the same, the one furthest out: the others fit when it does.
 */
function wordsOf({ boards, labels }, lines) {
  const at = placed(boards).filter(titled)
  const title = OVER + lines.smallStrong
  const over = new Map()
  const below = new Map()
  const takes = (list, dp, y, further) => list.set(dp, list.has(dp) ? further(list.get(dp), y) : y)
  for (const b of at) takes(over, title, b.y, Math.min)
  for (const l of placedLabels(labels)) {
    if (l.place === 'below') {
      takes(below, UNDER + (lines[l.role] ?? lines.strong) + (l.detail ? lines.small : 0), l.y, Math.max)
    } else {
      const onTitles = at.some((b) => Math.abs(b.y - l.y) <= 0.5)
      takes(over, (onTitles ? title : 0) + OVER + (lines[l.role] ?? lines.heading), l.y, Math.min)
    }
  }
  return { over: [...over], below: [...below] }
}

/**
 * The whole box and its words, as large as all of them fit (surface.view, all): the zoom, and the room that is left
 * for the box itself at the zoom it goes in at. A word asks for room at an end only for what it takes past the box.
 */
function fitAll(whole, world, free, pad, lines) {
  let { over, below } = wordsOf(world, lines)
  const bottom = whole.y + whole.h
  const most = (list) => Math.max(0, ...list.map(([dp]) => dp))
  const sides = free.w - 2 * pad < LEAST ? 0 : pad
  let ends = pad
  if (free.h - 2 * pad - most(over) - most(below) < LEAST) {
    ends = 0
    over = below = []
  }
  const [w, h] = [free.w - 2 * sides, free.h - 2 * ends]
  let zoom = w / whole.w
  for (const [above, y] of [[0, whole.y], ...over]) {
    for (const [under, to] of [[0, bottom], ...below]) {
      if (to > y) zoom = Math.min(zoom, (h - above - under) / (to - y))
    }
  }
  const roomAt = (z) => {
    const top = Math.max(0, ...over.map(([dp, y]) => dp - (y - whole.y) * z))
    return {
      ...{ x: free.x + sides, y: free.y + ends + top, w },
      h: h - top - Math.max(0, ...below.map(([dp, y]) => dp - (bottom - y) * z)),
    }
  }
  return { zoom, roomAt }
}

/** All's zoom, from which the smallest one follows; 1 with nothing in the world. */
function zoomOfAll(world, free, lines) {
  const whole = wholeBox(world)
  return whole ? Math.min(MAX_ZOOM, fitAll(whole, world, free, PAD, lines).zoom) : 1
}

/** Between half of all's zoom and limits.maxCanvasZoom. */
export const zoomWithin = (zoom, world, free, lines = LINES) => clamp(zoom, zoomOfAll(world, free, lines) / 2, MAX_ZOOM)

/** `camera` moved by the least that keeps something of the whole box in the free area (surface.camera). */
export function hold(camera, world, free) {
  const whole = wholeBox(world)
  if (!whole) return camera
  const along = (at, from, size, start, room) => {
    const m = Math.min(LEAST, size * camera.zoom)
    return clamp(at, from - (start + room - m) / camera.zoom, from + size - (start + m) / camera.zoom)
  }
  return {
    x: along(camera.x, whole.x, whole.w, free.x, free.w),
    y: along(camera.y, whole.y, whole.h, free.y, free.h),
    zoom: camera.zoom,
  }
}

/** The camera with the middle of `rect` in the middle of `room`, at `zoom` within its limits, then held. */
function centred(rect, room, zoom, world, free, lines) {
  const z = zoomWithin(zoom, world, free, lines)
  const camera = {
    x: rect.x + rect.w / 2 - (room.x + room.w / 2) / z,
    y: rect.y + rect.h / 2 - (room.y + room.h / 2) / z,
    zoom: z,
  }
  return hold(camera, world, free)
}

/** `camera` with its zoom times `n` around a point of the box, then held (surface.moving). */
export function enlarge(camera, n, [px, py], world, free, lines = LINES) {
  const zoom = zoomWithin(camera.zoom * n, world, free, lines)
  const [x, y] = under(camera, px, py)
  return hold({ x: x - px / zoom, y: y - py / zoom, zoom }, world, free)
}

/**
 * Where `view` takes the camera (surface.view); null when it asks for
 * nothing, or waits for boards that aren't there. `from`: the camera now
 * (for `{by}`). `selected`: the ids, `bar`: its height when there is
 * something in it, `kept`: what barRoom said while this view holds. `most`:
 * the largest zoom for `{boards}`, of a page that plays (toPlay).
 */
export function goTo(view, { world, free, from, selected = [], bar = 0, kept = 0, lines = LINES, most = MAX_ZOOM }) {
  if (view === null || typeof view !== 'object') return null
  const { all, boards, by } = view
  const pad = view.pad ?? PAD
  if (all === true) {
    const whole = wholeBox(world)
    if (!whole) return null
    const { zoom, roomAt } = fitAll(whole, world, free, pad, lines)
    return centred(whole, roomAt(zoomWithin(zoom, world, free, lines)), zoom, world, free, lines)
  }
  if (Array.isArray(boards)) {
    const there = placed(world.boards).filter((b) => boards.includes(b.id))
    const rect = around(there)
    if (!rect) return null
    const top = there.some(titled) ? OVER + lines.smallStrong : 0
    const tall = barRoom(view, { world, selected, bar, kept })
    const bottom = tall ? BAR + tall : 0
    const { room, zoom } = fit(free, rect, { pad, top, bottom })
    return centred(rect, room, Math.min(zoom, most), world, free, lines)
  }
  if ([view.x, view.y, view.w, view.h].every(isNumber) && view.w > 0 && view.h > 0) {
    const { room, zoom } = fit(free, view, { pad })
    return centred(view, room, zoom, world, free, lines)
  }
  if (by > 0 && from) return enlarge(from, by, [free.x + free.w / 2, free.y + free.h / 2], world, free, lines)
  return null
}

/**
 * How tall a bar `view` makes room for (surface.view), 0 for none. While it
 * holds, give back as `kept` what this said last: once it made room, a bar
 * that goes, with nothing of the view selected any more, moves nothing.
 */
export function barRoom(view, { world, selected = [], bar = 0, kept = 0 }) {
  if (!Array.isArray(view?.boards)) return 0
  const stands = placed(world.boards).some((b) => view.boards.includes(b.id) && selected.includes(b.id))
  return bar && stands ? bar : kept
}

/** The surface moved by a finger's (dx, dy), or by a wheel's, which goes the other way. */
export const drag = (camera, [dx, dy], world, free) =>
  hold({ ...camera, x: camera.x - dx / camera.zoom, y: camera.y - dy / camera.zoom }, world, free)
export const scroll = (camera, [dx, dy], world, free) => drag(camera, [-dx, -dy], world, free)

/** A wheel's turn in dp: a mouse's notch is 64, and a line, where the system counts those, a third of one. */
export const wheelDp = (turn, counts) => turn * ({ notches: 64, lines: 64 / 3 }[counts] ?? 1)

/** How many times larger the wheel makes it with Ctrl or Cmd, for `dy` dp. */
export const wheelZoom = (dy) => Math.exp(-dy / 240)

/** Two fingers, from two points of the box to two others: enlarge around their middle, then go with it. */
export function pinch(camera, [a, b], [c, d], world, free, lines = LINES) {
  const middle = ([ax, ay], [bx, by]) => [(ax + bx) / 2, (ay + by) / 2]
  const apart = ([ax, ay], [bx, by]) => Math.hypot(bx - ax, by - ay)
  const p = middle(a, b)
  const q = middle(c, d)
  const zoom = zoomWithin((camera.zoom * apart(c, d)) / apart(a, b), world, free, lines)
  const [x, y] = under(camera, ...p)
  return hold({ x: x - q[0] / zoom, y: y - q[1] / zoom, zoom }, world, free)
}

/** The node's box changed and no view holds: the unit in the middle of the free area stays there. */
export function resized(camera, before, after, world) {
  const [x, y] = under(camera, before.x + before.w / 2, before.y + before.h / 2)
  const { zoom } = camera
  return hold({ x: x - (after.x + after.w / 2) / zoom, y: y - (after.y + after.h / 2) / zoom, zoom }, world, after)
}

const isWhole = (at, free) =>
  at.x >= free.x && at.y >= free.y && at.x + at.w <= free.x + free.w && at.y + at.h <= free.y + free.h

/** The zoom at which the page of a board that plays is drawn at its own size: its scale is the zoom over this. */
export const pageZoom = (board, page) => clamp(isNumber(page?.w) ? page.w : board.w, MIN_PAGE[0], MAX_PAGE[0]) / board.w

/**
 * Where a board that starts to play takes the camera (surface.playing):
 * nowhere when it is whole in the free area and its page is drawn at half its
 * size or more; else to it, with the page no larger than its size. `given` as
 * goTo's.
 */
export function toPlay(camera, board, page, given) {
  const most = pageZoom(board, page)
  if (isWhole(drawnRect(camera, board), given.free) && camera.zoom / most >= LEAST_SCALE) return camera
  return goTo({ boards: [board.id] }, { ...given, most }) ?? camera
}

/** What an arrow's new board asks: when it isn't whole in the free area, the least move that shows it with 24 dp around (surface.keys). */
export function bringIn(camera, board, world, free) {
  const at = drawnRect(camera, board)
  if (isWhole(at, free)) return camera
  const move = (from, size, start, room) => {
    if (size + 2 * PAD > room) return from + size / 2 - (start + room / 2)
    return from - clamp(from, start + PAD, start + room - PAD - size)
  }
  return scroll(camera, [move(at.x, at.w, free.x, free.w), move(at.y, at.h, free.y, free.h)], world, free)
}

// ── What is tapped, and the arrows ──────────────────────────────────────────

/** What a tap at a point of the box says when no bar, pin, title or label is there: `press`'s arguments. */
export function pressAt(camera, boards, [px, py]) {
  const [x, y] = under(camera, px, py)
  const board = placed(boards).findLast((b) => x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h)
  return board ? [board.id, clamp((x - board.x) / board.w, 0, 1), clamp((y - board.y) / board.h, 0, 1)] : [null, x, y]
}

/**
 * What a tap at a point of the box says (surface.press): the event, of those
 * in `hears`, and its arguments. No page is over a pin of `playing`, the
 * board that plays. What this doesn't know goes before or after: the bar and
 * the map first; a label, whose words only the host can measure, and the page
 * that plays where this says `press`.
 */
export function tapAt(camera, { boards, pins = [] }, [px, py], { hears = ['press'], playing } = {}) {
  const all = placed(boards)
  if (hears.includes('open')) {
    const near = pins
      .flatMap((pin) => {
        const board = all.find((b) => b.id === pin.board)
        const r = board && drawnRect(camera, board)
        if (!r || r.w < PINNED || board.id === playing) return []
        const at = [r.x + clamp(pin.x, 0, 1) * r.w, r.y + clamp(pin.y, 0, 1) * r.h]
        return [{ id: pin.id, far: Math.hypot(at[0] - px, at[1] - py) }]
      })
      .filter(({ far }) => far <= NEAR_PIN)
      .sort((a, b) => a.far - b.far)[0]
    if (near) return ['open', near.id]
  }
  /** The last board whose title is under the point, `wide` of it from the left. */
  const titleAt = (wide, which) =>
    all.findLast((b) => {
      const r = drawnRect(camera, b)
      return which(b) && r.w >= TITLED && px >= r.x && px <= r.x + Math.min(wide, r.w) && py >= r.y - STRIP && py < r.y
    })
  const arrow = hears.includes('play') && titleAt(ARROW, (b) => b.playable === true)
  if (arrow) return ['play', arrow.id]
  const title = hears.includes('select') && titleAt(Number.POSITIVE_INFINITY, titled)
  if (title) return ['select', title.id]
  return ['press', ...pressAt(camera, boards, [px, py])]
}

const AXES = { left: [-1, 0], right: [1, 0], up: [0, -1], down: [0, 1] }
const middleOf = (r) => [r.x + r.w / 2, r.y + r.h / 2]

/**
 * The id of the board that the arrow `way` takes (surface.nearest), or null.
 * `middle`: the place of the world in the middle of the free area, from
 * which the first one is taken when none is selected.
 */
export function nearest(boards, selected, way, middle) {
  const all = placed(boards)
  const from = around(all.filter((b) => selected.includes(b.id)))
  let best = null
  let least = Number.POSITIVE_INFINITY
  const [sx, sy] = from ? middleOf(from) : middle
  const [ax, ay] = AXES[way]
  for (const b of all) {
    if (selected.includes(b.id)) continue
    const [bx, by] = middleOf(b)
    const [dx, dy] = [bx - sx, by - sy]
    const along = dx * ax + dy * ay
    const across = Math.abs(dx * ay) + Math.abs(dy * ax)
    if (from && !(along > 0 && across <= along)) continue
    const far = from ? along + 2 * across : Math.hypot(dx, dy)
    if (far < least) [best, least] = [b.id, far]
  }
  return best
}

// ── Pictures ────────────────────────────────────────────────────────────────

/**
 * Which of a picture's widths is used for a board drawn at `zoom` on a
 * screen of `density` (surface.pictures): `asks` the one to fetch (null
 * when one that is there will do), `draws` the one shown until then.
 */
export function pictureFor(widths, board, zoom, density, has = []) {
  const need = Math.floor(board.w * zoom * density)
  const up = [...widths].sort((a, b) => a - b)
  const takes = up.find((w) => w >= need) ?? up.at(-1) ?? null
  const there = [...has].sort((a, b) => a - b)
  const enough = there.find((w) => w >= takes)
  return { need, takes, asks: enough === undefined ? takes : null, draws: enough ?? there.at(-1) ?? null }
}

// ── The outline ─────────────────────────────────────────────────────────────

/**
 * What the line around the selected `boards` goes around, its inner edge
 * (surface.look, selected): one board, 3 dp outside; several, 7 dp outside
 * them and their titles.
 */
export function outlineOf(camera, boards, lines = LINES) {
  const drawnAt = boards.map((b) => drawnRect(camera, b))
  const several = boards.length > 1
  const titles = drawnAt.flatMap((r, i) =>
    several && titled(boards[i]) && r.w >= TITLED ? [{ x: r.x, y: r.y - OVER - lines.smallStrong }] : [],
  )
  const rect = around([...drawnAt, ...titles])
  const out = several ? 7 : 3
  return rect && { x: rect.x - out, y: rect.y - out, w: rect.w + 2 * out, h: rect.h + 2 * out }
}

// ── The bar ─────────────────────────────────────────────────────────────────

/** The bar's plate, `size` [w, h] with its padding, by a board (surface.bar): {x, y, w, h}, or null when it isn't drawn. */
export function barAt(camera, board, size, free, { playing = false, lines = LINES } = {}) {
  const at = drawnRect(camera, board)
  const seen = at.x < free.x + free.w && at.x + at.w > free.x && at.y < free.y + free.h && at.y + at.h > free.y
  if (!seen) return null
  const w = Math.min(size[0], free.w - 2 * BAR)
  const h = size[1]
  const x = clamp(at.x + at.w / 2 - w / 2, free.x + BAR, free.x + free.w - BAR - w)
  const inside = (y) => y >= free.y + BAR && y + h <= free.y + free.h - BAR
  const title = titled(board) && at.w >= TITLED ? OVER + lines.smallStrong : 0
  for (const y of [at.y + at.h + BAR, at.y - title - BAR - h]) if (inside(y)) return { x, y, w, h }
  return playing ? null : { x, y: free.y + free.h - BAR - h, w, h }
}

// ── An HtmlView's page ──────────────────────────────────────────────────────

/** The size a page is laid out at, and how it is drawn in the box (surface.page): `w` and `h` its own, `scale`, and where. */
export function placePage([bw, bh], page, { resize = false } = {}) {
  const side = resize ? HANDLE : 0
  const room = { x: side, w: bw - 2 * side, h: bh }
  const w = clamp(page.w, MIN_PAGE[0], MAX_PAGE[0])
  const given = isNumber(page.h) ? clamp(page.h, MIN_PAGE[1], MAX_PAGE[1]) : undefined
  const scale = Math.min(1, room.w / w, given === undefined ? 1 : room.h / given)
  const h = given ?? room.h / scale
  return {
    w,
    h,
    scale,
    at: { x: room.x + (room.w - w * scale) / 2, y: (room.h - h * scale) / 2, w: w * scale, h: h * scale },
  }
}

/** A handle let go `moved` dp further out than where it was taken (surface.resize): the page's new size, in whole dp. */
export function resizeTo(page, scale, moved, { min, max, stops = [] }) {
  const [least, most] = [Math.max(min, MIN_PAGE[0]), Math.min(max, MAX_PAGE[0])]
  let w = Math.round(clamp(page.w + (2 * moved) / scale, least, most))
  const there = stops.filter((s) => isNumber(s?.w) && s.w >= min && s.w <= max).slice(0, MAX_STOPS)
  const near = there.filter((s) => Math.abs(s.w - w) <= 24).sort((a, b) => Math.abs(a.w - w) - Math.abs(b.w - w))[0]
  if (near) w = near.w
  const tall = there.filter((s) => isNumber(s.h)).sort((a, b) => a.w - b.w)
  if (!tall.length) return page.h === undefined ? { w } : { w, h: page.h }
  if (near?.h !== undefined) return { w, h: near.h }
  const after = tall.findIndex((s) => s.w >= w)
  if (after < 0) return { w, h: tall.at(-1).h }
  if (after === 0) return { w, h: tall[0].h }
  const [a, b] = [tall[after - 1], tall[after]]
  return { w, h: Math.round(a.h + ((b.h - a.h) * (w - a.w)) / (b.w - a.w)) }
}

// ── A part of a picture (media.region), and Compare ─────────────────────────

/** A region as the host reads it: cut to the picture; null when it is not one, or nothing of it is on the picture. */
export function readRegion(region) {
  if (!Array.isArray(region) || region.length !== 4) return null
  if (!region.every(isNumber)) return null
  const [x, y, w, h] = region
  if (!(w > 0 && h > 0)) return null
  const [left, top] = [clamp(x, 0, 1), clamp(y, 0, 1)]
  const [right, bottom] = [clamp(x + w, 0, 1), clamp(y + h, 0, 1)]
  return right > left && bottom > top ? [left, top, right - left, bottom - top] : null
}

/** Where `picture` goes in `box` to show `region`: `media.region`. */
export function placeRegion(box, picture, region) {
  const [bw, bh] = box
  const [pw, ph] = picture
  const whole = Math.min(bw / pw, bh / ph)
  const [rx, ry, rw, rh] = readRegion(region) ?? [0, 0, 1, 1]
  const scale = clamp(Math.min(bw / (rw * pw), bh / (rh * ph)), whole, whole * MAX_PICTURE_ZOOM)
  /** Along one side: `size` the picture's there, `middle` the region's. */
  const place = (room, size, middle) =>
    size > room ? clamp(room / 2 - middle * size, room - size, 0) : (room - size) / 2
  const x = place(bw, pw * scale, rx + rw / 2)
  const y = place(bh, ph * scale, ry + rh / 2)
  const inView = (at, room, size) => (size > room ? [-at / size, room / size] : [0, 1])
  const [vx, vw] = inView(x, bw, pw * scale)
  const [vy, vh] = inView(y, bh, ph * scale)
  return { scale, x, y, view: [vx, vy, vw, vh] }
}

/**
 * A Compare's frame in `box` [w, h], h null where nothing gives it a height,
 * and where its two pictures are in it. `shapes`: {before, after}, each one's
 * width over height, missing while it isn't there.
 */
export function placeCompare([bw, bh], shapes, { region, fit = 'contain', aspect } = {}) {
  const part = readRegion(region)
  const shape = (shapes.after || shapes.before || aspect || 1) * (part ? part[2] / part[3] : 1)
  const covers = fit === 'cover' && bh !== null
  const w = covers || bh === null ? bw : Math.min(bw, bh * shape)
  const h = covers ? bh : w / shape
  const at = (own) => {
    if (!own) return null
    if (part) {
      const { scale, x, y } = placeRegion([w, h], [own, 1], part)
      return { x, y, w: own * scale, h: scale }
    }
    const wide = covers ? Math.max(w, h * own) : w
    return { x: (w - wide) / 2, y: 0, w: wide, h: wide / own }
  }
  return { frame: [w, h], before: at(shapes.before), after: at(shapes.after) }
}
