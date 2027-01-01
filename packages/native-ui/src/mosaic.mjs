/**
 * How a Mosaic places its pieces and what waits (catalogue 12, `mosaic` in catalog.json), in plain JS. The iii apps have
 * their own; this is the reference their test vectors are worked out with (vectors/mosaic.json). Lengths are in dp.
 */

const whole = (v, min, max) => Number.isInteger(v) && v >= min && v <= max
const above0 = (v) => typeof v === 'number' && Number.isFinite(v) && v > 0

/** Why `rule` is none; null when it is one. */
export function wrongRule(rule) {
  if (!rule || typeof rule !== 'object') return 'no rule'
  const { columns, first, rows, high, row, gap } = rule
  if (!whole(columns, 1, 24)) return 'columns is a whole number from 1 to 24'
  if (!Array.isArray(first) || first.length > 24) return 'first is a list of at most 24 places'
  const taken = new Set()
  let [cells, bottom] = [0, 0]
  for (const p of first) {
    const ok = Array.isArray(p) && p.length === 4 && p.every((v) => whole(v, 0, 1000)) && p[2] > 0 && p[3] > 0
    if (!ok || p[0] + p[2] > columns || p[1] + p[3] > 200) return `first has no place in ${JSON.stringify(p)}`
    for (let y = p[1]; y < p[1] + p[3]; y++) for (let x = p[0]; x < p[0] + p[2]; x++) taken.add(y * columns + x)
    cells += p[2] * p[3]
    bottom = Math.max(bottom, p[1] + p[3])
  }
  if (taken.size !== cells) return 'two places of first overlap'
  if (cells !== bottom * columns) return 'first leaves a hole'
  if (!Array.isArray(rows) || !rows.length || rows.length > 12) return 'rows is a list of 1 to 12 rows'
  const full = (r) => Array.isArray(r) && r.every((w) => whole(w, 1, 24)) && r.reduce((a, w) => a + w, 0) === columns
  if (!rows.every(full)) return `a row's pieces are ${columns} columns wide together`
  if (!whole(high, 1, 24)) return 'high is a whole number from 1 to 24'
  if (!above0(row?.of) && !above0(row?.ratio)) return 'row is {of, min?} or {ratio}'
  if (gap !== undefined && !(typeof gap === 'number' && gap >= 0 && gap <= 64)) return 'gap is 0 to 64 dp'
  return null
}

/** The places of `n` pieces, `[x, y, w, h]` in columns and rows. */
export function placesOf(rule, n) {
  const out = rule.first.slice(0, n).map((p) => [...p])
  let y = rule.first.reduce((most, p) => Math.max(most, p[1] + p[3]), 0)
  for (let r = 0; out.length < n; r++, y += rule.high) {
    let x = 0
    for (const w of rule.rows[r % rule.rows.length]) {
      if (out.length === n) break
      out.push([x, y, w, rule.high])
      x += w
    }
    const last = out[out.length - 1]
    last[2] = rule.columns - last[0]
  }
  return out
}

/** How wide a column and how tall a row is, in a Mosaic of `width` and `height`. */
export function unitsOf(rule, width, height) {
  const column = width / rule.columns
  const { of, min = 0, ratio } = rule.row
  return [column, above0(ratio) ? column * ratio : Math.max(min, height / of)]
}

/** A place in dp, its edges whole: `[x, y, w, h]`, with the gap at its end and under it. */
export function boundsOf(rule, [x, y, w, h], [column, row]) {
  const gap = rule.gap ?? 4
  const edge = (n, unit) => Math.round(n * unit)
  const [left, top] = [edge(x, column), edge(y, row)]
  const right = edge(x + w, column) - (x + w < rule.columns ? gap : 0)
  return [left, top, right - left, edge(y + h, row) - gap - top]
}

/** The keys in the order they are placed. */
export const inOrder = (keys, lead) =>
  lead !== null && keys.includes(lead) ? [lead, ...keys.filter((k) => k !== lead)] : [...keys]

/**
 * What a Mosaic that must not move shows of `next`, having shown `shown`, and how many wait: those that are new before
 * the last one shown, and those that moved up among them.
 */
export function held(shown, next) {
  const there = new Set(next)
  const stay = shown.filter((k) => there.has(k))
  const has = new Set(stay)
  let end = next.length
  while (end > 0 && !has.has(next[end - 1])) end--
  // From the end of both: one that stays and isn't where it was among the others went up.
  let waiting = 0
  let i = stay.length - 1
  const up = new Set()
  for (let j = end - 1; j >= 0; j--) {
    if (!has.has(next[j])) waiting++
    else if (!up.has(next[j])) {
      while (stay[i] !== next[j]) {
        up.add(stay[i])
        waiting++
        i--
      }
      i--
    }
  }
  return stay.length ? { shown: [...stay, ...next.slice(end)], waiting } : { shown: [...next], waiting: 0 }
}
