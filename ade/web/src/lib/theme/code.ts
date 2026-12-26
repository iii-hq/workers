import { type Color, flatten, parseColor, readableOn, toHex } from './color'
import type { Mode, Palette, Role } from './palette'

/** iii's own tones for code (`--color-syntax-*` in `src/index.css`), for a
 *  theme that brings none: GitHub's in the light, Vesper's in the dark. */
export const CODE_TONES = {
  light: {
    keyword: '#cf222e',
    function: '#8250df',
    constant: '#0550ae',
    string: '#0a3069',
    type: '#953800',
    attribute: '#116329',
  },
  dark: {
    keyword: '#a0a0a0',
    function: '#ffc799',
    constant: '#ffc799',
    string: '#99ffe4',
    type: '#ffc799',
    attribute: '#ffc799',
  },
} as const satisfies Record<Mode, Record<string, string>>

export type CodeTone = keyof (typeof CODE_TONES)['light']
export type CodeColors = Partial<Record<CodeTone, string>>
export const CODE_TONE_NAMES = Object.keys(CODE_TONES.light) as CodeTone[]

const at = (palette: Palette, role: Role): Color => {
  const color = parseColor(palette[role])
  if (!color) throw new Error(`not a colour: ${role}`)
  return color
}

/** What code lies on: the page, a card, a block's head, and a line that was
 *  added or removed. */
function codeGrounds(palette: Palette): Color[] {
  const card = at(palette, 'card')
  const line = (role: Role) =>
    flatten({ ...at(palette, role), alpha: 0.12 }, card)
  return [
    at(palette, 'background'),
    card,
    at(palette, 'muted'),
    line('success'),
    line('destructive'),
  ]
}

/** A colour from iii's own code, made readable on the theme's grounds. */
function onTheme(palette: Palette, mode: Mode): (own: string) => Color {
  const grounds = codeGrounds(palette)
  const page = at(palette, 'background')
  return (own) => {
    const color = parseColor(own)
    if (!color) throw new Error(`not a colour: ${own}`)
    return readableOn(flatten(color, page), grounds, 4.55, mode)
  }
}

/** The theme's own tones for code, or iii's, readable on the theme's page. */
export function codeTones(
  mode: Mode,
  palette: Palette,
  code: CodeColors = {},
): Record<CodeTone, string> {
  const readable = onTheme(palette, mode)
  return Object.fromEntries(
    CODE_TONE_NAMES.map((tone) => [
      tone,
      toHex(readable(code[tone] ?? CODE_TONES[mode][tone])),
    ]),
  ) as Record<CodeTone, string>
}

/** The parts of the code editor's palette that are chrome, not code. */
const EDITOR_CHROME = {
  bg: 'background',
  fg: 'foreground',
  strong: 'foreground',
  muted: 'muted-foreground',
  comment: 'muted-foreground',
  delimiter: 'muted-foreground',
  lineNumber: 'ink-ghost',
  lineNumberActive: 'foreground',
  widget: 'popover',
  listSelected: 'secondary',
  listHover: 'accent',
  input: 'card',
  lineBorder: 'muted',
  invalid: 'destructive',
  warning: 'warning',
} as const satisfies Record<string, Role>

/** Which tone a theme's own code colour is in the editor. */
const EDITOR_TONES: Record<string, CodeTone> = {
  string: 'string',
  literal: 'constant',
  entity: 'type',
  keyword: 'keyword',
  operator: 'keyword',
  tag: 'attribute',
  attribute: 'attribute',
  cssProperty: 'attribute',
  cssValue: 'constant',
  jsonKey: 'attribute',
}

/** Lines and washes, as a share of the theme's ink. */
const EDITOR_WASHES = {
  widgetBorder: 0.14,
  selection: 0.18,
  selectionInactive: 0.09,
  bracketMatch: 0.12,
  bracketMatchBorder: 0.3,
  scrollbar: 0.2,
  scrollbarHover: 0.32,
}

/**
 * The code editor's colours in a theme: its page, ink and menus are the
 * theme's, and so are code's where it brings some; iii's tones otherwise. In hex, the only
 * form the editor takes.
 */
export function themedEditor<T extends object>(
  own: T,
  mode: Mode,
  palette: Palette,
  code: CodeColors = {},
): T {
  const readable = onTheme(palette, mode)
  const ink = at(palette, 'foreground')
  const themed: Record<string, string> = {}
  for (const [name, value] of Object.entries(own) as [string, string][]) {
    if (name in EDITOR_CHROME) {
      const role = EDITOR_CHROME[name as keyof typeof EDITOR_CHROME]
      themed[name] = toHex(at(palette, role))
    } else if (name in EDITOR_WASHES) {
      const alpha = EDITOR_WASHES[name as keyof typeof EDITOR_WASHES]
      themed[name] = toHex({ ...ink, alpha })
    } else if (/^#[0-9a-f]{6}$/i.test(value)) {
      themed[name] = toHex(readable(code[EDITOR_TONES[name]] ?? value))
    } else {
      themed[name] = value
    }
  }
  return themed as unknown as T
}
