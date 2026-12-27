import type { CodeTone } from './code'
import type { Role } from './palette'

/** One mode of a theme: some of the palette's colours, and of code's. What it
 *  leaves out is worked out (`palette.ts`) or iii's own (`code.ts`). */
export interface ThemeSide {
  colors: Partial<Record<Role, string>>
  code?: Partial<Record<CodeTone, string>>
}

/** A theme: a name and colours for light, for dark or for both. */
export interface Theme {
  id: string
  name: string
  light?: ThemeSide
  dark?: ThemeSide
}

/** iii's own look: no theme at all, the stylesheet as it is. */
export const OWN_LOOK = 'iii'

const THEME_ID = /^[a-z0-9][a-z0-9-]{0,47}$/
export const isThemeId = (value: unknown): value is string =>
  typeof value === 'string' && THEME_ID.test(value)

/** The seeds of T3 Code's four themes of these names (see `ade/NOTICE`); the
 *  rest of each palette is worked out here. Ember's button is brown and sand
 *  instead of T3's orange, which sits between iii's red and amber. */
export const BUILT_IN_THEMES: readonly Theme[] = [
  {
    id: 'grove',
    name: 'Grove',
    light: {
      colors: {
        background: 'oklch(0.9724 0.0055 157.15)',
        primary: 'oklch(0.5233 0.1123 158.09)',
        sidebar: 'oklch(0.9365 0.0146 163.55)',
      },
    },
    dark: {
      colors: {
        background: 'oklch(0.2609 0.0215 162.75)',
        primary: 'oklch(0.7962 0.1331 157.32)',
        sidebar: 'oklch(0.3099 0.0328 160.94)',
      },
    },
  },
  {
    id: 'ocean',
    name: 'Ocean',
    light: {
      colors: {
        background: 'oklch(0.9742 0.0029 241.6)',
        primary: 'oklch(0.5367 0.1202 247.01)',
        sidebar: 'oklch(0.9393 0.0119 241.73)',
      },
    },
    dark: {
      colors: {
        background: 'oklch(0.2426 0.0241 250.57)',
        primary: 'oklch(0.7589 0.1058 241.55)',
        sidebar: 'oklch(0.2904 0.032 247.27)',
      },
    },
  },
  {
    id: 'ember',
    name: 'Ember',
    light: {
      colors: {
        background: 'oklch(0.9765 0.0027 60.73)',
        primary: 'oklch(0.4 0.07 58)',
        sidebar: 'oklch(0.9423 0.0115 50.79)',
      },
    },
    dark: {
      colors: {
        background: 'oklch(0.2459 0.0191 42.04)',
        primary: 'oklch(0.87 0.075 65)',
        sidebar: 'oklch(0.2933 0.0296 46.88)',
      },
    },
  },
  {
    id: 'iris',
    name: 'Iris',
    light: {
      colors: {
        background: 'oklch(0.9765 0.0039 303.23)',
        primary: 'oklch(0.5253 0.1537 294.18)',
        sidebar: 'oklch(0.9414 0.0147 300.47)',
      },
    },
    dark: {
      colors: {
        background: 'oklch(0.226 0.0311 293.74)',
        primary: 'oklch(0.6717 0.1691 293.93)',
        sidebar: 'oklch(0.2667 0.0447 294.14)',
      },
    },
  },
]
