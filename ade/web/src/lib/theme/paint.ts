import { CODE_TONE_NAMES, codeTones } from './code'
import { CANONICAL_COLOR } from './color'
import { guardPalette } from './guard'
import { findTheme } from './library'
import { type Contrast, type Mode, type Palette, ROLES } from './palette'
import type { Theme, ThemeSide } from './themes'

/** What `index.html` paints before the console's script arrives. */
export const PAINT_KEY = 'iii-theme-paint'

/** The theme chosen for light and the one for dark, by id. */
export type ThemeChoice = Record<Mode, string>

/** One mode of a theme, ready to be put on the page. */
interface Paint {
  id: string
  colors: Palette
  code?: ThemeSide['code']
}

/** The theme on the page; `null` is iii's own look. For what draws its own
 *  colours, such as the code editor: `html[data-theme]` tells of a change. */
let onThePage: Paint | null = null
export const paintedTheme = (): Paint | null => onThePage

function paintOf(
  mode: Mode,
  theme: Theme | undefined,
  contrast: Contrast,
): Paint | null {
  const side = theme?.[mode]
  if (!theme || !side) return null
  return {
    id: theme.id,
    colors: guardPalette(mode, side.colors, contrast).palette,
    code: side.code,
  }
}

/** Keep both modes for the next opening: the device may have changed from
 *  light to dark by then. */
function remember(paints: Record<Mode, Paint | null>): void {
  try {
    if (paints.light || paints.dark) {
      const text = JSON.stringify(paints)
      if (localStorage.getItem(PAINT_KEY) !== text) {
        localStorage.setItem(PAINT_KEY, text)
      }
    } else {
      localStorage.removeItem(PAINT_KEY)
    }
  } catch {
    // Blocked or full: the theme comes with the script instead, and the one
    // before it must not show up first.
    try {
      localStorage.removeItem(PAINT_KEY)
    } catch {
      /* blocked: nothing is read from it either */
    }
  }
}

/**
 * Put the theme chosen for `mode` on the page, or take the last one off, and
 * give back what is painted (`null` is iii's own look). Only the palette's
 * variables are set: the console and every worker page read them already.
 */
export function paintTheme(
  mode: Mode,
  choice: ThemeChoice,
  contrast: Contrast,
): Palette | null {
  const paints = {
    light: paintOf('light', findTheme(choice.light), contrast),
    dark: paintOf('dark', findTheme(choice.dark), contrast),
  }
  remember(paints)
  return put(mode, paints[mode])
}

/** Show a theme that nobody chose yet: the one pointed at or being made. It
 *  isn't remembered, so a reload is back at what was chosen. */
export function showTheme(
  mode: Mode,
  theme: Theme,
  contrast: Contrast,
): Palette | null {
  return put(mode, paintOf(mode, theme, contrast))
}

function put(mode: Mode, paint: Paint | null): Palette | null {
  const root = document.documentElement
  for (const role of ROLES) {
    const color = paint?.colors[role]
    if (color && CANONICAL_COLOR.test(color)) {
      root.style.setProperty(`--${role}`, color)
    } else {
      root.style.removeProperty(`--${role}`)
    }
  }
  const tones = paint && codeTones(mode, paint.colors, paint.code)
  for (const tone of CODE_TONE_NAMES) {
    const name = `--color-syntax-${tone}`
    if (tones) root.style.setProperty(name, tones[tone])
    else root.style.removeProperty(name)
  }
  onThePage = paint
  if (paint) root.dataset.themeId = paint.id
  else delete root.dataset.themeId
  return paint?.colors ?? null
}
