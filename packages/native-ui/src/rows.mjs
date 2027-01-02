/**
 * In what order a List draws its items, and where a typed letter goes (catalogue 14, `list.order` and `list.typing` in
 * catalog.json), in plain JS. The iii apps have their own; this is the reference their test vectors are worked out with
 * (vectors/rows.json).
 */

/** Letters closer together than this count as one word, in ms. */
export const TYPING_MS = 1000

const digit = (u) => u >= 0x30 && u <= 0x39

/** A UTF-16 unit in lower case; a surrogate as it is. */
function lower(u) {
  if (u >= 0xd800 && u <= 0xdfff) return u
  return String.fromCharCode(u).toLowerCase().charCodeAt(0)
}

/** Two names as a person puts them in order: capitals don't count, 2 before 10. Below 0, 0 or above. */
export function compareText(a, b) {
  let [i, j] = [0, 0]
  const run = (s, from) => {
    let end = from
    while (end < s.length && digit(s.charCodeAt(end))) end++
    return end
  }
  while (i < a.length && j < b.length) {
    const [x, y] = [a.charCodeAt(i), b.charCodeAt(j)]
    if (digit(x) && digit(y)) {
      const [ends, endt] = [run(a, i), run(b, j)]
      const [na, nb] = [a.slice(i, ends).replace(/^0+/, ''), b.slice(j, endt).replace(/^0+/, '')]
      if (na.length !== nb.length) return na.length - nb.length
      if (na !== nb) return na < nb ? -1 : 1
      if (ends - i !== endt - j) return ends - i - (endt - j)
      i = ends
      j = endt
      continue
    }
    const by = lower(x) - lower(y)
    if (by) return by
    i++
    j++
  }
  if (a.length - i !== b.length - j) return a.length - i - (b.length - j)
  return a === b ? 0 : a < b ? -1 : 1
}

/** A field's value as it is compared: a number, a text, or null for what isn't there. */
function fieldOf(item, field) {
  const v = item[field]
  if (typeof v === 'boolean') return Number(v)
  return typeof v === 'string' || (typeof v === 'number' && Number.isFinite(v)) ? v : null
}

/** The items as they are drawn. */
export function inOrder(items, order) {
  const entries = (Array.isArray(order) ? order : []).filter((e) => typeof e?.field === 'string').slice(0, 3)
  const compare = (a, b) => {
    for (const { field, dir } of entries) {
      const [x, y] = [fieldOf(a, field), fieldOf(b, field)]
      // What isn't there comes last either way.
      if (x === null || y === null) {
        if (x === y) continue
        return x === null ? 1 : -1
      }
      const kinds = Number(typeof x === 'string') - Number(typeof y === 'string')
      const by = kinds || (typeof x === 'string' ? compareText(x, y) : x - y)
      if (by) return dir === 'desc' ? -by : by
    }
    return 0
  }
  return [...items].sort(compare)
}

/** Without capitals and accents. */
const fold = (s) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** What is typed by now, and when its last letter came: `letter` after `typed`, or the first of another word. */
export function typing(typed, at, letter, now) {
  if (typed && now - at < TYPING_MS) return typed + letter
  return letter === ' ' ? '' : letter
}

/** The item that what is typed goes to, of `items` as they are drawn, with the focus on the one at `from` (-1: none); -1 for none. */
export function typedAt(items, field, typed, from) {
  const letters = [...typed].map(fold)
  if (!letters.length) return -1
  const begins = (text) => (item) => fold(String(item[field] ?? '')).startsWith(text)
  if (letters.length > 1 && letters.every((l) => l === letters[0])) {
    const all = items.flatMap((item, i) => (begins(letters[0])(item) ? [i] : []))
    return all.length ? all[(all.indexOf(from) + 1) % all.length] : -1
  }
  return items.findIndex(begins(letters.join('')))
}
