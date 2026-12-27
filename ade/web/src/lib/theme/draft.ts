import { formatColor, parseColor } from './color'
import { asCopy, freeId, themeNamed } from './library'
import { type Mode, OWN_LOOK_COLORS, type Role } from './palette'
import { themeIdFrom, themeName } from './theme-name'
import { OWN_LOOK, type Theme, type ThemeSide } from './themes'

/** A theme being made, with the steps before it. */
export interface Draft {
  theme: Theme
  /** The theme it was opened from; `null` for a new one. */
  from: string | null
  past: { theme: Theme; field: string; at: number }[]
}

/** Dragging in a colour picker is one step, not a hundred. */
const ONE_STEP_MS = 800
const MOST_STEPS = 100

/** One of iii's own colours, written the way a theme's are. */
function ownColor(mode: Mode, role: 'background' | 'primary'): string {
  const own = OWN_LOOK_COLORS[mode][role]
  const color = parseColor(own)
  return color ? formatColor(color) : own
}

export const ownSide = (mode: Mode): ThemeSide => ({
  colors: {
    background: ownColor(mode, 'background'),
    primary: ownColor(mode, 'primary'),
  },
})

/** A new theme that starts as `like`, or as iii's own page and button. */
export function newDraft(like: Theme | undefined, mode: Mode): Draft {
  const { light, dark } = like ?? { [mode]: ownSide(mode) }
  const name = 'My theme'
  const theme: Theme = {
    id: freeId(name),
    name,
    ...(light && { light }),
    ...(dark && { dark }),
  }
  const free = themeNamed(name) ? asCopy(theme) : theme
  return { theme: free, from: null, past: [] }
}

export const editDraft = (theme: Theme): Draft => ({
  theme,
  from: theme.id,
  past: [],
})

function step(draft: Draft, field: string, theme: Theme, now: number): Draft {
  const last = draft.past.at(-1)
  const same = last?.field === field && now - last.at < ONE_STEP_MS
  const past = same
    ? [...draft.past.slice(0, -1), { ...last, at: now }]
    : [...draft.past, { theme: draft.theme, field, at: now }].slice(-MOST_STEPS)
  return { ...draft, theme, past }
}

/** Set a colour, or with `null` leave it to be worked out again. Some words in
 *  the editor stand for several roles. Text that is no colour does nothing. */
export function withColor(
  draft: Draft,
  mode: Mode,
  roles: readonly Role[],
  value: string | null,
  now: number,
): Draft {
  const side = draft.theme[mode] ?? ownSide(mode)
  const parsed = parseColor(value)
  if (value !== null && !parsed) return draft
  const color = parsed ? formatColor(parsed) : undefined
  if (roles.every((role) => side.colors[role] === color)) return draft
  const colors = { ...side.colors }
  for (const role of roles) {
    if (color) colors[role] = color
    else delete colors[role]
  }
  // A side without a colour would be none.
  if (Object.keys(colors).length === 0) {
    colors.background = ownColor(mode, 'background')
  }
  const theme = { ...draft.theme, [mode]: { ...side, colors } }
  return step(draft, `${mode} ${roles[0]}`, theme, now)
}

export function withName(draft: Draft, name: string, now: number): Draft {
  return step(draft, 'name', { ...draft.theme, name }, now)
}

/** Give a theme colours for a mode it has none for. */
export function withSide(draft: Draft, mode: Mode, now: number): Draft {
  if (draft.theme[mode]) return draft
  const theme = { ...draft.theme, [mode]: ownSide(mode) }
  return step(draft, `${mode} side`, theme, now)
}

export function undone(draft: Draft): Draft {
  const last = draft.past.at(-1)
  if (!last) return draft
  return { ...draft, theme: last.theme, past: draft.past.slice(0, -1) }
}

/** The theme as it is saved, or what is wrong with its name. */
export function finished(
  draft: Draft,
): { theme: Theme } | { wrong: 'no name' } | { wrong: 'taken'; by: string } {
  if (!draft.theme.name.trim()) return { wrong: 'no name' }
  const name = themeName(draft.theme.name, 'My theme')
  const other = themeNamed(name)
  if (themeIdFrom(name) === OWN_LOOK || (other && other.id !== draft.from)) {
    return { wrong: 'taken', by: other?.name ?? name }
  }
  // Other devices have chosen it by its id: a new name leaves that alone.
  const id = draft.from ?? freeId(name)
  // Only the theme: whoever changes an agent's has made one of their own.
  const { light, dark } = draft.theme
  return {
    theme: { id, name, ...(light && { light }), ...(dark && { dark }) },
  }
}
