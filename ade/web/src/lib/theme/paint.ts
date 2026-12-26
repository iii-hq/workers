import { CODE_TONE_NAMES, codeTones } from './code'
import { CANONICAL_COLOR } from './color'
import { guardPalette } from './guard'
import { type Contrast, type Mode, type Palette, ROLES } from './palette'
import { findTheme } from './themes'

/** What `index.html` paints before the console's script arrives. */
export const PAINT_KEY = 'iii-theme-paint'

/** The theme chosen for light and the one for dark, by id. */
export type ThemeChoice = Record<Mode, string>

/** The palette on the page; `null` is iii's own look. For what draws its own
 *  colours, such as the code editor: `html[data-theme]` tells of a change. */
let onThePage: Palette | null = null
export const paintedPalette = (): Palette | null => onThePage

/** One mode of a theme, ready to be put on the page. */
interface Paint {
  id: string
  colors: Palette
}

function paintOf(
  mode: Mode,
  choice: ThemeChoice,
  contrast: Contrast,
): Paint | null {
  const theme = findTheme(choice[mode])
  const given = theme?.[mode]
  if (!theme || !given) return null
  return {
    id: theme.id,
    colors: guardPalette(mode, given, contrast).palette,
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
    light: paintOf('light', choice, contrast),
    dark: paintOf('dark', choice, contrast),
  }
  remember(paints)
  const root = document.documentElement
  const paint = paints[mode]
  for (const role of ROLES) {
    const color = paint?.colors[role]
    if (color && CANONICAL_COLOR.test(color)) {
      root.style.setProperty(`--${role}`, color)
    } else {
      root.style.removeProperty(`--${role}`)
    }
  }
  const tones = paint && codeTones(mode, paint.colors)
  for (const tone of CODE_TONE_NAMES) {
    const name = `--color-syntax-${tone}`
    if (tones) root.style.setProperty(name, tones[tone])
    else root.style.removeProperty(name)
  }
  onThePage = paint?.colors ?? null
  if (paint) root.dataset.themeId = paint.id
  else delete root.dataset.themeId
  return paint?.colors ?? null
}
