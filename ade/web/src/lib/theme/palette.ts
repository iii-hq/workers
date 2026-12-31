import { type Color, contrast } from './color'

/**
 * A theme's colours are the variables of iii's own palette (`src/index.css`),
 * without the dashes. The console's surfaces, text, lines and states, and a
 * worker page's, are aliases of these, so a theme sets these and nothing
 * else. Colours that name something (a project, an account, a worker)
 * keep their own; code's are in `code.ts`.
 */
export const ROLES = [
  'background',
  'foreground',
  'card',
  'card-foreground',
  'popover',
  'popover-foreground',
  'primary',
  'primary-foreground',
  'secondary',
  'secondary-foreground',
  'muted',
  'muted-foreground',
  'accent',
  'accent-foreground',
  'destructive',
  'destructive-foreground',
  'destructive-ink',
  'border',
  'input',
  'ring',
  'sidebar',
  'sidebar-foreground',
  'sidebar-primary',
  'sidebar-primary-foreground',
  'sidebar-accent',
  'sidebar-accent-foreground',
  'sidebar-border',
  'sidebar-ring',
  'success',
  'warning',
  'skill',
  'chart-1',
  'chart-2',
  'chart-3',
  'chart-4',
  'chart-5',
  /** The accent as a glyph, a link or small text. */
  'accent-ink',
  /** The faintest text: a time, a count, a placeholder. */
  'ink-ghost',
] as const

export type Role = (typeof ROLES)[number]
const ROLE_NAMES: ReadonlySet<string> = new Set(ROLES)
export const isRole = (name: string): name is Role => ROLE_NAMES.has(name)
export type Mode = 'light' | 'dark'
export type Palette = Record<Role, string>
/** The contrast setting of `appearance-prefs.ts`, as it is drawn. */
export type Contrast = 'softer' | 'standard' | 'more'

/** iii's own look in small, for a theme that leaves out its page or button
 *  and for its preview. The stylesheet's values, held by a test. */
export const OWN_LOOK_COLORS = {
  light: {
    background: 'oklch(1 0 0)',
    sidebar: 'oklch(0.985 0 0)',
    foreground: 'oklch(0.145 0 0)',
    'muted-foreground': 'oklch(0.556 0 0)',
    primary: 'oklch(0.488 0.243 264.376)',
  },
  dark: {
    background: 'oklch(0.145 0 0)',
    sidebar: 'oklch(0.205 0 0)',
    foreground: 'oklch(0.985 0 0)',
    'muted-foreground': 'oklch(0.708 0 0)',
    primary: 'oklch(0.424 0.199 265.638)',
  },
} as const satisfies Record<Mode, Partial<Palette>>

export type Colors = Record<Role, Color>

export const WHITE: Color = { L: 1, C: 0, h: 0, alpha: 1 }
export const BLACK: Color = { L: 0, C: 0, h: 0, alpha: 1 }

const blackOrWhiteOn = (fill: Color) =>
  contrast(WHITE, fill) >= contrast(BLACK, fill) ? WHITE : BLACK

/** Every colour from two: the page, and what a filled button has. */
export function derivePalette(
  mode: Mode,
  background: Color,
  primary: Color,
): Colors {
  const dark = mode === 'dark'
  const grey = background.C < 0.002
  const hue = primary.C < 0.02 ? background.h : primary.h
  const tint = grey ? 0 : Math.min(0.03, primary.C * 0.12)
  /** The page, `distance` lighter in the dark and darker in the light. */
  const away = (distance: number, strength = 1): Color => ({
    L: background.L + (dark ? distance : -distance),
    C: Math.max(background.C, tint * strength),
    h: grey ? hue : background.h,
    alpha: 1,
  })
  const solid = (L: number, C: number, h = hue): Color => ({
    L,
    C,
    h,
    alpha: 1,
  })
  const chart = (lift: number): Color => ({
    ...primary,
    L: Math.min(0.88, Math.max(0.42, primary.L + lift)),
    C: Math.max(0.1, primary.C * 0.9),
  })
  const text = solid(dark ? 0.96 : 0.17, tint / 2)
  const line: Color = { ...(dark ? WHITE : BLACK), alpha: dark ? 0.12 : 0.1 }
  const ring = solid(dark ? 0.6 : 0.65, primary.C * 0.5)
  const hover = away(dark ? 0.1 : 0.035, 1.6)
  return {
    background,
    foreground: text,
    // A light card has no room above the page, so it has the page's colour.
    card: dark ? away(0.05) : background,
    'card-foreground': text,
    popover: dark ? away(0.07) : background,
    'popover-foreground': text,
    primary,
    'primary-foreground': blackOrWhiteOn(primary),
    secondary: away(dark ? 0.12 : 0.045, 1.6),
    'secondary-foreground': text,
    muted: away(dark ? 0.1 : 0.035),
    'muted-foreground': solid(dark ? 0.72 : 0.5, tint),
    accent: hover,
    'accent-foreground': text,
    destructive: solid(dark ? 0.704 : 0.577, dark ? 0.191 : 0.245, 25),
    'destructive-foreground': WHITE,
    'destructive-ink': solid(dark ? 0.704 : 0.505, 0.2, 25),
    border: line,
    input: { ...line, alpha: dark ? 0.17 : 0.14 },
    ring,
    sidebar: away(dark ? 0.04 : 0.02),
    'sidebar-foreground': text,
    'sidebar-primary': primary,
    'sidebar-primary-foreground': blackOrWhiteOn(primary),
    'sidebar-accent': hover,
    'sidebar-accent-foreground': text,
    'sidebar-border': line,
    'sidebar-ring': ring,
    success: solid(dark ? 0.723 : 0.627, 0.2, 149.4),
    warning: solid(dark ? 0.769 : 0.666, 0.18, dark ? 70 : 58.3),
    skill: solid(dark ? 0.627 : 0.558, 0.27, 303),
    'chart-1': chart(0.32),
    'chart-2': chart(0.14),
    'chart-3': chart(0.06),
    'chart-4': chart(0),
    'chart-5': chart(-0.06),
    'accent-ink': primary,
    'ink-ghost': solid(0.6, tint),
  }
}
