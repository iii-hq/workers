/**
 * vectors/screen.json (gen-vectors.mjs says what each list holds): what catalogue 9 says of a RemoteScreen as numbers, worked
 * out by a reference implementation of remoteScreen.foot, drag and sight and of media.mark, and its cases.
 */
import { placeRegion, readRegion } from '../src/surface.mjs'

// ── remoteScreen.drag ───────────────────────────────────────────────────────

/** How far the finger goes before it says a way, dp. */
const WAY = 16

/**
 * The ways a gesture says: [[ms, "up" | "down"]]. `path`: [ms, [x, y] of each finger that is down]; no finger ends the
 * gesture, and the next begins with a first one. `hold`: how long a finger rests to be a long press, or null.
 */
export function waysOf(path, slop, hold = null) {
  const said = []
  let g = null
  for (const [t, ...fingers] of path) {
    if (!fingers.length) {
      g = null
      continue
    }
    if (!g) {
      const [x, y] = fingers[0]
      g = { x, y, t, far: y, scrolls: fingers.length > 1 ? false : null, way: null }
      continue
    }
    const [x, y] = fingers[0]
    // A finger that rests is held as its time comes, before it goes anywhere.
    if (fingers.length > 1 || (g.scrolls === null && hold !== null && t - g.t >= hold)) g.scrolls = false
    if (g.scrolls === null && Math.hypot(x - g.x, y - g.y) > slop) g.scrolls = Math.abs(y - g.y) > Math.abs(x - g.x)
    if (!g.scrolls) continue
    const by = y - g.far
    if (g.way === null ? Math.abs(by) >= WAY : g.way === 'up' ? by >= WAY : by <= -WAY) {
      g.way = by < 0 ? 'up' : 'down'
      g.far = y
      said.push([t, g.way])
    } else if (g.way !== null) g.far = g.way === 'up' ? Math.min(g.far, y) : Math.max(g.far, y)
  }
  return said
}

/** One finger down at the first of `ys` and on through the rest, a point every 20 ms, then off. */
const finger = (ys, { x = 200, from = 0 } = {}) => [
  ...ys.map((y, i) => [from + i * 20, Array.isArray(y) ? y : [x, y]]),
  [from + ys.length * 20],
]

const DRAGS = [
  ['up', finger([600, 590, 580, 560, 500])],
  ['down', finger([300, 310, 320, 340, 400])],
  ['16 dp to the dot', finger([600, 591, 584])],
  ['less than 16 dp says nothing', finger([600, 591, 585])],
  ['one jump past both', finger([600, 540])],
  ['back by 16 from the farthest, not from where it said its way', finger([600, 580, 500, 480, 495, 496, 520])],
  ['back by less, again and again', finger([600, 500, 515, 500, 515, 480, 495, 470])],
  ['up, down and up in one gesture', finger([600, 560, 500, 520, 560, 550, 544, 500])],
  ['the farthest counts between two points of the same way', finger([600, 580, 570, 560, 575, 577])],
  ['a little up, then down: from where it came down', finger([600, 588, 600, 612, 615, 616, 640])],
  [
    'sideways first: nothing to its end',
    finger([
      [200, 600],
      [209, 600],
      [260, 600],
      [260, 500],
      [260, 300],
    ]),
  ],
  [
    'as far sideways as up: no scroll',
    finger([
      [200, 600],
      [207, 593],
      [207, 500],
      [207, 400],
    ]),
  ],
  [
    'up, and a little sideways',
    finger([
      [200, 600],
      [205, 592],
      [208, 580],
      [240, 560],
    ]),
  ],
  [
    'sideways after it began: still a scroll',
    finger([
      [200, 600],
      [200, 580],
      [320, 578],
      [320, 595],
      [320, 620],
    ]),
  ],
  [
    'sideways within the slop, then up',
    finger([
      [200, 600],
      [206, 600],
      [206, 594],
      [206, 580],
    ]),
  ],
  ['a slop wider than 16 dp', finger([600, 582, 581, 575]), 24],
  ['past a wide slop, the way at once', finger([600, 582, 575, 560]), 24],
  [
    'the next gesture says its first way again',
    [...finger([600, 560, 500]), ...finger([600, 560, 500], { from: 400 })],
  ],
  ['two gestures, two ways', [...finger([600, 560, 500]), ...finger([300, 340, 400], { from: 400 })]],
  ['one that ends before it says a way changes nothing', [...finger([600, 560]), ...finger([600, 590], { from: 400 })]],
  [
    'a second finger: nothing from then on, also when it is off again',
    [
      ...[
        [0, [200, 600]],
        [20, [200, 590]],
        [40, [200, 580]],
        [60, [200, 570], [260, 600]],
      ],
      ...[[80, [200, 620], [260, 600]], [100, [200, 640]], [120, [200, 700]], [140, [200, 600]], [160]],
    ],
  ],
  [
    'a second finger before the first says its way',
    [
      [0, [200, 600]],
      [20, [200, 595]],
      [40, [200, 594], [260, 600]],
      [60, [200, 560], [260, 566]],
      [80, [200, 500]],
      [100],
    ],
  ],
  ['two at once', [[0, [200, 600], [260, 600]], [20, [200, 560], [260, 560]], [40, [200, 500], [260, 500]], [60]]],
  ['after a long press', [[0, [200, 600]], [300, [200, 602]], [700, [200, 580]], [720, [200, 500]], [740]], 8, 500],
  ['nobody listens to a long press', [[0, [200, 600]], [300, [200, 602]], [700, [200, 580]], [720, [200, 500]], [740]]],
  [
    'a scroll that rests is no long press',
    [[0, [200, 600]], [100, [200, 580]], [900, [200, 580]], [920, [200, 600]], [940]],
    8,
    500,
  ],
]

// ── remoteScreen.foot ───────────────────────────────────────────────────────

/** How high the foot of a node `height` dp high is, for the prop as it came. */
export const footOf = (foot, height) =>
  typeof foot === 'number' && Number.isFinite(foot) ? Math.min(Math.max(foot, 0), height / 2) : 0

/** Off a whole pixel by the arithmetic alone. */
const HAIR = 1e-6

/**
 * The row that the foot goes on from: its number in the picture, its first and last pixel in view, and from where to where
 * it is in the page's box, dp. Null when it isn't at the box's end.
 */
export function rowOf(box, picture, region) {
  const { scale, x, y } = placeRegion(box, picture, region)
  const [w, h] = picture.map((side) => side * scale)
  if (box[1] - (y + h) > 1 + HAIR) return null
  const [left, right] = [Math.max(x, 0), Math.min(x + w, box[0])]
  const last = (at) => Math.ceil(at / scale - HAIR) - 1
  return {
    row: Math.min(last(Math.min(y + h, box[1]) - y), picture[1] - 1),
    pixels: [Math.floor((left - x) / scale + HAIR), last(right - x)],
    at: [left, right],
  }
}

const PARTS = 8
const rgb = (hex) => [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16))
const hex = (c) => `#${c.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`

/** The eight colours of a row of pixels: each part's mean, a pixel that lies in two by how much of it is in each. */
export function inkOf(pixels) {
  const wide = pixels.length / PARTS
  return Array.from({ length: PARTS }, (_, i) => {
    const sum = [0, 0, 0]
    for (let p = Math.floor(i * wide); p < Math.min(Math.ceil((i + 1) * wide), pixels.length); p++) {
      const share = Math.min(p + 1, (i + 1) * wide) - Math.max(p, i * wide)
      for (const [c, v] of rgb(pixels[p]).entries()) sum[c] += (v * share) / wide
    }
    return hex(sum)
  })
}

/** The colour drawn at `at`, 0 the first pixel in view's left and 1 the last one's right. */
export function inkAt(colours, at) {
  const place = Math.min(Math.max(at * PARTS - 0.5, 0), PARTS - 1)
  const i = Math.min(Math.floor(place), PARTS - 2)
  const [a, b] = [colours[i], colours[i + 1]].map(rgb)
  return hex(a.map((v, c) => v + (b[c] - v) * (place - i)))
}

/** The longest that new colours wait, ms. */
const EVERY = 250

/** When the row is read, for news of it at these times. */
export function readsOf(news) {
  const reads = []
  for (const t of news) {
    // One that is still to come has this in it too.
    if (reads.length && reads.at(-1) > t) continue
    reads.push(Math.max(t, (reads.at(-1) ?? Number.NEGATIVE_INFINITY) + EVERY))
  }
  return reads
}

const FEET = [
  ['a bar', 64, 700],
  ['half of the node at most', 500, 700],
  ['exactly half', 350, 700],
  ['none', 0, 700],
  ['below 0', -40, 700],
  ['no number', '64', 700],
  ['nothing', null, 700],
  ['in a node that is lower than two of it', 64, 100],
]

const ROWS = [
  ['a page that fills its box', [360, 576], [720, 1152], null],
  ['one with a pixel to a dp', [360, 576], [360, 576], null],
  ['bars above and below: none', [360, 576], [1280, 800], null],
  ['1 dp of ground under it still counts', [400, 302], [800, 600], null],
  ['more than that: none', [400, 304], [800, 600], null],
  ['bars on both sides: as wide as the page', [800, 576], [720, 1152], null],
  ['enlarged, its middle in view', [360, 576], [720, 1152], [0.25, 0.25, 0.5, 0.5]],
  ['enlarged, its end in view', [360, 576], [720, 1152], [0.5, 0.5, 0.5, 0.5]],
  ['enlarged, its beginning in view', [360, 576], [720, 1152], [0, 0, 0.5, 0.5]],
  ['a wide page enlarged until it reaches the end', [360, 540], [1200, 800], [0, 0, 0.25, 1]],
  ['a wide page enlarged, and not enough', [360, 540], [1200, 800], [0, 0, 0.8, 1]],
  ['part of a pixel in view is that pixel', [300, 300], [100, 100], [0.105, 0.105, 0.5, 0.5]],
]

const LIGHT = '#f4f4f0'
const DARK = '#202124'
const eight = ['#e63c3c', '#e68c3c', '#dcd246', '#5ac85a', '#46bec8', '#4664dc', '#9650d2', '#e664aa']
const every = (n, of) => Array.from({ length: n }, (_, i) => of(i))

const INKS = [
  ['one colour', every(8, () => LIGHT)],
  ['a pixel to a part', eight],
  ['three pixels to a part', eight.flatMap((c) => [c, c, c])],
  ['words on a page: neither the ground nor the ink', every(32, (i) => (i > 7 && i < 24 && i % 2 ? DARK : LIGHT))],
  ['black on the left, white on the right', every(16, (i) => (i < 8 ? '#000000' : '#ffffff'))],
  ['the mean is of the numbers as they are written', every(8, () => ['#ff0000', '#00ff00']).flat()],
  ['fewer pixels than parts', [DARK, LIGHT]],
  ['one pixel', ['#4664dc']],
  ["as many as eight doesn't divide", every(12, (i) => (i < 6 ? '#000000' : '#c0c0c0'))],
]

const film = (from, to, ms) => every(Math.floor((to - from) / ms) + 1, (i) => from + i * ms)

const READS = [
  ['a page at rest', [0]],
  ['one picture long after another', [0, 1000, 5000]],
  ['30 a second, and what came last', film(0, 600, 33)],
  ['60 a second', film(0, 300, 16)],
  ['two at once', [0, 3]],
  ['one while the next reading waits', [0, 100, 200]],
  ['as slow as it reads', [0, 260, 520, 780]],
  ['a little faster', [0, 240, 480, 720]],
  ['a rest between two moves', [0, 40, 80, 900, 940]],
]

// ── media.mark ──────────────────────────────────────────────────────────────

/** Between the part and its outline's inner edge, dp. */
const GAP = 3

/** The part that is marked, the outline's inner edge in dp of the box, and whether it is open at the box's end. */
export function markOf(box, picture, region, mark) {
  const part = readRegion(mark)
  if (!part) return { part: null }
  const { scale, x, y } = placeRegion(box, picture, region)
  const [w, h] = picture.map((side) => side * scale)
  const [left, top] = [x + part[0] * w, y + part[1] * h]
  const end = top + part[3] * h
  return {
    part,
    line: [left - GAP, top - GAP, part[2] * w + 2 * GAP, part[3] * h + 2 * GAP],
    open: end > box[1] + 0.5,
  }
}

const whole = [360, 576]
const page = [720, 1152]
const MARKS = [
  ['a button', whole, page, null, [0.25, 0.5, 0.5, 0.125]],
  ['the whole picture', whole, page, null, [0, 0, 1, 1]],
  ['between bars', [400, 600], [1200, 900], null, [0.5, 0.5, 0.25, 0.25]],
  ['past the right and the end: cut', whole, page, null, [0.75, 0.875, 0.5, 0.5]],
  ['past the left and the top: cut', whole, page, null, [-0.25, -0.5, 0.5, 0.75]],
  ['enlarged: the line is as far from it as before', whole, page, [0.25, 0.25, 0.5, 0.5], [0.375, 0.375, 0.25, 0.125]],
  ['enlarged, and cut by the end of the box: open', whole, page, [0.25, 0.25, 0.5, 0.5], [0.375, 0.625, 0.25, 0.25]],
  ['at the end of the picture: not open', whole, page, null, [0.25, 0.875, 0.5, 0.125]],
  ['out of view, still a mark', whole, page, [0, 0, 0.5, 0.5], [0.75, 0.75, 0.125, 0.125]],
  ['no width', whole, page, null, [0.5, 0.5, 0, 0.25]],
  ['a height below 0', whole, page, null, [0.5, 0.5, 0.25, -0.25]],
  ['all off the right', whole, page, null, [1, 0.5, 0.25, 0.25]],
  ['all above', whole, page, null, [0.25, -0.5, 0.25, 0.5]],
  ['three numbers', whole, page, null, [0.25, 0.25, 0.5]],
  ['five numbers', whole, page, null, [0.25, 0.25, 0.5, 0.5, 1]],
  ['a word among them', whole, page, null, [0.25, 0.25, '0.5', 0.5]],
  ['null among them', whole, page, null, [0.25, null, 0.5, 0.5]],
  ['an object', whole, page, null, { x: 0.25, y: 0.25, w: 0.5, h: 0.5 }],
  ['a string', whole, page, null, '0.25,0.25,0.5,0.5'],
  ['nothing', whole, page, null, null],
]

// ── remoteScreen.sight ──────────────────────────────────────────────────────

/** How near to a place counts as there, dp, and how long out of there one still runs, ms. */
const NEAR = 120
const GRACE = 250

/** Whether `box` is in all of `ports`, or that near to each, on each side by itself. */
export const nearAll = (box, ports) =>
  ports.every((port) =>
    [0, 1].every((i) => box[i] - (port[i] + port[i + 2]) <= NEAR && port[i] - (box[i] + box[i + 2]) <= NEAR),
  )

/** When a view starts and stops: [[ms, runs]], for whether it is near at each of these times. */
export function runsOf(steps) {
  const said = []
  let runs = false
  let left = null
  const stop = (now) => {
    if (left === null || now < left + GRACE) return
    said.push([left + GRACE, false])
    runs = false
    left = null
  }
  for (const [t, near] of steps) {
    stop(t)
    if (near) {
      left = null
      if (!runs) said.push([t, true])
      runs = true
    } else if (runs) left ??= t
  }
  stop(Number.POSITIVE_INFINITY)
  return said
}

const WINDOW = [0, 0, 360, 800]
/** The list under a bar of 60 dp, and the card's own row that goes sideways in it. */
const LIST = [0, 60, 360, 740]
const tile = (y, x = 0) => [x, y, 175, 200]
/** A step for each [ms, box, ...the scrollers around it]. */
const scrolled = (...steps) => steps.map(([t, box, ...ports]) => [t, box, [WINDOW, ...(ports.length ? ports : [LIST])]])

const SIGHTS = [
  ['in view from the first', scrolled([0, tile(100)])],
  ['a row that peeks in', scrolled([0, tile(790)])],
  ['the row under the edge', scrolled([0, tile(810)])],
  ['120 dp under the edge', scrolled([0, tile(920)])],
  ['farther: it never starts', scrolled([0, tile(921)])],
  ['120 dp over the list, not over the window', scrolled([0, tile(-260)])],
  ['and farther', scrolled([0, tile(-261)])],
  [
    'it comes near, and goes',
    scrolled(
      [0, tile(1400)],
      [100, tile(1000)],
      [200, tile(900)],
      [600, tile(300)],
      [700, tile(-300)],
      [2000, tile(-900)],
    ),
  ],
  [
    'past and back within 250 ms: it never stopped',
    scrolled([0, tile(300)], [1000, tile(-400)], [1200, tile(-100)], [3000, tile(-100)]),
  ],
  ['past and back after that', scrolled([0, tile(300)], [1000, tile(-400)], [1300, tile(-100)])],
  [
    'the 250 ms are from when it left, whatever moves meanwhile',
    scrolled([0, tile(300)], [1000, tile(-300)], [1100, tile(-400)], [1200, tile(-500)], [1300, tile(-600)]),
  ],
  [
    'no scroller: the window alone',
    [
      [0, tile(700), [WINDOW]],
      [500, tile(921), [WINDOW]],
    ],
  ],
  [
    'a row that goes sideways in the list',
    scrolled(
      [0, tile(100, 170), LIST, [0, 100, 360, 200]],
      [500, tile(100, 481), LIST, [0, 100, 360, 200]],
      [2000, tile(100, 480), LIST, [0, 100, 360, 200]],
    ),
  ],
  ['in view of its row, and the row is out of the list', scrolled([0, tile(1100, 10), LIST, [0, 1100, 360, 200]])],
  ['near on one side and far on the other', scrolled([0, tile(850, 900)])],
  ['larger than what it is in', scrolled([0, [-100, -500, 900, 2400]])],
  [
    'the window is made larger',
    [
      [0, tile(700, 700), [WINDOW]],
      [400, tile(700, 700), [[0, 0, 900, 800]]],
    ],
  ],
  ['back just before the 250 ms are over', scrolled([0, tile(300)], [400, tile(2000)], [640, tile(810)])],
]

/** vectors/screen.json. `tidy` rounds, `said` leaves out what isn't there, `unique` checks the names. */
export function screenVectors({ tidy, said, unique }) {
  return {
    drags: unique(DRAGS).map(([name, path, slop = 8, hold]) => ({
      ...said({ name, slop, hold, path }),
      says: waysOf(path, slop, hold),
    })),
    feet: unique(FEET).map(([name, foot, height]) => ({ name, foot, height, is: footOf(foot, height) })),
    rows: unique(ROWS).map(([name, box, picture, region]) => {
      const at = rowOf(box, picture, region)
      return { name, box, picture, region, place: at && { ...at, at: tidy(at.at) } }
    }),
    inks: unique(INKS).map(([name, pixels]) => {
      const colours = inkOf(pixels)
      const drawn = [0, 0.0625, 0.125, 0.3, 0.5, 0.8, 0.9375, 1].map((at) => [at, inkAt(colours, at)])
      return { name, pixels, colours, drawn }
    }),
    reads: unique(READS).map(([name, news]) => ({ name, news, reads: readsOf(news) })),
    marks: unique(MARKS).map(([name, box, picture, region, mark]) => {
      const { part, line, open } = markOf(box, picture, region, mark)
      return { name, box, picture, region, mark, part: part && tidy(part), ...(part && { line: tidy(line), open }) }
    }),
    sights: unique(SIGHTS).map(([name, steps]) => {
      const near = steps.map(([t, box, ports]) => [t, nearAll(box, ports)])
      return {
        name,
        steps: steps.map(([t, box, ports], i) => ({ t, box, within: ports, near: near[i][1] })),
        runs: runsOf(near),
      }
    }),
  }
}
