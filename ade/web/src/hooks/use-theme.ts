import { useCallback, useEffect, useState } from 'react'
import {
  deviceWantsMoreContrast,
  drawnContrast,
  readAppearance,
} from '@/lib/appearance-prefs'
import { changeColorsAtOnce } from '@/lib/at-once'
import { personalSetting } from '@/lib/personal/personal-setting'
import { onScreen } from '@/lib/theme/chosen'
import {
  paintTheme as paintPalette,
  showTheme as showPalette,
} from '@/lib/theme/paint'
import type { Theme as ColorTheme } from '@/lib/theme/themes'

/** The theme a surface renders in: what `html[data-theme]` says. */
export type Theme = 'light' | 'dark'
/** What the user asked for: a theme, or `system` to follow the OS. */
export type ThemePreference = Theme | 'system'

const KEY = 'iii-theme'
const DARK_QUERY = '(prefers-color-scheme: dark)'
const THEME_COLORS: Record<Theme, string> = {
  light: '#ffffff',
  dark: '#0a0a0a',
}
/** The phone's status bar and browser chrome take the colour at the very top
 *  of the page: the menu bar (`--sidebar`), not the canvas below it. */
const CHROME_COLORS: Record<Theme, string> = {
  light: '#fafafa',
  dark: '#171717',
}

function readTheme(): Theme {
  if (typeof document === 'undefined') return 'light'
  const attr = document.documentElement.dataset.theme
  return attr === 'dark' ? 'dark' : 'light'
}

function systemTheme(): Theme {
  if (typeof window === 'undefined' || !window.matchMedia) return 'light'
  return window.matchMedia(DARK_QUERY).matches ? 'dark' : 'light'
}

/** The theme a preference renders as right now. */
export function resolveTheme(preference: ThemePreference): Theme {
  return preference === 'system' ? systemTheme() : preference
}

/** The person's choice, the same in every browser. `KEY` has a copy of it:
 *  what index.html paints before the app loads, and what this browser had
 *  before the choice followed the person. */
const preference = personalSetting<ThemePreference>(
  'console-interface-theme',
  () => {
    const stored = localStorage.getItem(KEY)
    return stored === 'system' ? null : stored
  },
)
export const readThemePreference = preference.read

/** What the last painting depended on. */
let painted = ''

function whatToPaint() {
  const prefs = readAppearance()
  return {
    // The themes themselves: one may be replaced under the same name.
    choice: {
      light: onScreen('light', prefs).theme,
      dark: onScreen('dark', prefs).theme,
    },
    contrast: drawnContrast(prefs, deviceWantsMoreContrast()),
  }
}

/** A theme on the page that isn't chosen: pointed at, or being made. */
let shown: { theme: ColorTheme; mode: Theme } | null = null

/**
 * Show a theme without choosing it, in the mode it is shown for; `null` goes
 * back to what is chosen. A reload is back there as well.
 */
export function showTheme(next: typeof shown): void {
  if (!next && !shown) return
  shown = next
  applyDocumentTheme(next?.mode ?? resolveTheme(readThemePreference()))
}

/** Light or dark, in the colours of the theme chosen for it. */
export function applyDocumentTheme(theme: Theme): void {
  const root = document.documentElement
  const paint = whatToPaint()
  painted = JSON.stringify(paint)
  changeColorsAtOnce(() => {
    const palette =
      shown?.mode === theme
        ? showPalette(theme, shown.theme, paint.contrast)
        : paintPalette(theme, paint.choice, paint.contrast)
    // Set even when it stays the same: whoever draws colours of its own (the
    // code editor, a terminal, a worker's chart) watches this attribute, and
    // hears about a change from one dark theme to another this way.
    root.dataset.theme = theme
    root.style.colorScheme = theme
    root.style.backgroundColor = palette?.background ?? THEME_COLORS[theme]
    document
      .querySelector<HTMLMetaElement>('meta[name="theme-color"]')
      ?.setAttribute('content', palette?.sidebar ?? CHROME_COLORS[theme])
  })
}

/** Draw the page's theme again if another one was chosen, or its contrast. A
 *  change of the chat's width is none: every editor on the page would set up
 *  its colours again. */
export function repaintTheme(): void {
  if (JSON.stringify(whatToPaint()) === painted) return
  applyDocumentTheme(readTheme())
}

/**
 * Paint a theme at once. The page used to crossfade through a view
 * transition, but capturing the page first held the flip back 180–300ms on a
 * busy workspace; the toggle's own glyph turn is the feedback now.
 */
function paintTheme(theme: Theme): void {
  if (readTheme() === theme) return
  applyDocumentTheme(theme)
}

function paintPreference(): void {
  const wanted = readThemePreference()
  try {
    localStorage.setItem(KEY, wanted)
  } catch {
    /* best-effort */
  }
  paintTheme(resolveTheme(wanted))
}

/** Store a preference and paint the theme it resolves to. */
export function applyThemePreference(next: ThemePreference): void {
  preference.write(next)
  paintPreference()
}

/** Paint what is chosen, now and whenever another browser or tab chooses. */
export function followThemePreference(): () => void {
  paintPreference()
  return preference.subscribe(paintPreference)
}

/**
 * The theme the page is rendering in, kept in sync with `html[data-theme]`
 * from whichever caller changes it (the header switch, settings, the
 * Storybook toolbar). The setter is a shorthand for choosing that theme
 * outright; `useThemePreference` is the one that knows about `system`.
 */
export function useTheme(): [Theme, (next: Theme) => void] {
  const [theme, setThemeState] = useState<Theme>(() => readTheme())

  useEffect(() => {
    const root = document.documentElement
    const sync = () => {
      const next = readTheme()
      setThemeState((prev) => (prev === next ? prev : next))
    }
    const observer = new MutationObserver(sync)
    observer.observe(root, {
      attributes: true,
      attributeFilter: ['data-theme'],
    })
    return () => observer.disconnect()
  }, [])

  const setTheme = useCallback((next: Theme) => {
    applyThemePreference(next)
    setThemeState(next)
  }, [])
  return [theme, setTheme]
}

/**
 * The user's preference — light, dark, or follow the system — and its
 * setter. While the preference is `system`, an OS theme change repaints
 * the page; once a theme is chosen outright, the OS no longer has a say.
 */
export function useThemePreference(): [
  ThemePreference,
  (next: ThemePreference) => void,
] {
  const wanted = preference.useValue()

  useEffect(() => {
    if (wanted !== 'system' || typeof window === 'undefined') return
    const media = window.matchMedia?.(DARK_QUERY)
    if (!media) return
    const follow = () => paintTheme(systemTheme())
    media.addEventListener('change', follow)
    return () => media.removeEventListener('change', follow)
  }, [wanted])

  return [wanted, applyThemePreference]
}
