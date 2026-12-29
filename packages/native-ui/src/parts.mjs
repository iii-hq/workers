/**
 * The arithmetic of `parts` in catalog.json (catalogue 8), in plain JS: how a whole is shared by its parts, the rings of
 * a Ring, the places on a Road, the lines of a Timeline's lane, the tiles of a Tiles. The iii apps have their own; this
 * is the reference their test vectors are worked out with (vectors/parts.json), and what the browser preview draws with.
 * Lengths are in dp, angles in turns, 0 at 12 o'clock and clockwise, times in epoch ms.
 */

export const STATES = ['done', 'review', 'doing', 'todo']

const DAY = 86_400_000
const isNumber = (v) => typeof v === 'number' && Number.isFinite(v)
const above0 = (v) => isNumber(v) && v > 0
const clamp = (v, min, max) => Math.max(min, Math.min(v, max))
const listOf = (v) => (Array.isArray(v) ? v.filter((e) => e !== null && typeof e === 'object') : [])

// ── parts.states, parts.stretch ─────────────────────────────────────────────

/** The state a name stands for: `past` is done, any other name that is none is todo. */
export const stateOf = (name) => (name === 'past' ? 'done' : STATES.includes(name) ? name : 'todo')

/** `parts` out of `total`, by state: what they leave is todo. `total` is 0 when there is nothing at all. */
export function countsOf(parts, total) {
  const counts = { done: 0, review: 0, doing: 0, todo: 0 }
  for (const { state, value } of listOf(parts)) if (above0(value)) counts[stateOf(state)] += value
  const sum = STATES.reduce((all, s) => all + counts[s], 0)
  const whole = above0(total) && total > sum ? total : sum
  counts.todo += whole - sum
  return { ...counts, total: whole }
}

/** The state with the largest value, of equals the first: the colour of what is too small for its parts. */
export const largestOf = (counts) => STATES.reduce((best, s) => (counts[s] > counts[best] ? s : best), 'done')

/**
 * How `length` dp are shared by `counts`: `{done, review, doing, todo}` in dp, or `{one: state}` when the leasts don't
 * fit. `least` is `{done, review, doing}`, what each takes at least when it has a value.
 */
export function stretch(length, counts, least) {
  if (!counts.total) return { one: 'todo' }
  const min = (s) => (s === 'todo' || !counts[s] ? 0 : least[s])
  if (STATES.reduce((sum, s) => sum + min(s), 0) > length) return { one: largestOf(counts) }
  const share = Object.fromEntries(
    STATES.map((s) => [s, counts[s] ? Math.max((counts[s] / counts.total) * length, min(s)) : 0]),
  )
  let over = STATES.reduce((sum, s) => sum + share[s], 0) - length
  // Off the longest down to its own least, then off the next longest (sort is stable: of equals the first).
  for (const s of [...STATES].sort((a, b) => share[b] - share[a])) {
    if (over <= 0) break
    const less = Math.min(over, share[s] - min(s))
    share[s] -= less
    over -= less
  }
  return share
}

/** The parts of a capsule `width` dp wide, from its start: `[{state, x, w}]`, without todo. */
export function capsuleParts(width, parts, total) {
  const share = stretch(width, countsOf(parts, total), { done: 3, review: 3, doing: 3 })
  if (share.one) return share.one === 'todo' ? [] : [{ state: share.one, x: 0, w: width }]
  let x = 0
  return STATES.slice(0, 3).flatMap((state) => {
    const at = x
    x += share[state]
    return share[state] > 0 ? [{ state, x: at, w: share[state] }] : []
  })
}

// ── parts.ring, parts.chips, parts.middle, parts.press ──────────────────────

export const MIN_RING = 24
export const MAX_RING = 320
/** From this width on a Ring has the numbers of its arcs, and from this one larger ones. */
export const CHIPS_FROM = 160
export const LARGE_RING = 240

/** The parts of a line that is `open` (an arc, with ends) or closed (a whole circle): what is drawn over its todo. */
function lineParts({ from, length, round, thick, clear, open }, parts, total) {
  const counts = countsOf(parts, total)
  const half = Math.max(3, thick / 2)
  const share = stretch(length * round, counts, { done: thick, review: half, doing: half })
  const whole = (state) => ({ state, from, to: from + length, ends: [open, open] })
  if (share.one) return share.one === 'todo' ? [] : [whole(share.one)]
  if (share.done > 0 && !share.review && !share.doing && !share.todo) return [whole('done')]
  const segments = []
  let at = 0
  for (const state of STATES.slice(0, 3)) {
    const size = share[state]
    if (!(size > 0)) continue
    const first = at === 0
    const last = Math.abs(at + size - length * round) < 1e-9
    segments.push({
      state,
      from: from + (at + (first ? 0 : clear)) / round,
      to: from + (at + size) / round,
      // Whether each end is round: done's always, the others' where the arc itself ends.
      ends: state === 'done' ? [true, true] : [open && first, open && last],
    })
    at += size
  }
  return segments
}

/**
 * A Ring `z` dp wide: `w` and `v` the thickness of the outside and the inside line, `c` what is clear between them, `p`
 * what the chips take around it, `R` and `r` the radius of the middle of each line, `h` the hole's. `inside` and each of
 * `arcs` have the parts to draw over todo, `{state, from, to, ends}`, `ends` saying which of the two is round. An arc
 * is `{id, from, to, mid, holds: [from, to], parts}`, or has `dot: state` when it is too short, or `tone`. `chips` are
 * `{id, n, at}`, the turn each number stands at. `arcs` null: there is no outside; `[]`: the dotted circle.
 */
export function placeRing(width, { arcs = null, parts, total, numbers = false, selected = null } = {}, limit = 24) {
  const z = clamp(width, MIN_RING, MAX_RING)
  const seen = new Set()
  const list =
    arcs === null || arcs === undefined
      ? null
      : listOf(arcs)
          .filter((a) => typeof a.id === 'string' && !seen.has(a.id) && seen.add(a.id))
          .slice(0, limit)
  const w = 2.4 + 0.0235 * z
  const v = 2.2 + 0.069 * z
  let c = 1.2 + 0.0205 * z
  let p = 0
  const numbered = (a) => Number.isInteger(a.n) && a.n >= 1 && a.n <= 999
  const chip = numbers && z >= CHIPS_FROM && list?.some(numbered) ? (z >= LARGE_RING ? 24 : 18) : 0
  if (chip) {
    p = (chip - w) / 2
    c = Math.max(c, p + 3)
  }
  const R = z / 2 - p - w / 2
  const r = list ? R - w / 2 - c - v / 2 : z / 2 - v / 2
  const h = r - v / 2
  const inside = lineParts(
    { from: 0, length: 1, round: 2 * Math.PI * r, thick: v, clear: 2, open: false },
    parts,
    total,
  )
  const round = 2 * Math.PI * R
  const N = list?.length ?? 0
  const g = N > 1 ? Math.min((w + 5) / round, 1 / (2 * N)) : 0
  const weightOf = (a) => (isNumber(a.value) ? Math.max(0, a.value) : countsOf(a.parts, a.total).total)
  const sum = (list ?? []).reduce((all, a) => all + weightOf(a), 0)
  let at = g / 2
  const placed = (list ?? []).map((a) => {
    const length = (1 - N * g) * (sum ? weightOf(a) / sum : 1 / N)
    const from = at
    at += length + g
    const arc = {
      id: a.id,
      from,
      to: from + length,
      mid: from + length / 2,
      holds: [from - g / 2, from + length + g / 2],
    }
    const tone = a.tone && a.tone !== 'default' ? { tone: a.tone } : {}
    const counts = countsOf(a.parts, a.total)
    if (length * round <= w) return { ...arc, ...tone, dot: counts.total ? largestOf(counts) : 'todo', parts: [] }
    if (a.tone && a.tone !== 'default') return { ...arc, ...tone, parts: [] }
    const line = { from, length, round, thick: w, clear: 1, open: N > 1 }
    return { ...arc, parts: lineParts(line, a.parts, a.total) }
  })
  const chips = []
  if (chip) {
    const first = placed.findIndex((a) => a.id === selected)
    const order = placed.map((_, i) => i).sort((a, b) => (b === first) - (a === first))
    for (const i of order) {
      if (!numbered(list[i])) continue
      const { id, mid } = placed[i]
      const apart = (other) => 2 * R * Math.abs(Math.sin(Math.PI * (other.at - mid)))
      if (chips.every((other) => apart(other) >= chip + 2)) chips.push({ id, n: list[i].n, at: mid })
    }
  }
  return { z, w, v, c, p, R, r, h, chip, inside, arcs: list ? placed : null, chips }
}

/** The arc a tap at `x`, `y` (dp from the ring's middle, y down) takes, or null in the hole and where there is none. */
export function arcAt({ h, arcs }, x, y) {
  if (!arcs?.length || Math.hypot(x, y) <= h) return null
  const turn = (Math.atan2(x, -y) / (2 * Math.PI) + 1) % 1
  return (arcs.find(({ holds: [from, to] }) => turn >= from && turn < to) ?? arcs[arcs.length - 1]).id
}

/**
 * How large the words in the middle of a ring are: `text` and `unit` are how wide each would be at a size of 1 dp (0:
 * there is none), `detail` the size of the line under them, `[w, h]`. `{size, detail}`: the text's size, 0 when it
 * isn't drawn (the unit's is half of it), and whether the detail is.
 */
export function middleOf({ z, h }, { text = 0, unit = 0, detail = null }) {
  const fits = 2 * h - 8
  const wide = (size) => size * text + (unit ? 1 + (size / 2) * unit : 0)
  let size = 5 + 0.19 * z
  const across = Math.hypot(wide(size), size)
  if (across > fits) size *= Math.max(0, fits) / across
  if (!(text > 0) || size < 8) return { size: 0, detail: false }
  const all = detail ? Math.hypot(Math.max(wide(size), detail[0]), size + 2 + detail[1]) : Number.POSITIVE_INFINITY
  return { size, detail: all <= fits }
}

// ── parts.marks, parts.road ─────────────────────────────────────────────────

const days = new Map()
/** The day `at` is in, in `zone` (an IANA name; null, or one that isn't known: the device's), as `2026-12-18`. */
export function dayOf(at, zone) {
  const key = zone ?? ''
  if (!days.has(key)) {
    const parts = { year: 'numeric', month: '2-digit', day: '2-digit' }
    let format
    try {
      format = new Intl.DateTimeFormat('en-CA', { ...parts, ...(zone && { timeZone: zone }) })
    } catch {
      format = new Intl.DateTimeFormat('en-CA', parts)
    }
    days.set(key, format)
  }
  return days.get(key).format(at)
}

/** Whether `lands` is a day after `due`: by days, not by hours. Not when one of them isn't there. */
export const isLate = (lands, due, zone) => isNumber(lands) && isNumber(due) && dayOf(lands, zone) > dayOf(due, zone)

/** Half of what each mark takes along the line: the diamond's point, the disc, the bar of now. */
const REACH = { due: (9 * Math.SQRT2) / 2, lands: 5, now: 1 }

/**
 * The places on a Road `w` dp wide at the time `now`: the axis (`start`, `end`), the middle of each mark (`now`, `due`,
 * `lands`; null when it isn't drawn), `hue` how far the line is in the hue, `dash` from where to where it is dashed, and
 * how it lands: `late`, `early` (on the day too) or, with no day to be late for, `plain`.
 */
export function placeRoad(w, { from, due, lands, now }, zone) {
  const has = { due: isNumber(due), lands: isNumber(lands) }
  const days = [now, ...(has.due ? [due] : []), ...(has.lands ? [lands] : [])]
  const start = isNumber(from) ? from : Math.min(...days)
  const last = Math.max(...days)
  const end = last > start ? last + 0.06 * (last - start) : start + DAY
  const at = (t, reach) => clamp(((t - start) / (end - start)) * w, Math.min(reach, w / 2), Math.max(w - reach, w / 2))
  const same = has.due && has.lands && dayOf(due, zone) === dayOf(lands, zone)
  const x = {
    now: at(now, REACH.now),
    due: has.due ? at(due, REACH.due) : null,
    lands: has.lands && !same ? at(lands, REACH.lands) : null,
  }
  let dash = null
  if (x.due !== null && x.lands !== null) {
    const a = Math.max(x.now, Math.min(x.due, x.lands))
    const b = Math.max(x.due, x.lands)
    if (b > a) dash = [a, b]
  }
  const how = !has.lands ? null : !has.due ? 'plain' : isLate(lands, due, zone) ? 'late' : 'early'
  return { start, end, ...x, hue: now > start ? x.now : 0, dash, how }
}

// ── parts.lines, parts.span, parts.items ────────────────────────────────────

/** From when to when a span holds its line, or null when it has none: it is skipped. */
export function heldBy(span, zone) {
  if (span === null || typeof span !== 'object' || typeof span.id !== 'string') return null
  if (span.open === true) return [isNumber(span.from) ? span.from : Number.NEGATIVE_INFINITY, Number.POSITIVE_INFINITY]
  const to = endOf(span)
  if (!isNumber(span.from) || to === null || to <= span.from) return null
  const late = isLate(span.lands, isNumber(span.due) ? span.due : to, zone)
  return [span.from, Math.max(to, isNumber(span.due) ? span.due : to, late ? span.lands : to)]
}

/** When a span ends: `to`, else its `due`, else its `lands`. */
const endOf = ({ to, due, lands }) => [to, due, lands].find(isNumber) ?? null

/**
 * The line each span of a track stands on, 0 the first: `{lines, at: [line | null]}`, in the spans' order, null for one
 * that is skipped. `lines` is how many there are, at least 1.
 */
export function linesOf(spans, zone, limit = 12) {
  const seen = new Set()
  const held = (spans ?? []).map((s) => {
    const time = heldBy(s, zone)
    if (!time || seen.has(s.id)) return null
    seen.add(s.id)
    return time
  })
  const at = held.map(() => null)
  const place = (i, line) => {
    at[i] = Math.min(line, limit - 1)
  }
  const given = (i) => Number.isInteger(spans[i].line) && spans[i].line >= 0
  const all = held.map((_, i) => i).filter((i) => held[i])
  for (const i of all.filter(given)) place(i, spans[i].line)
  const rest = all
    .filter((i) => !given(i))
    .sort((a, b) => (held[a][0] === held[b][0] ? a - b : held[a][0] - held[b][0]))
  const overlaps = (i, j) => held[i][0] < held[j][1] && held[j][0] < held[i][1]
  for (const i of rest) {
    let line = 0
    while (all.some((j) => at[j] === line && overlaps(i, j))) line++
    place(i, line)
  }
  return { lines: Math.max(1, ...at.map((line) => (line ?? 0) + 1)), at }
}

/**
 * Where the words of a capsule stand by themselves (parts.words), null where it has none. `ends`: from where to where it
 * is in view; `now`: where the line of now is, `faces`: from where to where its faces are, null for none; `label` and
 * `detail`: how wide each is when it is whole. `x` is where they begin, `label` how wide it is drawn (less than whole:
 * cut with …), `detail` whether it is there.
 */
export function placeWords([left, right], { now = null, faces = null }, { label, detail = 0 }) {
  if (!(label > 0)) return null
  const under = detail > 0 ? 6 + detail : 0
  let x = left + 12
  let end = right - 12
  // From where to where each lies, and where the words begin after it.
  const things = [...(now === null ? [] : [[now - 1, now + 1, now + 12]]), ...(faces ? [[...faces, faces[1] + 6]] : [])]
  for (const [from, to, after] of things.sort((a, b) => a[0] - b[0])) {
    const long = x + label + under <= end ? label + under : Math.min(label, end - x)
    if (x + long <= from || x >= to) continue
    if (after + label <= end) x = after
    else {
      end = Math.min(end, from - 6)
      break
    }
  }
  const room = end - x
  if (room < Math.min(40, label)) return null
  return { x, label: Math.min(label, room), detail: under > 0 && label + under <= room }
}

/**
 * Whose words are written where capsules of one line overlap (parts.words): `at` is each span's line (linesOf), `words`
 * where its words would stand, `[from, to]` in dp, null for one with none. The first by `from` has them, and one that
 * would come nearer than 6 dp to words that are there hasn't.
 */
export function writtenOf(spans, at, words) {
  const from = (i) => (isNumber(spans[i].from) ? spans[i].from : Number.NEGATIVE_INFINITY)
  const written = words.map(() => false)
  const near = (a, b) => a[0] < b[1] + 6 && b[0] < a[1] + 6
  const order = words
    .map((_, i) => i)
    .filter((i) => words[i] && at[i] !== null)
    .sort((a, b) => (from(a) === from(b) ? a - b : from(a) - from(b)))
  for (const i of order) written[i] = !order.some((j) => written[j] && at[j] === at[i] && near(words[i], words[j]))
  return written
}

/**
 * How tall a lane is with `lines` lines, in the `wide`, the `narrow` (its words over it not counted) or the `dense`
 * form: `h` a capsule's height, `step` from one line to the next, `one` a lane with one line, `height`, and `middles`,
 * where the middle of each line is. `words`: the height of the track's words, `small`: the line height of that role.
 * `given`: a height the lane was given, when it is more than its own.
 */
export function laneOf(lines, form, { words = 0, small = 16, given = 0 } = {}) {
  const h = form === 'dense' ? 18 : Math.max(26, small + 8)
  const step = h + { wide: 18, narrow: 10, dense: 6 }[form]
  const one = form === 'wide' ? Math.max(56, h + 18, words + 16) : step
  const own = one + (lines - 1) * step
  const height = Math.max(own, given)
  const top = (height - own) / 2
  return { h, step, one, height, middles: Array.from({ length: lines }, (_, i) => top + one / 2 + i * step) }
}

/**
 * Where a span is on a strip `w` dp wide that shows `from`..`to`, with a capsule `h` tall, at the time `now`; null when
 * it is skipped or none of it is in view. `box` is its capsule, `[x, w]`, `cut` which of its ends the axis cuts;
 * `blocks` its items, `[x, w]` each, null when it is drawn as a capsule; `parts` that capsule's, from the capsule's own
 * start, outside the view too. `due` and `lands` are the marks' places, `way` what is dashed up to where it lands, `[x,
 * w]`, `open` from where to where an open one's dotted line runs, `end` where the last thing drawn ends.
 */
export function placeSpan(span, { from, to, w, h, now, zone, dense = false }) {
  if (!heldBy(span, zone)) return null
  const x = (t) => ((t - from) / (to - from)) * w
  const none = {
    box: null,
    cut: [false, false],
    blocks: null,
    parts: [],
    due: null,
    lands: null,
    way: null,
    open: null,
  }
  if (span.open === true) {
    const start = Math.max(x(Math.max(now, isNumber(span.from) ? span.from : now)), 0)
    return start < w ? { ...none, open: [start, w], end: w } : null
  }
  const until = endOf(span)
  const left = x(span.from)
  const wide = Math.max(12, x(until) - left)
  const right = left + wide
  const base = isNumber(span.due) ? span.due : until
  const late = isLate(span.lands, base, zone)
  const inView = (at, reach) => at >= -reach && at <= w + reach
  const due = isNumber(span.due) && inView(x(span.due), 0) ? x(span.due) : null
  const items = listOf(span.items).slice(0, 64)
  const each = (wide - 4 - 3 * (items.length - 1)) / items.length
  const blocks = items.length && each >= 6 ? items.map((_, i) => [left + 2 + i * (each + 3), each]) : null
  const counted = items.length ? items.map((i) => ({ state: i.state, value: 1 })) : span.parts
  let way = null
  let lands = null
  let end = right
  if (due !== null) end = Math.max(end, due + REACH.due)
  if (late) {
    const goal = x(span.lands)
    const begin = blocks && isNumber(span.due) ? x(span.due) : right
    if (blocks) {
      lands = inView(goal, 0) ? goal : null
      way = [begin, goal - begin]
      end = goal + REACH.lands
    } else if (goal - begin >= 6) {
      way = [begin, goal - begin]
      end = Math.max(end, goal)
    }
  }
  if (Math.max(right, end) <= 0 || left >= w) return null
  const seen = [Math.max(0, left), Math.min(w, right)]
  return {
    ...none,
    box: seen[1] > seen[0] ? [seen[0], seen[1] - seen[0]] : null,
    whole: [left, wide],
    radius: Math.min(h, wide) / 2,
    cut: [left < 0, right > w],
    blocks,
    corner: dense ? 3 : 5,
    parts: blocks ? [] : capsuleParts(wide, counted, items.length ? null : span.total),
    ...{ due, lands, way, end },
  }
}

// ── parts.tiles, parts.heights ──────────────────────────────────────────────

/** The layout that holds at `width`: the last whose `from` is at most it, else the first; its index, or null. */
export function layoutAt(layouts, width) {
  const all = listOf(layouts)
  let at = all.length ? 0 : null
  all.forEach((l, i) => {
    if ((isNumber(l.from) ? l.from : 0) <= width) at = i
  })
  return at
}

/** How wide each of `cells` is in a row `width` wide: 0 where the gaps alone are wider than it. */
export function cellWidths(cells, width, gap) {
  const room = width - (cells.length - 1) * gap
  const fixed = cells.map((c) => (above0(c.width) ? c.width : null))
  const taken = fixed.reduce((sum, v) => sum + (v ?? 0), 0)
  const shares = cells.map((c, i) => (fixed[i] !== null ? 0 : above0(c.w) ? c.w : 1))
  const sum = shares.reduce((all, v) => all + v, 0)
  const left = room - taken
  const sizes = cells.map((_, i) => fixed[i] ?? (left * shares[i]) / sum)
  const tight = left < -1e-9 || cells.some((_, i) => fixed[i] === null && sizes[i] < 1)
  return tight ? cells.map(() => Math.max(0, room / cells.length)) : sizes
}

/**
 * The tiles of a Tiles `width` dp wide: `{layout, height, tiles: [{id, x, y, w, h}]}`, in the order of the layout, from
 * the start side. `heightOf(id, width)` is how tall a child is by itself; `height` the node's own, when it has one;
 * `there(id)` whether that child is drawn at all.
 */
export function placeTiles(width, { ids, layouts, gap = 12, height = null, there = () => true }, heightOf) {
  const known = new Set(ids)
  const used = new Set()
  const take = (list) =>
    (Array.isArray(list) ? list : []).filter((id) => known.has(id) && there(id) && !used.has(id) && used.add(id))
  const layout = layoutAt(layouts, width)
  const rows = []
  for (const row of layout === null ? [...known].map((id) => ({ each: [id] })) : listOf(listOf(layouts)[layout].rows)) {
    const least = above0(row.height) ? row.height : 0
    const grow = row.grow === true
    if (Array.isArray(row.each)) {
      const all = take(row.each)
      if (!all.length) continue
      const min = above0(row.min) ? row.min : 160
      const n = clamp(Math.floor((width + gap) / (min + gap)), 1, all.length)
      const w = (width - (n - 1) * gap) / n
      const lines = []
      for (let i = 0; i < all.length; i += n) lines.push(all.slice(i, i + n))
      rows.push({
        grow,
        lines: lines.map((tiles) => ({ tiles, w, h: Math.max(least, ...tiles.map((id) => heightOf(id, w))) })),
      })
      continue
    }
    const cells = listOf(row.cells)
      .map((c) => ({ ...c, tiles: take(c.tiles) }))
      .filter((c) => c.tiles.length)
    if (!cells.length) continue
    const widths = cellWidths(cells, width, gap)
    const placed = cells.map((c, i) => {
      const heights = c.tiles.map((id) => heightOf(id, widths[i]))
      const own = heights.reduce((sum, h) => sum + h, 0) + (heights.length - 1) * gap
      const at = c.tiles.indexOf(c.grow)
      return { tiles: c.tiles, w: widths[i], heights, own, grows: at < 0 ? c.tiles.length - 1 : at }
    })
    rows.push({ grow, cells: placed, h: Math.max(least, ...placed.map((c) => c.own)) })
  }
  const tall = (row) => (row.cells ? row.h : row.lines.reduce((sum, l) => sum + l.h, 0) + (row.lines.length - 1) * gap)
  const own = rows.reduce((sum, row) => sum + tall(row), 0) + Math.max(0, rows.length - 1) * gap
  const growing = rows.filter((row) => row.grow)
  const more = height !== null && height > own && growing.length ? (height - own) / growing.length : 0
  for (const row of growing) {
    if (row.cells) row.h += more
    else for (const line of row.lines) line.h += more / row.lines.length
  }
  const tiles = []
  let y = 0
  for (const row of rows) {
    if (row.cells) {
      let x = 0
      for (const cell of row.cells) {
        let top = y
        cell.tiles.forEach((id, i) => {
          const h = cell.heights[i] + (i === cell.grows ? row.h - cell.own : 0)
          tiles.push({ id, x, y: top, w: cell.w, h })
          top += h + gap
        })
        x += cell.w + gap
      }
      y += row.h + gap
    } else {
      for (const line of row.lines) {
        line.tiles.forEach((id, i) => {
          tiles.push({ id, x: i * (line.w + gap), y, w: line.w, h: line.h })
        })
        y += line.h + gap
      }
    }
  }
  return { layout, height: Math.max(0, y - gap), tiles }
}

// ── Blocks ──────────────────────────────────────────────────────────────────

/** How far apart blocks `height` tall stand, and their corners, where a `hue` makes them speak `parts`. */
export const blockGap = (height) => (height >= 20 ? 5 : height >= 16 ? 4 : 3)
export const blockCorner = (height) => clamp(height / 4, 1, 5)
