import { createPrefStore } from '@iii-workers/editor-prefs'
import { CODE_TONE_NAMES } from './code'
import { plainColor } from './color'
import { chosenTheme, copiedTheme, isWorkerTheme, workerThemes } from './colors'
import { isRole, type Mode } from './palette'
import { LONGEST, themeIdFrom, themeName } from './theme-name'
import {
  BUILT_IN_THEMES,
  isThemeId,
  OWN_LOOK,
  type Theme,
  type ThemeSide,
} from './themes'

/**
 * The themes people and agents added, beside the built-in ones. They belong to
 * the installation (`installation.ts`); this is the browser's copy, there
 * before the server answers. With an ADE worker that keeps no themes, or as
 * long as none was reached, it is the only place they are.
 */
export interface AddedTheme extends Theme {
  /** An agent made it. */
  by_agent?: true
  /** An agent made it and nobody has kept it yet, so an agent can change it. */
  offered?: true
  /** A worker offers it: the script it came from. */
  from?: string
  /** It is chosen, and its worker isn't running. */
  away?: true
}

export const THEMES_KEY = 'iii-themes'
/** More than anybody looks through, and far from filling the storage. */
export const MOST_THEMES = 100
/** The server's most (`ade/src/theme_store.rs`) and those agents offer. */
const MOST_READ = 1100

type Data = Record<string, unknown>
const isData = (value: unknown): value is Data =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/** Out of the storage and from the server comes only what an import could have
 *  put there: names this console knows, and plain colours. */
function parseSide(value: unknown): ThemeSide | undefined {
  if (!isData(value) || !isData(value.colors)) return undefined
  const only = (data: unknown, known: (name: string) => boolean) =>
    Object.fromEntries(
      Object.entries(isData(data) ? data : {}).flatMap(([name, value]) => {
        const color = known(name) ? plainColor(value) : null
        return color ? [[name, color]] : []
      }),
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

/** An added theme, or `null` if there is none in `value`. */
export function parseTheme(value: unknown): AddedTheme | null {
  if (!isData(value) || !isThemeId(value.id) || isBuiltIn(value.id)) return null
  const light = parseSide(value.light)
  const dark = parseSide(value.dark)
  if (!light && !dark) return null
  return {
    id: value.id,
    name: themeName(value.name, value.id),
    ...(light && { light }),
    ...(dark && { dark }),
    ...(value.by_agent === true && { by_agent: true as const }),
    ...(value.offered === true && { offered: true as const }),
  }
}

/** The copy of a worker's theme. Its id is not one of a theme added here. */
function parseCopy(value: unknown): AddedTheme | null {
  if (!isData(value) || typeof value.id !== 'string') return null
  const light = parseSide(value.light)
  const dark = parseSide(value.dark)
  if (!light && !dark) return null
  return {
    id: value.id,
    name: themeName(value.name, value.id),
    ...(typeof value.from === 'string' && { from: value.from }),
    ...(light && { light }),
    ...(dark && { dark }),
  }
}

export function parseThemes(value: unknown): AddedTheme[] {
  if (!Array.isArray(value)) return []
  const themes = new Map<string, AddedTheme>()
  for (const one of value.slice(0, MOST_READ)) {
    const theme = parseTheme(one)
    if (theme && !themes.has(theme.id)) themes.set(theme.id, theme)
  }
  return [...themes.values()]
}

const store = createPrefStore<{ themes: AddedTheme[]; installed: boolean }>({
  key: THEMES_KEY,
  event: 'iii:themes',
  defaults: { themes: [], installed: false },
  parse: (value) => ({
    themes: parseThemes(value.themes),
    installed: value.installed === true,
  }),
})

export const addedThemes = (): readonly AddedTheme[] => store.read().themes
export const subscribeThemes = store.subscribe
export const useAddedThemes = (): readonly AddedTheme[] =>
  store.useValue()[0].themes
/** Whether the themes are the installation's, or only this browser's. */
export const areInstalled = (): boolean => store.read().installed
export const useAreInstalled = (): boolean => store.useValue()[0].installed

/** The server's themes take the place of the browser's copy. A browser that
 *  stores nothing has them until it is reloaded. */
export function takeOver(themes: readonly AddedTheme[]): void {
  const next = { themes: [...themes], installed: true }
  if (textOf(next) !== textOf(store.read())) store.write(next)
}

export function findTheme(id: string): AddedTheme | undefined {
  if (isWorkerTheme(id))
    return (
      workerThemes().find((theme) => theme.id === id) ??
      copiedTheme(id, parseCopy)
    )
  return [...BUILT_IN_THEMES, ...addedThemes()].find((theme) => theme.id === id)
}

/** The themes that have colours for this mode. A worker's that is chosen stands
 *  there while its worker is away, too: it is what the page is painted in. */
export function themesFor(
  mode: Mode,
  added: readonly AddedTheme[],
): readonly AddedTheme[] {
  const offered = workerThemes()
  const chosen = chosenTheme(mode)
  const away =
    isWorkerTheme(chosen) && !offered.some((theme) => theme.id === chosen)
      ? findTheme(chosen)
      : undefined
  return [
    ...BUILT_IN_THEMES,
    ...added,
    ...offered,
    ...(away ? [{ ...away, away: true as const }] : []),
  ].filter((theme) => theme[mode])
}

/** Why a theme wasn't kept: the browser has no room, there are too many, or
 *  the server has them and doesn't answer. */
export type NotKept = 'no room' | 'too many' | 'not reached'

/** The same text for the same data, in whatever order it was put together. */
export const textOf = (value: unknown): string =>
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
function write(themes: readonly AddedTheme[]): NotKept | null {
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

/** The theme that goes by this name, but for capitals, spaces and hyphens. */
export const themeNamed = (name: string): AddedTheme | undefined =>
  [...BUILT_IN_THEMES, ...addedThemes()].find(
    (theme) => themeIdFrom(theme.name) === themeIdFrom(name),
  )

/** An id for a new theme of this name. One that was renamed keeps its first
 *  id, by which other devices have chosen it, so this one may be taken. */
export function freeId(name: string): string {
  const id = themeIdFrom(name)
  for (let number = 2; ; number += 1) {
    const free = number === 2 ? id : `${id.slice(0, 40)}--${number - 1}`
    if (!isBuiltIn(free) && !findTheme(free)) return free
  }
}

/** `themes` with `theme` in the place of the one with its id, or at the end. */
export function withTheme(
  themes: readonly AddedTheme[],
  theme: AddedTheme,
): AddedTheme[] {
  const at = themes.findIndex(({ id }) => id === theme.id)
  const next = [...themes]
  next[at < 0 ? themes.length : at] = theme
  return next
}

/** Save a theme in this browser alone. Says why where that failed, and
 *  changed nothing. */
export function saveHere(theme: AddedTheme): NotKept | null {
  const next = withTheme(addedThemes(), theme)
  return next.length > MOST_THEMES ? 'too many' : write(next)
}

export function deleteHere(id: string): NotKept | null {
  return write(addedThemes().filter((theme) => theme.id !== id))
}

/** The same theme under the next free name: "Nord 2", "Nord 3". */
export function asCopy(
  theme: Theme,
  isTaken = (name: string) => themeNamed(name) !== undefined,
): Theme {
  for (let number = 2; ; number += 1) {
    const end = ` ${number}`
    const start = [...theme.name].slice(0, LONGEST - end.length)
    const name = start.join('').trim() + end
    if (!isTaken(name)) return { ...theme, id: freeId(name), name }
  }
}
