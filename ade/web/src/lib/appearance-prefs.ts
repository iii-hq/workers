import { createPrefStore } from '@iii-workers/editor-prefs'
import { changeColorsAtOnce } from './at-once'
import { type AddedTheme, isBuiltIn, parseTheme } from './theme/library'
import { isThemeId, OWN_LOOK } from './theme/themes'

/**
 * How the console looks on this device, beside light and dark
 * (`use-theme.ts`): the width of the chat, the contrast, and how fast panels
 * open. One localStorage value, like the theme, because a phone, a dark room
 * and a wide screen each want something else, and more than one person can
 * use a console.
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
  /** The theme for light and the one for dark, by id. */
  lightTheme: string
  darkTheme: string
  /**
   * What an agent shows, over the two above, until the person undoes it, keeps
   * it or chooses something. What they had is never touched, so undoing is
   * taking this away, however often the agent changed it.
   */
  agentLook: AgentLook | null
  /** The last change of an agent this browser took, so that it isn't shown
   *  again after Undo. */
  agentChange: string | null
  /** The picture behind the chat, by the id it is kept under. */
  chatPicture: string | null
  /** How much of it shows, 0 to 100; never more than text can be read on. */
  chatPictureStrength: number
}

export interface AgentLook {
  id: string
  /** The theme as it was shown: the agent may change it for another window.
   *  Only iii's own go by their id. */
  theme?: AddedTheme
  /** The engine it is from. The look is the browser's, its themes aren't. */
  engine?: string
}

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  chatWidth: 'comfortable',
  contrast: 'system',
  panelMs: 220,
  menuOpacity: 100,
  lightTheme: OWN_LOOK,
  darkTheme: OWN_LOOK,
  agentLook: null,
  agentChange: null,
  chatPicture: null,
  chatPictureStrength: 100,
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

function parseNumber(value: unknown, max: number, fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback
  return Math.min(max, Math.max(0, Math.round(value)))
}

function parseAgentLook(value: unknown): AgentLook | null {
  if (typeof value !== 'object' || value === null) return null
  const {
    id,
    theme: stored,
    engine,
  } = value as Partial<Record<string, unknown>>
  if (!isThemeId(id)) return null
  if (isBuiltIn(id)) return { id }
  const theme = parseTheme(stored)
  if (theme?.id !== id) return null
  return { id, theme, ...(typeof engine === 'string' && { engine }) }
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
    panelMs: parseNumber(
      value.panelMs,
      MAX_PANEL_MS,
      DEFAULT_APPEARANCE.panelMs,
    ),
    menuOpacity: parseMenuOpacity(value.menuOpacity),
    // One this browser doesn't know stays chosen: it may come back.
    lightTheme: isThemeId(value.lightTheme) ? value.lightTheme : OWN_LOOK,
    darkTheme: isThemeId(value.darkTheme) ? value.darkTheme : OWN_LOOK,
    agentLook: parseAgentLook(value.agentLook),
    agentChange:
      typeof value.agentChange === 'string' ? value.agentChange : null,
    chatPicture:
      typeof value.chatPicture === 'string' ? value.chatPicture : null,
    chatPictureStrength: parseNumber(
      value.chatPictureStrength,
      100,
      DEFAULT_APPEARANCE.chatPictureStrength,
    ),
  }),
})

export const readAppearance = store.read
export const writeAppearance = store.write
export const useAppearance = store.use
export const subscribeAppearance = store.subscribe

/** Whether the browser keeps the choices for the next opening. */
export function appearanceIsKept(): boolean {
  try {
    const stored = localStorage.getItem(APPEARANCE_KEY) ?? '{}'
    const { lightTheme, darkTheme } = store.read()
    const kept = JSON.parse(stored)
    return (
      (kept.lightTheme ?? OWN_LOOK) === lightTheme &&
      (kept.darkTheme ?? OWN_LOOK) === darkTheme
    )
  } catch {
    return false
  }
}

/** The contrast to draw: what was chosen, or what the device asks for. Over a
 *  picture it is always more, so that more of the picture can show. */
export function drawnContrast(
  { contrast, chatPicture }: Pick<AppearancePrefs, 'contrast' | 'chatPicture'>,
  deviceWantsMore: boolean,
): Exclude<Contrast, 'system'> {
  if (chatPicture) return 'more'
  if (contrast !== 'system') return contrast
  return deviceWantsMore ? 'more' : 'standard'
}

/** Whether the device asks for more contrast right now. A component reads it
 *  with `useMediaQuery(MORE_CONTRAST_QUERY)`, so that it hears of a change. */
export const deviceWantsMoreContrast = (): boolean =>
  deviceWants(MORE_CONTRAST_QUERY)

const canBlur = (): boolean =>
  globalThis.CSS?.supports?.('backdrop-filter', 'blur(1px)') ?? true

/** How solid a menu is drawn: wholly where the browser can't blur, or the
 *  device or the person asks for the opposite of see-through. A component passes `wants` from
 *  `useMediaQuery`, so that it hears of a change. */
export function drawnMenuOpacity(
  {
    menuOpacity,
    ...prefs
  }: Pick<AppearancePrefs, 'contrast' | 'chatPicture' | 'menuOpacity'>,
  wants = deviceWants,
): number {
  const solid =
    !canBlur() ||
    drawnContrast(prefs, wants(MORE_CONTRAST_QUERY)) === 'more' ||
    wants(LESS_TRANSPARENCY_QUERY) ||
    wants(FORCED_COLORS_QUERY)
  return solid ? MAX_MENU_OPACITY : menuOpacity
}

function setOrRemove(name: string, value: string | null): void {
  const root = document.documentElement
  if (value === null) root.removeAttribute(name)
  else root.setAttribute(name, value)
}

export function applyAppearance(prefs: AppearancePrefs): void {
  setOrRemove(
    'data-chat-width',
    prefs.chatWidth === DEFAULT_APPEARANCE.chatWidth ? null : prefs.chatWidth,
  )
  const contrast = drawnContrast(prefs, deviceWantsMoreContrast())
  const attribute = contrast === 'standard' ? null : contrast
  if (attribute !== document.documentElement.getAttribute('data-contrast')) {
    changeColorsAtOnce(() => setOrRemove('data-contrast', attribute))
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
 * the device's wish for more contrast or less transparency. Called once,
 * before the app renders; `repaint` draws the theme again, which depends on
 * the first.
 */
export function startAppearance(repaint?: () => void): () => void {
  const apply = () => {
    applyAppearance(readAppearance())
    repaint?.()
  }
  apply()
  const wishes = WISHES.map((query) => window.matchMedia?.(query))
  const unsubscribe = store.subscribe(apply)
  for (const wish of wishes) wish?.addEventListener('change', apply)
  return () => {
    unsubscribe()
    for (const wish of wishes) wish?.removeEventListener('change', apply)
  }
}
