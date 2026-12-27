import { createPrefStore } from '@iii-workers/editor-prefs'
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
  /** The theme for light and the one for dark, by id. */
  lightTheme: string
  darkTheme: string
  /** The picture behind the chat, by the id it is kept under. */
  chatPicture: string | null
  /** How much of it shows, 0 to 100; never more than text can be read on. */
  chatPictureStrength: number
}

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  chatWidth: 'comfortable',
  contrast: 'system',
  panelMs: 220,
  lightTheme: OWN_LOOK,
  darkTheme: OWN_LOOK,
  chatPicture: null,
  chatPictureStrength: 100,
}

export const MAX_PANEL_MS = 400
export const PANEL_MS_STEP = 20

export const APPEARANCE_KEY = 'iii-appearance'
export const MORE_CONTRAST_QUERY = '(prefers-contrast: more)'

const CHAT_WIDTHS: readonly unknown[] = ['comfortable', 'wide', 'full']
const CONTRASTS: readonly unknown[] = ['system', 'softer', 'standard', 'more']

function parseNumber(value: unknown, max: number, fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback
  return Math.min(max, Math.max(0, Math.round(value)))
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
    // One this browser doesn't know stays chosen: it may come back.
    lightTheme: isThemeId(value.lightTheme) ? value.lightTheme : OWN_LOOK,
    darkTheme: isThemeId(value.darkTheme) ? value.darkTheme : OWN_LOOK,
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
  window.matchMedia?.(MORE_CONTRAST_QUERY).matches ?? false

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
  setOrRemove('data-contrast', contrast === 'standard' ? null : contrast)
  const { style } = document.documentElement
  if (prefs.panelMs === DEFAULT_APPEARANCE.panelMs) {
    style.removeProperty('--panel-duration')
  } else {
    style.setProperty('--panel-duration', `${prefs.panelMs}ms`)
  }
}

/**
 * Draw the stored choice and follow it: a change here or in another tab, and
 * the device's wish for more contrast. Called once, before the app renders;
 * `repaint` draws the theme again, which depends on both.
 */
export function startAppearance(repaint?: () => void): () => void {
  const apply = () => {
    applyAppearance(readAppearance())
    repaint?.()
  }
  apply()
  const media = window.matchMedia?.(MORE_CONTRAST_QUERY)
  const unsubscribe = store.subscribe(apply)
  media?.addEventListener('change', apply)
  return () => {
    unsubscribe()
    media?.removeEventListener('change', apply)
  }
}
