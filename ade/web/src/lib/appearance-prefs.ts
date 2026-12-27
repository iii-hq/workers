import { createPrefStore } from '@iii-workers/editor-prefs'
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
  lightTheme: OWN_LOOK,
  darkTheme: OWN_LOOK,
  agentLook: null,
  agentChange: null,
}

export const MAX_PANEL_MS = 400
export const PANEL_MS_STEP = 20

export const APPEARANCE_KEY = 'iii-appearance'
export const MORE_CONTRAST_QUERY = '(prefers-contrast: more)'

const CHAT_WIDTHS: readonly unknown[] = ['comfortable', 'wide', 'full']
const CONTRASTS: readonly unknown[] = ['system', 'softer', 'standard', 'more']

function parsePanelMs(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DEFAULT_APPEARANCE.panelMs
  }
  return Math.min(MAX_PANEL_MS, Math.max(0, Math.round(value)))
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
    // One this browser doesn't know stays chosen: it may come back.
    lightTheme: isThemeId(value.lightTheme) ? value.lightTheme : OWN_LOOK,
    darkTheme: isThemeId(value.darkTheme) ? value.darkTheme : OWN_LOOK,
    agentLook: parseAgentLook(value.agentLook),
    agentChange:
      typeof value.agentChange === 'string' ? value.agentChange : null,
  }),
})

export const readAppearance = store.read
export const writeAppearance = store.write
export const useAppearance = store.use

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

/** The contrast to draw: what was chosen, or what the device asks for. */
export function drawnContrast(
  contrast: Contrast,
  deviceWantsMore: boolean,
): Exclude<Contrast, 'system'> {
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
  const contrast = drawnContrast(prefs.contrast, deviceWantsMoreContrast())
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
