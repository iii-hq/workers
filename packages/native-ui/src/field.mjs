/**
 * The rules of a MessageField (catalog.json › field, catalogue 13) in plain
 * JS: what its hosts do with a change, a write, a look, a key and a
 * clipboard. vectors/field.json is made with it, and the test host and the
 * browser's host run it as it is. A place in the text is a number of UTF-16
 * code units, as the length of a string here.
 */

/** enums.textLook, in its order: a run says one by its index. */
export const LOOKS = ['mark', 'strong', 'em', 'strike', 'code', 'link', 'name', 'quote']
/** enums.fieldKey. */
export const KEYS = ['arrowup', 'arrowdown', 'enter', 'tab', 'escape']
export const LINE = 24
/** limits.maxFieldChars, maxFieldRuns and maxFieldLines. */
export const MAX_CHARS = 40_000
export const MAX_RUNS = 500
export const MAX_LINES = 40
export const LINES = 8

const clamp = (v, min, max) => Math.min(max, Math.max(min, v))
const isHigh = (unit) => unit >= 0xd800 && unit <= 0xdbff
const isLow = (unit) => unit >= 0xdc00 && unit <= 0xdfff

/** Whether `at` is between the two halves of a surrogate pair of `text`. */
const inPair = (text, at) => at > 0 && isHigh(text.charCodeAt(at - 1)) && isLow(text.charCodeAt(at))

/** `at` brought inside `text`, and before a pair it is in the middle of. */
export function placeIn(text, at) {
  const inside = clamp(at, 0, text.length)
  return inPair(text, inside) ? inside - 1 : inside
}

/** Where a caret said as `caret` is: at the end when that is no `[from, to]` of whole numbers. */
export function caretIn(text, caret) {
  if (!Array.isArray(caret) || caret.length !== 2 || !caret.every(Number.isInteger)) return [text.length, text.length]
  const [from, to] = caret.map((at) => placeIn(text, at)).sort((a, b) => a - b)
  return [from, to]
}

/** The beginning of `text` that fits in `room` code units. */
export const fit = (text, room = MAX_CHARS) => text.slice(0, placeIn(text, Math.max(0, room)))

/** What makes `after` out of `before`: `{at, gone, come}`, or null when they are the same. */
export function changeOf(before, after) {
  if (before === after) return null
  const least = Math.min(before.length, after.length)
  let at = 0
  while (at < least && before[at] === after[at]) at++
  if (inPair(before, at) || inPair(after, at)) at--
  let end = 0
  while (end < least - at && before[before.length - 1 - end] === after[after.length - 1 - end]) end++
  if (inPair(before, before.length - end) || inPair(after, after.length - end)) end--
  return { at, gone: before.length - at - end, come: after.slice(at, after.length - end) }
}

/** The looks that a word typed at their end is not in (field.moves, 2). */
const ENDS = new Set([LOOKS.indexOf('mark'), LOOKS.indexOf('name')])

/** One run after a change (`come`: how many code units came), or null when nothing is left of it (field.moves). */
function movedRun([from, to, look], a, gone, come) {
  const b = a + gone
  const by = come - gone
  if (b <= from) return [from + by, to + by, look]
  if (gone === 0 && a === to) return [from, ENDS.has(look) ? to : to + by, look]
  if (a >= to) return [from, to, look]
  if (from <= a && b <= to) return [from, to + by, look]
  if (a < from && b < to) return [a + come, to + by, look]
  if (a > from) return [from, a, look]
  return null
}

/** The runs a host has, after a change of the text. */
export function moved(runs, change) {
  if (!change) return runs
  return runs
    .map((run) => movedRun(run, change.at, change.gone, change.come.length))
    .filter((run) => run !== null && run[0] < run[1])
}

/** The runs of a look that are drawn over `text`, `[[from, to, look], …]` (field.look). */
export function runsIn(text, runs) {
  if (!Array.isArray(runs)) return []
  return runs.slice(0, MAX_RUNS).flatMap((run) => {
    if (!Array.isArray(run) || !run.every(Number.isInteger) || !(run[2] in LOOKS)) return []
    const [from, to] = [placeIn(text, run[0]), placeIn(text, run[1])]
    return from < to ? [[from, to, run[2]]] : []
  })
}

/**
 * How tall a field is whose text takes `lines` lines, and whether it scrolls (field.lines). `padding`: above and below, in
 * dp; `scale`: the person's text size.
 */
export function sizeOf(lines, { maxLines = LINES, padding = [0, 0], scale = 1 } = {}) {
  const most = clamp(Math.round(maxLines ?? LINES), 1, MAX_LINES)
  const shown = clamp(lines, 1, most)
  return { height: shown * LINE * scale + padding[0] + padding[1], scrolls: lines > most }
}

/**
 * What a key does (field.keys): `key`, the script's; `send`, submit; `line`, a new line; `none`, taken and nothing;
 * `system`, the system's own. `press`: `{key, shift?, alt?, mod?, repeat?, screen?, composing?}`, screen: of a keyboard drawn
 * on the screen. `field`: `{keys, hears, sends}`, whether shortcut and submit are subscribed.
 */
export function keyDoes(press, { keys, hears = true, sends = true }) {
  const { key, shift, alt, mod, repeat } = press
  if (press.composing) return 'system'
  const own = hears && Array.isArray(keys) && KEYS.includes(key) && keys.includes(key)
  if (key === 'enter') {
    if (press.screen || shift || alt) return 'line'
    if (!own && !sends) return 'line'
    if (repeat) return 'none'
    return own ? 'key' : 'send'
  }
  if (!own || press.screen || shift || alt || mod) return 'system'
  return repeat && !key.startsWith('arrow') ? 'none' : 'key'
}

/** Whether `text` is only the names or the paths of `files`, a line each: what a system puts beside files it copies. */
function namesOnly(text, files) {
  const lines = text
    .split(/[\r\n]+/)
    .map((line) => line.trim())
    .filter(Boolean)
  const names = files.map((file) => file.name).filter(Boolean)
  return lines.every((line) =>
    names.some((name) => line === name || line.endsWith(`/${name}`) || line.endsWith(`\\${name}`)),
  )
}

/** What a paste, or a drop, of `{text?, files?: [{name?}]}` is: `files`, `text` or `none` (field.files). `takes`: the field takes files. */
export function clipIs({ text = '', files = [] }, { takes, drop = false }) {
  if (takes && files.length && (drop || namesOnly(text, files))) return 'files'
  return text ? 'text' : 'none'
}

/**
 * A field as a host keeps it. Each method is one thing that happens to it, and answers with what the host says to the
 * script then: a text entry `{count, text, caret}`, or null for nothing.
 */
export class Field {
  text = ''
  count = 0
  caret = [0, 0]
  /** What is drawn: `[[from, to, look], …]`. */
  runs = []
  composing = null
  /** A write was dropped while something was composed: the script knows a text that isn't there. */
  refused = false

  #said() {
    this.refused = false
    return { count: this.count, text: this.text, caret: [...this.caret] }
  }

  #change(text, caret) {
    this.runs = moved(this.runs, changeOf(this.text, text))
    this.text = text
    this.caret = caretIn(text, caret)
  }

  /** The person changed the text to `text`, and the caret is at `caret` (missing: after what came). */
  edit(text, caret) {
    const change = changeOf(this.text, text)
    if (!change) return caret ? this.select(...caret) : null
    const after = change.at + change.come.length
    this.count++
    this.#change(text, caret ?? [after, after])
    return this.#said()
  }

  /** The person types or pastes `come` where the caret is, over what is selected. */
  type(come) {
    const [from, to] = this.caret
    const taken = fit(come.replace(/\r\n?/g, '\n'), MAX_CHARS - (this.text.length - (to - from)))
    if (!taken && from === to) return null
    const at = from + taken.length
    const text = this.text.slice(0, from) + taken + this.text.slice(to)
    if (text === this.text) return this.select(at, at)
    return this.edit(text, [at, at])
  }

  /** The person moved the caret, or selected something. */
  select(from, to = from) {
    const caret = caretIn(this.text, [from, to])
    if (caret[0] === this.caret[0] && caret[1] === this.caret[1]) return null
    this.caret = caret
    return this.#said()
  }

  /** The keyboard composes `word`: in the place of the one before, or where the caret is. */
  compose(word) {
    if (this.composing) this.caret = [...this.composing]
    const from = this.caret[0]
    const said = this.type(word)
    this.composing = [from, this.caret[1]]
    return said
  }

  /** It is over, and `word` (missing: what stands there) is what was chosen. */
  composed(word) {
    if (!this.composing) return null
    const said = word === undefined ? null : this.compose(word)
    this.composing = null
    return said ?? (this.refused ? this.#said() : null)
  }

  /** A write of the script, `[text, count, caret?]`: whether it landed. */
  write([text, count, caret]) {
    if (this.composing || count !== this.count) {
      if (count === this.count) this.refused = true
      return false
    }
    this.#change(fit(text), caret)
    return true
  }

  /** A look of the script, `[runs, count]` or null: whether it was taken. */
  look(look) {
    if (look !== null && (look[1] !== this.count || this.refused)) return false
    this.runs = look === null ? [] : runsIn(this.text, look[0])
    return true
  }
}
