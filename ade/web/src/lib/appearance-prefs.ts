import { createPrefStore } from '@iii-workers/editor-prefs'
import { useSyncExternalStore } from 'react'
import { changeColorsAtOnce } from './at-once'
import { personalSetting } from './personal/personal-setting'
import { type AddedTheme, isBuiltIn, parseTheme } from './theme/library'
import { isThemeId } from './theme/themes'

/**
 * How the console looks, beside light and dark (`use-theme.ts`). The contrast,
 * the speed of panels and how solid menus are follow the person to every
 * browser (`FOLLOWS`). The width of the chat and the picture behind it are this
 * device's, one localStorage value: a phone and a wide screen each want
 * something else.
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
  /**
   * What an agent shows, over the themes chosen (`theme/colors.ts`), until the person undoes it, keeps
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

/** What `iii-appearance` had before these followed the person. */
const before = (field: string) => (): unknown =>
  JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? '{}')?.[field]
/** The person's, the same in every browser. */
const FOLLOWS = {
  contrast: personalSetting<Contrast>('console-contrast', before('contrast')),
  panelMs: personalSetting<number>(
    'console-panel-animation',
    before('panelMs'),
  ),
  menuOpacity: personalSetting<number>(
    'console-menu-opacity',
    before('menuOpacity'),
  ),
}
type Follows = keyof typeof FOLLOWS
const FIELDS = Object.keys(FOLLOWS) as Follows[]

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

/** The device's own. */
type Local = Omit<AppearancePrefs, Follows>
function localOf({
  contrast: _contrast,
  panelMs: _panelMs,
  menuOpacity: _menuOpacity,
  ...device
}: AppearancePrefs): Local {
  return device
}
const local = createPrefStore<Local>({
  key: APPEARANCE_KEY,
  event: 'iii:appearance',
  defaults: localOf(DEFAULT_APPEARANCE),
  parse: (value) => ({
    chatWidth: CHAT_WIDTHS.includes(value.chatWidth)
      ? (value.chatWidth as ChatWidth)
      : DEFAULT_APPEARANCE.chatWidth,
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

let last = DEFAULT_APPEARANCE
/** The same object until something in it changes. */
export function readAppearance(): AppearancePrefs {
  const next: AppearancePrefs = {
    ...local.read(),
    contrast: FOLLOWS.contrast.read(),
    panelMs: FOLLOWS.panelMs.read(),
    menuOpacity: FOLLOWS.menuOpacity.read(),
  }
  const fields = Object.keys(next) as (keyof AppearancePrefs)[]
  if (fields.some((field) => next[field] !== last[field])) last = next
  return last
}

export function writeAppearance({
  contrast,
  panelMs,
  menuOpacity,
  ...device
}: Partial<AppearancePrefs>): void {
  if (Object.keys(device).length > 0) local.write(device)
  if (contrast !== undefined) FOLLOWS.contrast.write(contrast)
  if (panelMs !== undefined) FOLLOWS.panelMs.write(panelMs)
  if (menuOpacity !== undefined) FOLLOWS.menuOpacity.write(menuOpacity)
}

/** Back to iii's own value, as if nothing had been chosen. */
export function resetAppearance(field: 'chatWidth' | Follows): void {
  if (field === 'chatWidth')
    local.write({ chatWidth: DEFAULT_APPEARANCE.chatWidth })
  else FOLLOWS[field].write(null)
}

export function subscribeAppearance(listener: () => void): () => void {
  const offs = [
    local.subscribe(listener),
    ...FIELDS.map((field) => FOLLOWS[field].subscribe(listener)),
  ]
  return () => {
    for (const off of offs) off()
  }
}

export const useAppearance = (): [
  AppearancePrefs,
  (patch: Partial<AppearancePrefs>) => void,
] => [
  useSyncExternalStore(
    subscribeAppearance,
    readAppearance,
    () => DEFAULT_APPEARANCE,
  ),
  writeAppearance,
]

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
  const unsubscribe = subscribeAppearance(apply)
  for (const wish of wishes) wish?.addEventListener('change', apply)
  return () => {
    unsubscribe()
    for (const wish of wishes) wish?.removeEventListener('change', apply)
  }
}
