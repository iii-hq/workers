import { CODE_TONE_NAMES, type CodeTone } from './code'
import { CANONICAL_COLOR, contrast, formatColor, parseColor } from './color'
import { parseJsonc } from './jsonc'
import { BLACK, isRole, type Mode, type Role, WHITE } from './palette'
import { themeIdFrom, themeName } from './theme-name'
import type { Theme, ThemeSide } from './themes'

/**
 * A theme file is somebody else's: iii's own export, T3 Code's or VS Code's.
 * It is read as data. The theme that comes out is built here, from names this
 * file knows and colours `color.ts` could read; nothing of the file itself is
 * kept, no address in it is ever opened, and own CSS is left where it is.
 *
 * Which of VS Code's colours says what, and the rule for its code colours, are
 * T3 Code's (`packages/shared/src/vscodeThemeImport.ts`, see `ade/NOTICE`).
 */
export const THEME_FORMAT = 'iii-theme'
export const THEME_VERSION = 1

/** VS Code's largest themes have about 200 KB. */
export const MAX_THEME_BYTES = 1_000_000

/** Why a file is no theme, in words for the person who chose it. */
export class ThemeFileError extends Error {}

export interface ReadTheme {
  theme: Theme
  /** What the file has and the theme doesn't: other things than colours, and
   *  colours that couldn't be read. */
  left: string[]
}

type Data = Record<string, unknown>
const isData = (value: unknown): value is Data =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
/** Only what the file itself names, not what every object has. */
const own = (data: Data, key: string): unknown =>
  Object.hasOwn(data, key) ? data[key] : undefined

const plain = (value: unknown): string | null => {
  // Written once more, its last digit could be another one.
  if (typeof value === 'string' && CANONICAL_COLOR.test(value)) return value
  const color = parseColor(value)
  return color && formatColor(color)
}

export function readThemeFile(text: string, fileName: string): ReadTheme {
  if (text.length > MAX_THEME_BYTES) {
    throw new ThemeFileError('This file is too big for a theme.')
  }
  let data: unknown
  try {
    data = parseJsonc(text)
  } catch {
    throw new ThemeFileError('This file is broken or isn’t JSON.')
  }
  if (!isData(data)) throw new ThemeFileError(NO_THEME)
  const name = themeName(own(data, 'name'), fileName)
  const read =
    own(data, 'format') === THEME_FORMAT
      ? readOwn(data)
      : own(data, 'version') === 1 && !hasEditorColors(data)
        ? readT3(data)
        : readVsCode(data)
  if (!read.light && !read.dark) throw new ThemeFileError(NO_THEME)
  const { left, ...sides } = read
  return { theme: { id: themeIdFrom(name), name, ...sides }, left }
}

const NO_THEME = 'There are no theme colours in this file.'

const count = (number: number, one: string, more: string) =>
  number === 0 ? [] : [`${number} ${number === 1 ? one : more}`]

const NOTHING: readonly unknown[] = [undefined, null, '']
const isGiven = (value: unknown): boolean => !NOTHING.includes(value)

/** Colours a file gives under a name that counts here, and that can't be read.
 *  `null` and an empty text are no colour, and no mistake. */
const unreadable = (
  entries: Iterable<[string, unknown]>,
  counts: (name: string) => boolean,
): number =>
  [...entries].filter(
    ([name, value]) => counts(name) && isGiven(value) && !plain(value),
  ).length
const saysUnreadable = (number: number) =>
  count(number, 'colour that can’t be read', 'colours that can’t be read')

type Sides = Pick<Theme, Mode> & { left: string[] }

/** The colours of one side that have a known name and are plain colours. */
function side(entries: Iterable<[string, unknown]>): ThemeSide | undefined {
  const colors: Partial<Record<Role, string>> = {}
  for (const [role, value] of entries) {
    const color = isRole(role) ? plain(value) : null
    if (color && isRole(role)) colors[role] = color
  }
  return Object.keys(colors).length > 0 ? { colors } : undefined
}

const isTone = (name: string): boolean =>
  CODE_TONE_NAMES.some((tone) => tone === name)

function withCode(
  found: ThemeSide | undefined,
  entries: Iterable<[string, unknown]>,
): ThemeSide | undefined {
  if (!found) return undefined
  const code: Partial<Record<CodeTone, string>> = {}
  for (const [tone, value] of entries) {
    const color = plain(value)
    const known = CODE_TONE_NAMES.find((name) => name === tone)
    if (known && color) code[known] = color
  }
  return Object.keys(code).length > 0 ? { ...found, code } : found
}

const entriesOf = (value: unknown): [string, unknown][] =>
  isData(value) ? Object.entries(value) : []

/* ── iii's own ─────────────────────────────────────────────────────────── */

/** The format is written down in `ade/docs/iii-theme.md`. */
function readOwn(data: Data): Sides {
  if (own(data, 'version') !== THEME_VERSION) {
    throw new ThemeFileError(
      'This theme file has a version this iii can’t read.',
    )
  }
  let unknown = 0
  let broken = 0
  const lost: string[] = []
  const one = (mode: Mode) => {
    const value = own(data, mode)
    if (!isData(value)) return undefined
    const colors = entriesOf(own(value, 'colors'))
    const code = entriesOf(own(value, 'code'))
    for (const [entries, known] of [
      [colors, isRole],
      [code, isTone],
    ] as const) {
      unknown += entries.filter(
        ([name, value]) => isGiven(value) && !known(name),
      ).length
      broken += unreadable(entries, known)
    }
    const found = side(colors)
    // Code needs a page to lie on.
    if (!found && code.some(([name, value]) => isTone(name) && plain(value))) {
      lost.push(
        `its code colours for ${mode} (it has no other ${mode} colours)`,
      )
    }
    return withCode(found, code)
  }
  const [light, dark] = [one('light'), one('dark')]
  const left = [
    ...lost,
    ...count(unknown, 'name iii doesn’t know', 'names iii doesn’t know'),
    ...saysUnreadable(broken),
  ]
  return { light, dark, left }
}

export function writeThemeFile({ name, light, dark }: Theme): string {
  return `${JSON.stringify({ format: THEME_FORMAT, version: THEME_VERSION, name, light, dark }, null, 2)}\n`
}

/* ── T3 Code's ─────────────────────────────────────────────────────────── */

const FROM_T3: Record<string, readonly Role[]> = {
  canvas: ['background'],
  text: ['foreground', 'card-foreground', 'popover-foreground'],
  surfaceRaised: ['card'],
  surfaceOverlay: ['popover'],
  textMuted: ['muted-foreground'],
  placeholder: ['ink-ghost'],
  border: ['border'],
  input: ['input'],
  focus: ['ring'],
  accent: ['primary', 'sidebar-primary'],
  accentForeground: ['primary-foreground', 'sidebar-primary-foreground'],
  secondary: ['secondary'],
  secondaryForeground: ['secondary-foreground'],
  muted: ['muted'],
  accentSurface: ['accent'],
  accentSurfaceForeground: ['accent-foreground'],
  error: ['destructive'],
  warning: ['warning'],
  sidebar: ['sidebar'],
  sidebarForeground: ['sidebar-foreground', 'sidebar-accent-foreground'],
  sidebarRowHover: ['sidebar-accent'],
  sidebarBorder: ['sidebar-border'],
}

/** T3's code tokens, by the tone each stands for here. */
const T3_CODE: Record<string, CodeTone> = {
  keyword: 'keyword',
  function: 'function',
  number: 'constant',
  constant: 'constant',
  string: 'string',
  type: 'type',
  attribute: 'attribute',
}

function readT3(data: Data): Sides {
  const base = own(data, 'appearance')
  if (base !== 'light' && base !== 'dark') {
    throw new ThemeFileError('This theme doesn’t say if it is light or dark.')
  }
  const syntax = own(data, 'syntax')
  let broken = 0
  const one = (mode: Mode, colors: unknown) => {
    const seeds = mode === base ? data : {}
    const given: Data = {
      canvas: own(seeds, 'canvas'),
      accent: own(seeds, 'accent'),
      ...(isData(colors) ? colors : {}),
    }
    broken += unreadable(entriesOf(given), (name) =>
      Object.hasOwn(FROM_T3, name),
    )
    const found = side(
      Object.entries(FROM_T3).flatMap(([name, roles]) =>
        roles.map((role): [string, unknown] => [role, own(given, name)]),
      ),
    )
    const code = entriesOf(isData(syntax) ? own(syntax, mode) : undefined)
    const tones = code.flatMap(([token, style]): [string, unknown][] =>
      Object.hasOwn(T3_CODE, token) && isData(style)
        ? [[T3_CODE[token], own(style, 'color')]]
        : [],
    )
    broken += unreadable(tones, isTone)
    return withCode(found, tones)
  }
  const other: Mode = base === 'light' ? 'dark' : 'light'
  const variants = own(data, 'variants')
  const sides = {
    [base]: one(base, own(data, 'colors')),
    [other]: isData(variants) ? one(other, own(variants, other)) : undefined,
  }
  const css = own(data, 'css') ? ['its own CSS'] : []
  return { ...sides, left: [...css, ...saysUnreadable(broken)] }
}

/* ── VS Code's ─────────────────────────────────────────────────────────── */

/** For each role VS Code's names, the best first. */
const FROM_VS_CODE: Partial<Record<Role, readonly string[]>> = {
  background: ['editor.background', 'editorPane.background'],
  foreground: ['editor.foreground', 'foreground'],
  'card-foreground': ['editor.foreground', 'foreground'],
  'popover-foreground': ['menu.foreground', 'foreground', 'editor.foreground'],
  card: ['editorWidget.background'],
  popover: ['menu.background', 'quickInput.background', 'dropdown.background'],
  'muted-foreground': ['descriptionForeground'],
  'ink-ghost': ['input.placeholderForeground', 'disabledForeground'],
  primary: [
    'button.background',
    'activityBarBadge.background',
    'progressBar.background',
    'textLink.foreground',
    'focusBorder',
  ],
  'primary-foreground': ['button.foreground'],
  secondary: ['button.secondaryBackground'],
  'secondary-foreground': ['button.secondaryForeground'],
  accent: ['list.hoverBackground'],
  destructive: ['errorForeground', 'editorError.foreground'],
  warning: ['editorWarning.foreground', 'list.warningForeground'],
  success: [
    'gitDecoration.addedResourceForeground',
    'gitDecoration.untrackedResourceForeground',
  ],
  border: ['panel.border', 'editorGroup.border', 'contrastBorder'],
  input: ['input.border', 'dropdown.border'],
  ring: ['focusBorder'],
  sidebar: ['sideBar.background', 'activityBar.background'],
  'sidebar-foreground': ['sideBar.foreground', 'foreground'],
  'sidebar-accent': ['list.inactiveSelectionBackground'],
  'sidebar-border': ['sideBar.border'],
}

const VS_CODE_NAMES: ReadonlySet<string> = new Set(
  Object.values(FROM_VS_CODE).flat(),
)

const FROM_SCOPES: Record<CodeTone, readonly string[]> = {
  keyword: ['keyword.control', 'keyword', 'storage.type', 'storage'],
  function: ['entity.name.function', 'support.function'],
  constant: ['constant.numeric', 'constant.language', 'constant'],
  string: ['string.quoted', 'string'],
  type: ['entity.name.type', 'entity.name.class', 'support.type'],
  attribute: ['entity.other.attribute-name', 'entity.name.tag'],
}

const SCOPES = Object.values(FROM_SCOPES).flat()

const hasEditorColors = (data: Data) =>
  entriesOf(own(data, 'colors')).some(([key]) => key.includes('.')) ||
  Array.isArray(own(data, 'tokenColors'))

function readVsCode(data: Data): Sides {
  // The form from before VS Code: one list, its first entry the editor's.
  const old = own(data, 'settings')
  const rules = own(data, 'tokenColors') ?? old
  const global = Array.isArray(old)
    ? old.find((rule) => isData(rule) && !own(rule, 'scope'))
    : undefined
  const editor = isData(global) ? own(global, 'settings') : undefined
  const colors: Data = {
    ...(isData(editor) && {
      'editor.background': own(editor, 'background'),
      'editor.foreground': own(editor, 'foreground'),
    }),
    // "default" is VS Code's word for its own colour.
    ...Object.fromEntries(
      entriesOf(own(data, 'colors')).filter(([, value]) => value !== 'default'),
    ),
  }
  const found = side(
    Object.entries(FROM_VS_CODE).map(([role, names]): [string, unknown] => [
      role,
      names.map((name) => plain(own(colors, name))).find(Boolean),
    ]),
  )
  const background = parseColor(found?.colors.background)
  const include = own(data, 'include')
  if (!background) {
    if (typeof include === 'string') {
      const file = themeName(include.split(/[\\/]/).at(-1), 'another file')
      throw new ThemeFileError(
        `This theme builds on “${file}”, which holds its colours. Import that file instead.`,
      )
    }
    throw new ThemeFileError(NO_THEME)
  }
  const dark = contrast(WHITE, background) >= contrast(BLACK, background)
  const read = scopeRules(rules)
  const code = CODE_TONE_NAMES.map((tone): [string, unknown] => [
    tone,
    FROM_SCOPES[tone].map((scope) => scopeColor(read, scope)).find(Boolean),
  ])
  return {
    [dark ? 'dark' : 'light']: withCode(found, code),
    left: [
      ...(typeof include === 'string' ? ['the file it builds on'] : []),
      ...saysUnreadable(
        unreadable(entriesOf(colors), (name) => VS_CODE_NAMES.has(name)) +
          read.filter(({ color }) => !color).length,
      ),
    ],
  }
}

interface ScopeRule {
  selectors: string[]
  /** `null` is one that can't be read. */
  color: string | null
}

/** The rules that give one of our scopes a colour, each read once. */
function scopeRules(rules: unknown): ScopeRule[] {
  if (!Array.isArray(rules)) return []
  return rules.flatMap((rule): ScopeRule[] => {
    const settings = isData(rule) ? own(rule, 'settings') : undefined
    if (!isData(rule) || !isData(settings)) return []
    const scope = own(rule, 'scope')
    const given: unknown = typeof scope === 'string' ? scope.split(',') : scope
    if (!Array.isArray(given)) return []
    const selectors = given
      .filter((one): one is string => typeof one === 'string')
      .map((one) => one.trim())
      .filter((one) =>
        SCOPES.some((ours) => ours === one || ours.startsWith(`${one}.`)),
      )
    const value = own(settings, 'foreground')
    return selectors.length > 0 && isGiven(value)
      ? [{ selectors, color: plain(value) }]
      : []
  })
}

/** TextMate's rule: the longest matching selector wins, then the later one. */
function scopeColor(rules: ScopeRule[], scope: string): string | null {
  let best: { length: number; color: string } | null = null
  for (const { selectors, color } of rules) {
    if (!color) continue
    for (const selector of selectors) {
      if (scope !== selector && !scope.startsWith(`${selector}.`)) continue
      if (best && selector.length < best.length) continue
      best = { length: selector.length, color }
    }
  }
  return best?.color ?? null
}
