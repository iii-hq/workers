import { isRole } from '../theme/palette'

/**
 * What a style can say without drawing anything itself: how tall a row is,
 * what separates two groups, how the chosen one is marked. Each value sets a
 * token the shared parts read, so it counts in every page, a worker's too.
 *
 * A colour is never a number here. It is one of the theme's, in full or in
 * part, so a style fits every theme and both of its modes.
 */
type Read = (value: string) => string | null

/** `transparent`, a colour of the theme by name, or a share of it. */
const color: Read = (value) => {
  if (value === 'transparent') return value
  const [, name, share] =
    /^([a-z][a-z0-9-]*)(?: (\d{1,3})%)?$/.exec(value) ?? []
  if (name === undefined || !isRole(name)) return null
  if (share === undefined) return `var(--${name})`
  return Number(share) <= 100
    ? `color-mix(in oklab, var(--${name}) ${Number(share)}%, transparent)`
    : null
}

/** Text has to be read: its colours are the ones for text, and a share of one
 *  is never faint. */
const INK = ['foreground', 'sidebar-foreground', 'accent-ink', 'primary']
const LEAST_INK = 70
const ink: Read = (value) => {
  const [name, share] = value.split(' ')
  if (!INK.includes(name)) return null
  if (share !== undefined && Number.parseInt(share, 10) < LEAST_INK) return null
  return color(value)
}

const within =
  (unit: string, least: number, most: number): Read =>
  (value) => {
    const [, digits] = /^(\d{1,3}(?:\.\d{1,3})?)([a-z]*)$/.exec(value) ?? []
    if (digits === undefined || value !== `${digits}${unit}`) return null
    return Number(digits) >= least && Number(digits) <= most ? value : null
  }
const weight: Read = (value) =>
  ['400', '500', '600', '700'].includes(value) ? value : null
const tick: Read = (value) => (value === 'hidden' ? value : null)

interface Value {
  token: string
  read: Read
  /** It can take a mark or an edge away. It doesn't count for whoever asks for
   *  more contrast, or for colours of their own. */
  faint?: true
}

export const STYLE_VALUES = {
  'card-edge': { token: '--color-card-edge', read: color, faint: true },
  'popover-edge': { token: '--color-popover-edge', read: color, faint: true },
  'dialog-edge': { token: '--color-dialog-edge', read: color, faint: true },
  'row-line': { token: '--color-row-line', read: color, faint: true },
  'row-ink': { token: '--row-ink', read: ink, faint: true },
  'row-sm': { token: '--spacing-row-sm', read: within('rem', 1.5, 3) },
  'row-md': { token: '--spacing-row-md', read: within('rem', 1.5, 3) },
  'row-lg': { token: '--spacing-row-lg', read: within('rem', 1.5, 3.5) },
  'row-xl': { token: '--spacing-row-xl', read: within('rem', 2, 5) },
  'row-gap': { token: '--spacing-row-gap', read: within('rem', 0, 1) },
  'group-gap': { token: '--spacing-group-gap', read: within('rem', 0, 3) },
  selected: { token: '--color-selected', read: color, faint: true },
  'selected-hover': {
    token: '--color-selected-hover',
    read: color,
    faint: true,
  },
  'selected-edge': { token: '--color-selected-edge', read: color, faint: true },
  'selected-line': { token: '--color-selected-line', read: color, faint: true },
  'selected-ink': { token: '--selected-ink', read: ink, faint: true },
  'selected-weight': { token: '--selected-weight', read: weight },
  'selected-bar': { token: '--selected-bar', read: within('px', 0, 4) },
  'selected-tick': { token: '--selected-tick', read: tick, faint: true },
} as const satisfies Record<string, Value>

export type StyleValue = keyof typeof STYLE_VALUES
export type StyleValues = Partial<Record<StyleValue, string>>

const ALL = Object.entries(STYLE_VALUES) as [StyleValue, Value][]

/** The tokens of a style as the page takes them. A value that isn't one is
 *  left out, and the part keeps its own. */
export function styleTokens(
  values: StyleValues,
  { faint }: { faint: boolean },
): Map<string, string> {
  const tokens = new Map<string, string>()
  for (const [name, value] of ALL) {
    const given = values[name]
    const read = given === undefined ? null : value.read(given)
    if (read !== null && (faint || !value.faint)) tokens.set(value.token, read)
  }
  return tokens
}

/** Puts the values of a style on the page, and takes the last one's off. */
export function putStyleTokens(tokens: ReadonlyMap<string, string>): void {
  const { style } = document.documentElement
  for (const [, { token }] of ALL) {
    const next = tokens.get(token) ?? ''
    if (next) style.setProperty(token, next)
    else style.removeProperty(token)
  }
}
