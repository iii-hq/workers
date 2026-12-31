/** The colours to draw in: one glyph tone of the console's palette per name. */

/** The hexes are for a page without the console's tokens. */
const TONES = {
  rose: '#e11d48',
  amber: '#b7791f',
  green: '#15803d',
  blue: '#2563eb',
  purple: '#7c3aed',
} as const

export type Tone = keyof typeof TONES
export const TONE_NAMES = Object.keys(TONES) as [Tone, ...Tone[]]

/** Spelled out, so a worker's build finds the tokens it checks. */
const CSS_COLORS: Readonly<Record<Tone, string>> = {
  rose: 'var(--color-glyph-rose, #e11d48)',
  amber: 'var(--color-glyph-amber, #b7791f)',
  green: 'var(--color-glyph-green, #15803d)',
  blue: 'var(--color-glyph-blue, #2563eb)',
  purple: 'var(--color-glyph-purple, #7c3aed)',
}

/** The tone as CSS, which follows the theme. */
export const toneColor = (tone: Tone): string => CSS_COLORS[tone]

export function toneOf(color: string | undefined): Tone | null {
  return TONE_NAMES.find((tone) => toneColor(tone) === color) ?? null
}

/** What a token of the console's is now, for a canvas, which reads no variables. */
export function tokenValue(token: string, fallback: string): string {
  if (typeof getComputedStyle !== 'function') return fallback
  return getComputedStyle(document.documentElement).getPropertyValue(token).trim() || fallback
}

export const toneValue = (tone: Tone): string => tokenValue(`--color-glyph-${tone}`, TONES[tone])

/** A mark's colour for a canvas. */
export function canvasColor(color: string): string {
  const tone = toneOf(color)
  return tone ? toneValue(tone) : color
}
