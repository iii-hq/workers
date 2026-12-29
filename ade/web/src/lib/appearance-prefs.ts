import { createPrefStore } from '@iii-workers/editor-prefs'

/**
 * How the console looks on this device, beside light and dark
 * (`use-theme.ts`): the width of the chat and of its panels, the contrast, and
 * how fast panels open. One localStorage value, like the theme, because a phone, a dark room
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
  /** One side panel width in every chat; off, each chat keeps its own. */
  sharedPanelWidth: boolean
  /** That one width, as a part of the workspace tab (0..1). Not a setting of
      its own: dragging a divider sets it while `sharedPanelWidth` is on, and
      it is kept while that is off. */
  panelShare: number
}

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  chatWidth: 'comfortable',
  contrast: 'system',
  panelMs: 220,
  sharedPanelWidth: false,
  // What a panel gets when it opens beside a chat alone.
  panelShare: 0.5,
}

export const MAX_PANEL_MS = 400
export const PANEL_MS_STEP = 20

export const APPEARANCE_KEY = 'iii-appearance'
const MORE_CONTRAST_QUERY = '(prefers-contrast: more)'

const CHAT_WIDTHS: readonly unknown[] = ['comfortable', 'wide', 'full']
const CONTRASTS: readonly unknown[] = ['system', 'softer', 'standard', 'more']

function parsePanelMs(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DEFAULT_APPEARANCE.panelMs
  }
  return Math.min(MAX_PANEL_MS, Math.max(0, Math.round(value)))
}

function parsePanelShare(value: unknown): number {
  return typeof value === 'number' && value > 0 && value < 1
    ? value
    : DEFAULT_APPEARANCE.panelShare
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
    sharedPanelWidth: value.sharedPanelWidth === true,
    panelShare: parsePanelShare(value.panelShare),
  }),
})

export const readAppearance = store.read
export const writeAppearance = store.write
export const useAppearance = store.use

/** The contrast to draw: what was chosen, or what the device asks for. */
function drawnContrast(contrast: Contrast): 'softer' | 'more' | null {
  if (contrast === 'softer' || contrast === 'more') return contrast
  if (contrast === 'standard') return null
  return window.matchMedia?.(MORE_CONTRAST_QUERY).matches ? 'more' : null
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
  setOrRemove('data-contrast', drawnContrast(prefs.contrast))
  const { style } = document.documentElement
  if (prefs.panelMs === DEFAULT_APPEARANCE.panelMs) {
    style.removeProperty('--panel-duration')
  } else {
    style.setProperty('--panel-duration', `${prefs.panelMs}ms`)
  }
}

/**
 * Draw the stored choice and follow it: a change here or in another tab, and
 * the device's wish for more contrast. Called once, before the app renders.
 */
export function startAppearance(): () => void {
  const apply = () => applyAppearance(readAppearance())
  apply()
  const media = window.matchMedia?.(MORE_CONTRAST_QUERY)
  const unsubscribe = store.subscribe(apply)
  media?.addEventListener('change', apply)
  return () => {
    unsubscribe()
    media?.removeEventListener('change', apply)
  }
}
