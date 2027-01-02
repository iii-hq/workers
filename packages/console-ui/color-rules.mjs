/**
 * Colours a page draws by itself, read from its CSS and scripts without a
 * parser. A theme changes the console's tokens; a colour written out stays
 * what it is, and can end up as white on white. `lint-worker-ui.mjs` reports
 * the findings. Hex, `rgb()` and `hsl()` in CSS are its `hex-color` rule's.
 */

const NAMED =
  'black|white|red|green|blue|yellow|orange|purple|pink|brown|gr[ae]y|cyan|magenta|teal|navy|maroon|olive|lime|aqua|fuchsia|silver|gold|indigo|violet|crimson|coral|salmon|tomato|orchid|turquoise|(?:dark|light|medium|deep|hot|pale|dim|slate|steel|royal|sky|sea|forest|spring|lawn|mid|dodger|cadet|corn|fire|indian|rosy|saddle|sandy)[a-z]+'
/** What a colour can be given to, in CSS, in a style object or in an SVG. */
const TAKES_COLOR = '(?:[\\w-]*color|background(?:-image)?|border(?:-(?:top|right|bottom|left|block|inline)(?:-(?:start|end))?)?|outline|fill|stroke|box-shadow|text-shadow|boxShadow|textShadow|text-decoration|column-rule)'

const NAMED_WORD = new RegExp(`(?<![\\w-])(?:${NAMED})(?![\\w-])`, 'i')
/** `oklch(from var(--color-ok) …)` starts from a token. */
const OTHER_FORMS = /\b(?:oklch|oklab|lch|lab|hwb|color)\(\s*(?!from\b)[\d.a-z]/i
const CSS_PROPERTY = new RegExp(`^${TAKES_COLOR}$`)

/**
 * A value without its quoted text, and without what stands in `var()`,
 * `url()` and `color-mix()`: `var(--x, white)` has a value for when the token
 * is missing, and a mix starts from a token.
 */
function bare(value) {
  const text = value.replace(/"[^"]*"|'[^']*'/g, ' ')
  let out = ''
  for (let i = 0; i < text.length; i++) {
    if (text[i] !== '(' || !/\b(?:var|url|color-mix)$/i.test(out.slice(-10))) {
      out += text[i]
      continue
    }
    for (let depth = 0; i < text.length; i++) {
      if (text[i] === '(') depth++
      else if (text[i] === ')' && --depth === 0) break
    }
    out += ' '
  }
  return out
}

/** Whether a declaration writes a colour out. */
export function drawsColor(property, value) {
  if (!CSS_PROPERTY.test(property) && !property.startsWith('--')) return false
  const text = bare(value)
  if (OTHER_FORMS.test(text)) return true
  // A custom property can hold any word; only a colour's own is meant.
  return CSS_PROPERTY.test(property) && NAMED_WORD.test(text)
}

const FUNCTION = '(?:rgba?|hsla?|oklch|oklab|lch|lab|hwb)\\(\\s*(?!from\\b)[\\d.]'
const HEX = '#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})(?![\\w-])'
const WRITTEN_OUT = new RegExp(`${HEX}|\\b${FUNCTION}`, 'i')

const IN_SCRIPT = TAKES_COLOR.replaceAll('-', '-?')
/** `stroke={…}`, `row.style.border = …`, `color: …`: what is given a colour. Not
 *  `data-color="teal"`, which names one of iii's tones. */
const GIVEN = new RegExp(`(?<![\\w-])(?!data-)(?:(?<attribute>${IN_SCRIPT})=(?=["'{])|(?<=\\.)(?<member>${IN_SCRIPT})\\s*=(?![=>])|${IN_SCRIPT}['"]?\\s*:)`, 'gi')
/** The attributes of an SVG that are only ever a colour. A part's own
 *  `color="teal"` can be the name of a tone. */
const SVG_COLOR = /^(?:fill|stroke|(?:stop|flood|lighting)-?color)$/i
/** Where `color: 'red'` is a style. In other data it can be a name of anything. */
const STYLE = /\bstyle=\{\{|\bCSSProperties\s*=\s*\{/g

/** A string on its own that is a colour: `'#fff'`, `"oklch(0.5 0.1 20)"`. */
const COLOR_STRING = new RegExp(`(['"\`])(${HEX}|\\b${FUNCTION}[^()'"\`$]*\\))\\1`, 'gi')
/** An address, an element or something compared: `href="#add"`, `closest('#dead')`. */
const NO_COLOR = /(?:\b(?:href|id|to|key|hash|htmlFor|anchor|placeholder)['"]?\s*(?:[:=]|[!=]==?)\s*\{?|\b(?:querySelector(?:All)?|closest|matches|getElementById|startsWith|endsWith|includes)\(|[!=]==?|\bcase)\s*$/
/** For when a token isn't there: `?? '#888'`, `('--color-ink', '#888')`. */
const FALLBACK = /(?:\?\?|\|\||['"]--[\w-]+['"]\s*,)\s*$/
/** Hex that could as well be a number or a word: `#1292`, `#add`, `#dead`. */
const COULD_BE_ELSE = /^#(?:\d+|(?!([a-f])\1\1$)[a-f]{3}|[0-9a-f]{4})$/i

/** Drawings: a logo keeps its colours in every theme. */
const DRAWING = /(?:^|\/)(?:icons?|logos?|marks?|brands?)(?:\.\w+$|\/)/i

/** Longer than any value a person writes. */
const LONGEST = 2000

/** The end of the string that starts at `i`. */
function endOfString(text, i) {
  const quote = text[i]
  for (let j = i + 1; j < text.length; j++) {
    if (text[j] === '\\') j++
    else if (text[j] === quote) return j + 1
    else if (text[j] === '\n' && quote !== '`') return i + 1
  }
  return text.length
}

/** `[index, text]` of each string in the value that starts at `start`: an
 *  attribute's string or its `{…}`, else an expression up to its end. */
function stringsOf(source, start, attribute) {
  const text = source.slice(start, start + LONGEST)
  if (attribute && text[0] !== '{') return [[start, text.slice(1, endOfString(text, 0) - 1)]]
  const found = []
  let depth = 0
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]
    if (ch === '"' || ch === "'" || ch === '`') {
      const end = endOfString(text, i)
      const inner = text.slice(i + 1, end - 1)
      found.push([start + i, inner])
      // What a template puts in: `1px solid ${on ? 'red' : edge}`.
      if (ch === '`') for (const one of inner.matchAll(/(['"])((?:(?!\1)[^\n])*)\1/g)) found.push([start + i + 1 + one.index, one[2]])
      i = end - 1
    } else if ('([{'.includes(ch)) depth++
    else if (')]}'.includes(ch)) {
      depth--
      if (depth < 0 || (attribute && depth === 0)) break
    } else if (depth === 0 && ',;'.includes(ch)) break
    // The next line goes on with the same value only as `? … : …` and the like.
    else if (depth === 0 && ch === '\n' && !/^\s*[?:|&+.]/.test(text.slice(i, i + 200))) break
  }
  return found
}

/** `[index]` of each colour a script writes out. */
export function drawnColors(source, file) {
  if (DRAWING.test(file)) return []
  const found = new Set()
  const before = (index) => source.slice(Math.max(0, index - 60), index)
  const skip = (index) => FALLBACK.test(before(index)) || NO_COLOR.test(before(index))
  const styles = [...source.matchAll(STYLE)].map((match) => {
    const start = match.index + match[0].length
    const end = source.slice(start, start + LONGEST * 2).search(/\}/)
    return [start, end < 0 ? start : start + end]
  })

  for (const match of source.matchAll(GIVEN)) {
    const { attribute, member } = match.groups
    const inStyle = styles.some(([from, to]) => match.index >= from && match.index < to)
    // Where a name such as `'red'` can only be a colour.
    const named = attribute ? SVG_COLOR.test(attribute) : member !== undefined || inStyle
    for (const [index, text] of stringsOf(source, match.index + match[0].length, attribute)) {
      if (skip(index) || /^\s*[!=]==?/.test(source.slice(index + text.length + 2, index + text.length + 12))) continue
      const value = bare(text)
      if (WRITTEN_OUT.test(value) || (named && NAMED_WORD.test(value))) found.add(index)
    }
  }
  for (const match of source.matchAll(COLOR_STRING)) {
    if (!skip(match.index) && !COULD_BE_ELSE.test(match[2])) found.add(match.index)
  }
  return [...found].sort((a, b) => a - b)
}
