/**
 * The colour tokens a tone or a hue names, as `--nui-*` variables. No imports: the plain parts (`parts.tsx`) bundle
 * this without the catalogue. `core.tsx` re-exports it.
 */

/** catalog.json › enums.tone. */
export type ToneName =
  | 'default'
  | 'secondary'
  | 'muted'
  | 'faint'
  | 'dim'
  | 'success'
  | 'warning'
  | 'danger'
  | 'accent'
  | 'attention'

const TONE: Record<ToneName, string> = {
  default: 'var(--nui-text)',
  secondary: 'var(--nui-text-secondary)',
  muted: 'var(--nui-muted)',
  faint: 'var(--nui-faint)',
  dim: 'var(--nui-dim)',
  success: 'var(--nui-success-text)',
  warning: 'var(--nui-warning)',
  danger: 'var(--nui-destructive-text)',
  // The app's accent is neutral: the secondary ink (never a brand colour).
  accent: 'var(--nui-text-secondary)',
  attention: 'var(--nui-attention)',
}

export function toneColor(tone: string | null | undefined): string {
  return TONE[(tone ?? 'default') as ToneName] ?? TONE.default
}

/** A tone that replaces a series' colour; null for `default`, a missing one and anything unknown. */
export function markTone(tone: unknown): ToneName | null {
  return typeof tone === 'string' && tone !== 'default' && Object.hasOwn(TONE, tone) ? (tone as ToneName) : null
}

export const HUES = ['blue', 'purple', 'teal', 'green', 'amber', 'rose'] as const

/** A hue's colour; null for `none` and anything unknown. */
export function hueColor(hue: string | null | undefined): string | null {
  return hue && (HUES as readonly string[]).includes(hue) ? `var(--nui-hue-${hue})` : null
}

/** A hue set as text (a chip's, a badge's label): its darker step in light. */
export function hueText(hue: string | null | undefined): string | null {
  return hue && (HUES as readonly string[]).includes(hue) ? `var(--nui-hue-${hue}-text)` : null
}

/** The series colours where none are given: blue, purple, teal, green, amber, rose in turn. */
export function seriesHue(hues: (string | null)[] | null, i: number): string {
  const given = hues?.[i]
  return hueColor(given) ?? `var(--nui-hue-${HUES[i % HUES.length]})`
}

/** `color` at `percent` % over transparent (a tint, an edge). */
export function mix(color: string, percent: number): string {
  return `color-mix(in srgb, ${color} ${percent}%, transparent)`
}
