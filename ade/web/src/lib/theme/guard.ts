import {
  apartAsSeen,
  type Color,
  contrast,
  distance,
  flatten,
  formatColor,
  mix,
  onScreen,
  parseColor,
  readableOn,
  seenWithoutRedGreen,
} from './color'
import { placeMeanings } from './meanings'
import {
  BLACK,
  type Colors,
  type Contrast,
  derivePalette,
  type Mode,
  OWN_LOOK_COLORS,
  type Palette,
  ROLES,
  type Role,
  WHITE,
} from './palette'

/** Lines may let what lies below shine through; every other colour is solid. */
const LINES: ReadonlySet<Role> = new Set(['border', 'input', 'sidebar-border'])

/** What a card, a dialog or a page is made of. */
const GROUNDS: readonly Role[] = ['background', 'card', 'popover']

const SURFACES: readonly Role[] = [
  ...GROUNDS,
  'sidebar',
  'muted',
  'accent',
  'secondary',
  'sidebar-accent',
]

/** The console writes `text-ink` on cards and rows of every kind, so each of
 *  these has to read on every surface, not only on the one it is named for. */
const TEXT: readonly Role[] = [
  'foreground',
  'card-foreground',
  'popover-foreground',
  'secondary-foreground',
  'accent-foreground',
  'sidebar-foreground',
  'sidebar-accent-foreground',
  'muted-foreground',
]

/** Beyond these no text reads on every surface, or red is only pink: a dark
 *  theme's surfaces are at most this light, a light theme's at least this. */
const DARK_MAX = { ground: 0.34, row: 0.38 }
const LIGHT_MIN = 0.86

/** `--state-step-1` and `-2`: the ink in a selected and in an active row. */
const STEPS = { light: [0.03, 0.06], dark: [0.06, 0.11] } as const

/** How see-through a button's fill is while it is hovered (button.tsx, and
 *  badge.tsx, whose links go furthest). */
const HOVERED_FILL = 0.8
/** `bg-input/30` and its hover steps: a field, and a quiet button's fill. */
const FIELD_FILLS = [0.3, 0.5, 0.8]

export interface GuardedPalette {
  palette: Palette
  /** The theme's own colours that had to change to be readable. */
  adjusted: Role[]
}

/**
 * The full palette of a theme's colours, readable whatever they are. It runs
 * each time a theme is painted, not only when one is imported, so nothing
 * that reaches the page can hide its text or an approval's buttons.
 */
export function guardPalette(
  mode: Mode,
  given: Partial<Record<Role, string>>,
  setting: Contrast = 'standard',
): GuardedPalette {
  const own = OWN_LOOK_COLORS[mode]
  const end = mode === 'dark' ? BLACK : WHITE
  const ground = parseColor(own.background) ?? end
  const background = asSurface(
    flatten(parseColor(given.background) ?? ground, ground),
    mode,
  )
  const primary = flatten(
    parseColor(given.primary) ?? parseColor(own.primary) ?? ground,
    background,
  )
  const colors = derivePalette(mode, background, primary)
  const asked = new Map<Role, string>()
  for (const role of ROLES) {
    const color = parseColor(given[role])
    if (!color) continue
    colors[role] = LINES.has(role) ? color : flatten(color, background)
    asked.set(role, formatColor(colors[role]))
  }

  for (const role of SURFACES) {
    const ground = GROUNDS.includes(role) || role === 'sidebar'
    colors[role] = asSurface(colors[role], mode, ground)
  }
  if (setting === 'softer') soften(colors, mode)
  if (setting === 'more') strengthenLines(colors, mode)
  guardText(colors, mode, setting)
  guardFields(colors)
  placeMeanings(
    colors,
    [...GROUNDS, 'sidebar' as const].map((role) => colors[role]),
    mode,
    setting,
  )
  guardButtons(colors, mode, setting, asked.has('accent-ink'))

  const palette = Object.fromEntries(
    ROLES.map((role) => [role, formatColor(colors[role])]),
  ) as Palette
  const adjusted = ROLES.filter(
    (role) => asked.has(role) && asked.get(role) !== palette[role],
  )
  return { palette, adjusted }
}

function asSurface(color: Color, mode: Mode, ground = true): Color {
  const most = ground ? DARK_MAX.ground : DARK_MAX.row
  const L =
    mode === 'dark' ? Math.min(most, color.L) : Math.max(LIGHT_MIN, color.L)
  // As it is shown: a strong blue's lightness is another one on the screen.
  return onScreen({ ...color, L })
}

/** The main text steps back from its page; quiet text has no room to. */
function soften(colors: Colors, mode: Mode): void {
  for (const role of TEXT) {
    if (role === 'muted-foreground') continue
    const { L } = colors[role]
    const softer = mode === 'dark' ? Math.min(L, 0.87) : Math.max(L, 0.3)
    colors[role] = { ...colors[role], L: softer }
  }
}

function strengthenLines(colors: Colors, mode: Mode): void {
  const line = mode === 'dark' ? WHITE : BLACK
  colors.border = { ...line, alpha: 0.3 }
  colors['sidebar-border'] = colors.border
  colors.input = { ...line, alpha: mode === 'dark' ? 0.4 : 0.5 }
}

/** A selected and an active row. */
const rowsOf = (colors: Colors, mode: Mode) =>
  STEPS[mode].map((step) => mix(colors.accent, colors.foreground, step))

function guardText(colors: Colors, mode: Mode, setting: Contrast): void {
  // A little more than it takes: a selected row has some of the text's own
  // colour in it, and moves along with it.
  const least = (setting === 'more' ? 7 : 4.5) + 0.12
  for (let round = 0; round < 4; round += 1) {
    const rows = rowsOf(colors, mode)
    const surfaces = [...SURFACES.map((role) => colors[role]), ...rows]
    for (const role of TEXT) {
      colors[role] = readableOn(colors[role], surfaces, least, mode)
    }
  }
  const open = [...GROUNDS, 'sidebar' as const].map((role) => colors[role])
  for (const role of ['ring', 'sidebar-ring'] as const) {
    colors[role] = readableOn(colors[role], open, 3, mode)
  }
  // Small and faint, so it needs its 4.5 more than any other text.
  const under = [
    ...SURFACES.map((role) => colors[role]),
    ...rowsOf(colors, mode),
  ]
  colors['ink-ghost'] = readableOn(colors['ink-ghost'], under, 4.6, mode)
  // Drawn as marks, not as words.
  colors.skill = readableOn(colors.skill, open, 3, mode)
}

/** A field's colour is also the fill of a quiet button, "Deny" among them: it
 *  gets fainter until the words on it read, a placeholder included. */
function guardFields(colors: Colors): void {
  const reads = (field: Color) =>
    GROUNDS.every((role) =>
      FIELD_FILLS.every((share) => {
        const fill = { ...field, alpha: field.alpha * share }
        const seen = flatten(fill, colors[role])
        return [
          colors.foreground,
          colors['muted-foreground'],
          colors['ink-ghost'],
        ].every((words) => contrast(words, seen) >= 4.5)
      }),
    )
  for (let step = 0; step < 40 && !reads(colors.input); step += 1) {
    colors.input = { ...colors.input, alpha: colors.input.alpha * 0.9 }
  }
}

/** The accent is no warning: "approve" must not look like the red of a failure
 *  or the amber of a warning, for red-green-blind eyes either. */
const ACCENT_APART = 0.11
const ACCENT_APART_COLOUR_BLIND = 0.06

/**
 * A filled button stands clear of its card, its words read at rest and under
 * the pointer, and its colour isn't taken for a failure's or a warning's. Of
 * the fills that do all that, the nearest to the theme's own: it gets lighter
 * or darker first, and paler only where that isn't enough.
 */
function guardButtons(
  colors: Colors,
  mode: Mode,
  setting: Contrast,
  ownInk: boolean,
): void {
  const alarms = [colors.destructive, colors['destructive-ink'], colors.warning]
  const seen = alarms.map(seenWithoutRedGreen)
  for (const [fill, words, below] of [
    ['primary', 'primary-foreground', GROUNDS],
    ['sidebar-primary', 'sidebar-primary-foreground', ['sidebar']],
  ] as const) {
    const under = below.map((role) => colors[role])
    const own = colors[fill]
    let best = { cost: Number.POSITIVE_INFINITY, fill: own, words: WHITE }
    for (const share of [1, 0.75, 0.5, 0.3]) {
      // From the theme's own shade outwards: 0, 1, -1, 2, -2 …
      for (let turn = 0; turn <= 90; turn += 1) {
        const step = turn % 2 === 0 ? -turn / 2 : (turn + 1) / 2
        const L = own.L + step * 0.02
        if (L < 0 || L > 1) continue
        const color = { ...own, L, C: own.C * share }
        const moved = Math.abs(step) * 0.02 + (1 - share) * 0.3
        if (moved >= best.cost) break
        if (under.some((surface) => contrast(color, surface) < 3)) continue
        const text = wordsOn(color, under, colors[words], setting)
        if (!text) continue
        const blind = seenWithoutRedGreen(color)
        const lack =
          Math.max(
            0,
            ...alarms.map((alarm) => ACCENT_APART - distance(color, alarm)),
          ) +
          Math.max(
            0,
            ...seen.map(
              (alarm) => ACCENT_APART_COLOUR_BLIND - apartAsSeen(blind, alarm),
            ),
          )
        // White words that turn black are a bigger change than a darker fill.
        const turned = Math.abs(text.L - colors[words].L) > 0.5 ? 0.25 : 0
        const cost = moved + turned + 20 * lack
        if (cost < best.cost) best = { cost, fill: color, words: text }
      }
    }
    colors[fill] = best.fill
    colors[words] = best.words
  }
  const open = [...GROUNDS, 'sidebar' as const].map((role) => colors[role])
  const ink = ownInk ? colors['accent-ink'] : colors.primary
  // A chip in the accent has its words on a wash of it (`bg-accent-muted`).
  const chips = open.map((surface) =>
    flatten({ ...colors.primary, alpha: 0.1 }, surface),
  )
  const least = setting === 'more' ? 7 : 4.5
  colors['accent-ink'] = readableOn(ink, [...open, ...chips], least, mode)
}

/** The words for a fill: the theme's own, white or black, whichever is first
 *  to read on it at rest and hovered; `null` where none does. */
function wordsOn(
  fill: Color,
  under: readonly Color[],
  own: Color,
  setting: Contrast,
): Color | null {
  const least = setting === 'more' ? 7 : 4.5
  const hovered = under.map((surface) =>
    flatten({ ...fill, alpha: HOVERED_FILL }, surface),
  )
  return (
    [own, WHITE, BLACK].find(
      (color) =>
        contrast(color, fill) >= least &&
        hovered.every((seen) => contrast(color, seen) >= 4.5),
    ) ?? null
  )
}
