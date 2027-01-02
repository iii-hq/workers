import { createPrefStore } from '@iii-workers/editor-prefs'
import { changeColorsAtOnce } from './at-once'

/**
 * How the console looks on this device, beside light and dark
 * (`use-theme.ts`): the width of the chat, the contrast, how fast panels
 * open, and whether formulas are drawn. One localStorage value, like the
 * theme, because a phone, a dark room and a wide screen each want something
 * else, and more than one person can use a console.
 *
 * `applyAppearance` puts the choice on `<html>`; `index.css` does the rest. A
 * choice at its default leaves nothing there, so the untouched console is
 * iii's own look.
 *
 * The ranges and the widths' names are T3 Code's (see `ade/NOTICE`).
 */
export type ChatWidth = 'comfortable' | 'wide' | 'full'
/** `system` is the standard look, or `more` where the device asks for it. */
export type Contrast = 'system' | 'softer' | 'standard' | 'more'

export interface AppearancePrefs {
  chatWidth: ChatWidth
  contrast: Contrast
  /** How long a panel takes to open or close, in milliseconds; 0 is at once. */
  panelMs: number
  /** How solid a menu is, in percent; 100 lets nothing through. */
  menuOpacity: number
  /** Whether LaTeX in Markdown is drawn as a formula (`lib/math`). */
  math: boolean
}

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  chatWidth: 'comfortable',
  contrast: 'system',
  panelMs: 220,
  menuOpacity: 100,
  math: false,
}

export const MAX_PANEL_MS = 400
export const PANEL_MS_STEP = 20

export const MIN_MENU_OPACITY = 40
export const MAX_MENU_OPACITY = 100
export const MENU_OPACITY_STEP = 5

export const APPEARANCE_KEY = 'iii-appearance'
export const MORE_CONTRAST_QUERY = '(prefers-contrast: more)'
export const LESS_TRANSPARENCY_QUERY = '(prefers-reduced-transparency: reduce)'
export const FORCED_COLORS_QUERY = '(forced-colors: active)'
/** What a device can ask for that changes the look, here or in `index.css`. */
const WISHES = [
  MORE_CONTRAST_QUERY,
  LESS_TRANSPARENCY_QUERY,
  FORCED_COLORS_QUERY,
]
const deviceWants = (query: string): boolean =>
  window.matchMedia?.(query).matches ?? false

const CHAT_WIDTHS: readonly unknown[] = ['comfortable', 'wide', 'full']
const CONTRASTS: readonly unknown[] = ['system', 'softer', 'standard', 'more']

function parsePanelMs(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DEFAULT_APPEARANCE.panelMs
  }
  return Math.min(MAX_PANEL_MS, Math.max(0, Math.round(value)))
}

function parseMenuOpacity(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DEFAULT_APPEARANCE.menuOpacity
  }
  return Math.min(
    MAX_MENU_OPACITY,
    Math.max(MIN_MENU_OPACITY, Math.round(value)),
  )
}

const store = createPrefStore<AppearancePrefs>({
  key: APPEARANCE_KEY,
  event: 'iii:appearance',
  defaults: DEFAULT_APPEARANCE,
  parse: (value) => ({
    chatWidth: CHAT_WIDTHS.includes(value.chatWidth)
      ? (value.chatWidth as ChatWidth)
      : DEFAULT_APPEARANCE.chatWidth,
    contrast: CONTRASTS.includes(value.contrast)
      ? (value.contrast as Contrast)
      : DEFAULT_APPEARANCE.contrast,
    panelMs: parsePanelMs(value.panelMs),
    menuOpacity: parseMenuOpacity(value.menuOpacity),
    math: value.math === true,
  }),
})

export const readAppearance = store.read
export const writeAppearance = store.write
export const useAppearance = store.use

/** The contrast to draw: what was chosen, or what the device asks for. */
function drawnContrast(
  contrast: Contrast,
  wants = deviceWants,
): 'softer' | 'more' | null {
  if (contrast === 'softer' || contrast === 'more') return contrast
  if (contrast === 'standard') return null
  return wants(MORE_CONTRAST_QUERY) ? 'more' : null
}

const canBlur = (): boolean =>
  globalThis.CSS?.supports?.('backdrop-filter', 'blur(1px)') ?? true

/** How solid a menu is drawn: wholly where the browser can't blur, or the
 *  device or the person asks for the opposite of see-through. A component passes `wants` from
 *  `useMediaQuery`, so that it hears of a change. */
export function drawnMenuOpacity(
  { contrast, menuOpacity }: Pick<AppearancePrefs, 'contrast' | 'menuOpacity'>,
  wants = deviceWants,
): number {
  const solid =
    !canBlur() ||
    drawnContrast(contrast, wants) === 'more' ||
    wants(LESS_TRANSPARENCY_QUERY) ||
    wants(FORCED_COLORS_QUERY)
  return solid ? MAX_MENU_OPACITY : menuOpacity
}

function setOrRemove(name: string, value: string | null): void {
  const root = document.documentElement
  if (value === null) root.removeAttribute(name)
  else root.setAttribute(name, value)
}

export function applyAppearance(prefs: Omit<AppearancePrefs, 'math'>): void {
  setOrRemove(
    'data-chat-width',
    prefs.chatWidth === DEFAULT_APPEARANCE.chatWidth ? null : prefs.chatWidth,
  )
  const contrast = drawnContrast(prefs.contrast)
  if (contrast !== document.documentElement.getAttribute('data-contrast')) {
    changeColorsAtOnce(() => setOrRemove('data-contrast', contrast))
  }
  const { style } = document.documentElement
  if (prefs.panelMs === DEFAULT_APPEARANCE.panelMs) {
    style.removeProperty('--panel-duration')
  } else {
    style.setProperty('--panel-duration', `${prefs.panelMs}ms`)
  }
  const opacity = drawnMenuOpacity(prefs)
  setOrRemove('data-glass', opacity < MAX_MENU_OPACITY ? '' : null)
  if (opacity < MAX_MENU_OPACITY) {
    style.setProperty('--glass-opacity', `${opacity}%`)
  } else {
    style.removeProperty('--glass-opacity')
  }
}

/**
 * Draw the stored choice and follow it: a change here or in another tab, and
 * the device's wish for more contrast or less transparency. Called once, before the app renders.
 */
export function startAppearance(): () => void {
  const apply = () => applyAppearance(readAppearance())
  apply()
  const wishes = WISHES.map((query) => window.matchMedia?.(query))
  const unsubscribe = store.subscribe(apply)
  for (const wish of wishes) wish?.addEventListener('change', apply)
  return () => {
    unsubscribe()
    for (const wish of wishes) wish?.removeEventListener('change', apply)
  }
}
