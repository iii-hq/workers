/**
 * What a person's own CSS may set: colours, borders, corners, letters and
 * shadows. Nothing here can move, hide, cover or resize a part of the page,
 * bring in text or a picture, or load an address.
 *
 * A list of what works, not of what doesn't: a property or a function nobody
 * thought of is left out by itself.
 */

/** Colours, and what mixes them. None of these can load anything. The
 *  console's own colours, `var(--color-…)`, are put in by `own-css.ts`; no
 *  other variable is, because it could stand for a length. */
const COLOR_FUNCTIONS = new Set([
  'rgb',
  'rgba',
  'hsl',
  'hsla',
  'hwb',
  'lab',
  'lch',
  'oklab',
  'oklch',
  'color',
  'color-mix',
  'light-dark',
])

const ROOT_PX = 16
/** How far a shadow may reach: less than the gap between two messages. */
const SHADOW_REACH = 16

const WORDS = /^[a-z][a-z\s-]*$/i
const COLOR_TEXT = /^[\w\s#%.,/()+-]*$/
const FONT_NAMES = /^[\p{L}\p{N}\s,'"_-]*$/u

const isColor = (value: string) =>
  COLOR_TEXT.test(value) &&
  Array.from(value.matchAll(/([\w-]*)\(/g)).every(([, name]) =>
    COLOR_FUNCTIONS.has(name.toLowerCase()),
  )

/** A length in CSS pixels; `null` for anything but px, rem and 0. */
function px(value: string): number | null {
  const [, number, unit] =
    /^(-?\d*\.?\d+(?:e-?\d+)?)(px|rem)?$/i.exec(value) ?? []
  if (number === undefined) return null
  const size = Number(number)
  if (!unit) return size === 0 ? 0 : null
  return unit.toLowerCase() === 'rem' ? size * ROOT_PX : size
}

const length =
  (min: number, max: number, ...words: string[]) =>
  (value: string) => {
    if (words.includes(value.toLowerCase())) return true
    const size = px(value)
    return size !== null && size >= min && size <= max
  }

/** Beside px: a share of the letters' own size. */
const orEm =
  (inPx: (value: string) => boolean, min: number, max: number) =>
  (value: string) => {
    const [, share] = /^(-?\d*\.?\d+)em$/i.exec(value) ?? []
    return share ? Number(share) >= min && Number(share) <= max : inPx(value)
  }

const number =
  (min: number, max: number, ...words: string[]) =>
  (value: string) => {
    if (words.includes(value.toLowerCase())) return true
    const size = /^\d*\.?\d+$/.test(value) ? Number(value) : Number.NaN
    return size >= min && size <= max
  }

const words = (value: string) => WORDS.test(value)

/** One or two radii of a corner. */
const corner = (value: string) =>
  value.split(/\s+/).every((one) => {
    const percent = /^(\d*\.?\d+)%$/.exec(one)
    return percent ? Number(percent[1]) <= 50 : length(0, 48)(one)
  })

/** Each shadow stays within its reach, so it can't be laid over what lies
 *  beside it. */
function shadow(value: string): boolean {
  if (value === 'none') return true
  if (!isColor(value)) return false
  // Without the colours only lengths and `inset` are left.
  let bare = value
  for (let before = ''; before !== bare; ) {
    before = bare
    bare = bare.replace(/[\w-]+\([^()]*\)/g, ' ')
  }
  return bare.split(',').every((layer) => {
    const sizes = layer
      .replace(/#[\da-f]+/gi, ' ')
      .split(/\s+/)
      .filter((part) => part && !WORDS.test(part))
      .map(px)
    if (sizes.length < 2 || sizes.includes(null)) return false
    const [x = 0, y = 0, blur = 0, spread = 0] = sizes.map((size) =>
      Math.abs(size ?? 0),
    )
    return Math.max(x, y) + blur + spread <= SHADOW_REACH
  })
}

type Rule = [name: RegExp, fits: (value: string) => boolean, hint: string]

/** The first that fits the property decides; the hint says what it takes. */
const RULES: Rule[] = [
  [
    /^(color|background-color|caret-color|accent-color)$/,
    isColor,
    'takes a colour',
  ],
  [
    /^(border(-[a-z]+){1,2}|outline|text-decoration)-color$/,
    isColor,
    'takes a colour',
  ],
  [
    /^(border(-[a-z]+){1,2}|outline|text-decoration)-style$/,
    words,
    'takes a word such as solid',
  ],
  [
    /^(border(-[a-z]+){1,2}|outline)-width$/,
    length(0, 8, 'thin', 'medium', 'thick'),
    'takes 0 to 8 px',
  ],
  [/^outline-offset$/, length(-8, 8), 'takes -8 to 8 px'],
  [/^border(-[a-z]+){2}-radius$/, corner, 'takes 0 to 48 px, or up to 50 %'],
  [
    /^(box|text)-shadow$/,
    shadow,
    `takes shadows in px that reach no further than ${SHADOW_REACH} px`,
  ],
  [/^text-decoration-line$/, words, 'takes a word such as underline'],
  [
    /^text-decoration-thickness$/,
    orEm(length(0, 8, 'auto', 'from-font'), 0, 0.2),
    'takes 0 to 8 px, or up to 0.2em',
  ],
  [
    /^text-underline-offset$/,
    orEm(length(-8, 8, 'auto'), -0.2, 0.2),
    'takes -8 to 8 px, or up to 0.2em',
  ],
  [
    /^font-family$/,
    (value) => FONT_NAMES.test(value),
    'takes the names of fonts',
  ],
  [/^font-size$/, length(8, 40), 'takes 8 to 40 px, also in rem'],
  [
    /^font-weight$/,
    number(1, 1000, 'normal', 'bold', 'bolder', 'lighter'),
    'takes 1 to 1000, normal or bold',
  ],
  [/^font-(style|variant-[a-z-]+|kerning)$/, words, 'takes a word'],
  [
    /^letter-spacing$/,
    orEm(length(-1, 8, 'normal'), -0.05, 0.2),
    'takes -1 to 8 px, or -0.05 to 0.2em',
  ],
  [
    /^word-spacing$/,
    orEm(length(-2, 16, 'normal'), -0.1, 0.4),
    'takes -2 to 16 px, or -0.1 to 0.4em',
  ],
  [
    /^line-height$/,
    number(0.9, 3, 'normal'),
    'takes a number without a unit, 0.9 to 3',
  ],
  [/^text-transform$/, words, 'takes a word such as uppercase'],
]

/** Back to what it was without this; no shorthand is worth a word for it. */
const BACK = new Set(['initial', 'inherit', 'unset'])

/** Why this property with this value doesn't work here; `null` if it does. */
export function whyNot(property: string, value: string): string | null {
  const rule = RULES.find(([name]) => name.test(property))
  if (!rule) return "can't be set here"
  const [, fits, hint] = rule
  if (BACK.has(value)) return null
  // An escape can spell anything, a brace or a semicolon can end the rule.
  if (!value || /[\\{};:@]/.test(value)) return hint
  return fits(value.trim()) ? null : hint
}

const NOTHING = new Set([
  'initial',
  'none',
  'normal',
  'auto',
  'auto auto',
  '0',
  '0%',
  '0% 0%',
  '0px 0px',
  '1',
  '100%',
  'repeat',
  'scroll',
  'stretch',
  'padding-box',
  'border-box',
])

/**
 * Whether a shorthand only filled this in: `background: red` also says "no
 * picture", and that isn't worth a word.
 */
export function isFilledIn(property: string, value: string): boolean {
  return (
    /^(background|border-image|font)-/.test(property) &&
    NOTHING.has(value.trim())
  )
}
