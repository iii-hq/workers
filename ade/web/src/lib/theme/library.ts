import { createPrefStore } from '@iii-workers/editor-prefs'
import { CODE_TONE_NAMES } from './code'
import { CANONICAL_COLOR } from './color'
import { isRole, type Mode } from './palette'
import { LONGEST, themeIdFrom, themeName } from './theme-name'
import {
  BUILT_IN_THEMES,
  isThemeId,
  OWN_LOOK,
  type Theme,
  type ThemeSide,
} from './themes'

/** The themes somebody added, beside the built-in ones. */
export const THEMES_KEY = 'iii-themes'
/** More than anybody looks through, and far from filling the storage. */
export const MOST_THEMES = 100

type Data = Record<string, unknown>
const isData = (value: unknown): value is Data =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/** Out of the storage comes only what an import could have put there. */
function parseSide(value: unknown): ThemeSide | undefined {
  if (!isData(value) || !isData(value.colors)) return undefined
  const only = (data: unknown, known: (name: string) => boolean) =>
    Object.fromEntries(
      Object.entries(isData(data) ? data : {}).filter(
        ([name, color]) =>
          known(name) &&
          typeof color === 'string' &&
          CANONICAL_COLOR.test(color),
      ),
    )
  const colors = only(value.colors, isRole)
  if (Object.keys(colors).length === 0) return undefined
  const code = only(value.code, (name) =>
    CODE_TONE_NAMES.some((tone) => tone === name),
  )
  return Object.keys(code).length > 0 ? { colors, code } : { colors }
}

/** iii's own look and the themes that come with it: nobody else's. */
export const isBuiltIn = (id: string): boolean =>
  id === OWN_LOOK || BUILT_IN_THEMES.some((theme) => theme.id === id)

function parseThemes(value: unknown): Theme[] {
  if (!Array.isArray(value)) return []
  const themes: Theme[] = []
  for (const one of value.slice(0, MOST_THEMES)) {
    if (!isData(one) || !isThemeId(one.id)) continue
    const { id } = one
    const name = themeName(one.name, id)
    if (isBuiltIn(id) || themes.some((theme) => theme.id === id)) continue
    const light = parseSide(one.light)
    const dark = parseSide(one.dark)
    if (!light && !dark) continue
    themes.push({ id, name, ...(light && { light }), ...(dark && { dark }) })
  }
  return themes
}

const store = createPrefStore<{ themes: Theme[] }>({
  key: THEMES_KEY,
  event: 'iii:themes',
  defaults: { themes: [] },
  parse: (value) => ({ themes: parseThemes(value.themes) }),
})

export const addedThemes = (): readonly Theme[] => store.read().themes
export const subscribeThemes = store.subscribe
export const useAddedThemes = (): readonly Theme[] => store.use()[0].themes

export function findTheme(id: string): Theme | undefined {
  return [...BUILT_IN_THEMES, ...addedThemes()].find((theme) => theme.id === id)
}

/** The themes that have colours for this mode. */
export function themesFor(
  mode: Mode,
  added: readonly Theme[],
): readonly Theme[] {
  return [...BUILT_IN_THEMES, ...added].filter((theme) => theme[mode])
}

/** Why a theme wasn't kept: the browser has no room, or there are too many. */
export type NotKept = 'no room' | 'too many'

/** The same text for the same data, in whatever order it was put together. */
const textOf = (value: unknown): string =>
  JSON.stringify(value, (_, one: unknown) =>
    isData(one)
      ? Object.fromEntries(
          Object.entries(one).sort(([a], [b]) => (a < b ? -1 : 1)),
        )
      : one,
  )

/**
 * Put `themes` into the browser, all of them or nothing: where it doesn't keep
 * them, the ones from before are back.
 */
function write(themes: readonly Theme[]): NotKept | null {
  const before = addedThemes()
  const wanted = textOf(themes)
  store.write({ themes: [...themes] })
  let kept = false
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(THEMES_KEY) ?? '{}')
    kept = isData(stored) && textOf(stored.themes) === wanted
  } catch {
    /* blocked: nothing is kept */
  }
  if (kept && textOf(addedThemes()) === wanted) return null
  store.write({ themes: [...before] })
  return 'no room'
}

/** Add a theme, or put it in the place of `instead`, which is its own id
 *  unless it was renamed. Says why where that failed, and changed nothing. */
export function saveTheme(theme: Theme, instead = theme.id): NotKept | null {
  const themes = [...addedThemes()]
  const at = themes.findIndex(({ id }) => id === instead)
  if (at < 0 && themes.length >= MOST_THEMES) return 'too many'
  themes[at < 0 ? themes.length : at] = theme
  return write(themes)
}

export function deleteTheme(id: string): void {
  write(addedThemes().filter((theme) => theme.id !== id))
}

/** The same theme under the next free name: "Nord 2", "Nord 3". */
export function asCopy(theme: Theme): Theme {
  for (let number = 2; ; number += 1) {
    const end = ` ${number}`
    const start = [...theme.name].slice(0, LONGEST - end.length)
    const name = start.join('').trim() + end
    const id = themeIdFrom(name)
    if (!isBuiltIn(id) && !findTheme(id)) return { ...theme, id, name }
  }
}
