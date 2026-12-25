import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { CODE_TONES, codeTones, themedEditor } from './code'
import { type Color, contrast, flatten, parseColor } from './color'
import { guardPalette } from './guard'
import { BUILT_IN_THEMES } from './themes'

const css = readFileSync('src/index.css', 'utf8')
const color = (value: string): Color => {
  const parsed = parseColor(value)
  if (!parsed) throw new Error(`not a colour: ${value}`)
  return parsed
}

it("starts from the stylesheet's own tones", () => {
  for (const [tone, light] of Object.entries(CODE_TONES.light)) {
    const dark = CODE_TONES.dark[tone as keyof typeof CODE_TONES.dark]
    const found = [
      ...css.matchAll(new RegExp(`--color-syntax-${tone}: (#[0-9a-f]+);`, 'g')),
    ].map((match) => match[1])
    expect(found, tone).toEqual([light, dark])
  }
})

describe.each(BUILT_IN_THEMES)('code in $name', (theme) => {
  it('reads on the page, on a card and on a changed line', () => {
    for (const mode of ['light', 'dark'] as const) {
      const { palette } = guardPalette(mode, theme[mode]?.colors ?? {})
      const card = color(palette.card)
      const changed = (role: 'success' | 'destructive') =>
        flatten({ ...color(palette[role]), alpha: 0.12 }, card)
      for (const tone of Object.values(codeTones(mode, palette))) {
        for (const ground of [
          color(palette.background),
          card,
          changed('success'),
          changed('destructive'),
        ]) {
          expect(contrast(color(tone), ground), tone).toBeGreaterThan(4.45)
        }
      }
    }
  })
})

it('gives the editor the page, readable code and only hex', () => {
  const { palette } = guardPalette(
    'dark',
    BUILT_IN_THEMES[0].dark?.colors ?? {},
  )
  const editor = themedEditor(
    {
      base: 'vs-dark',
      bg: '#101010',
      string: '#99ffe4',
      keyword: '#303030',
      selection: '#ffffff25',
      bracketMatchBorder: '#c8e1ff',
    },
    'dark',
    palette,
  )
  const page = color(palette.background)
  expect(editor.base).toBe('vs-dark')
  expect(contrast(color(editor.bg), page)).toBeLessThan(1.02)
  expect(editor.string).toBe('#99ffe4')
  expect(contrast(color(editor.keyword), page)).toBeGreaterThan(4.45)
  expect(editor.selection).toMatch(/^#[0-9a-f]{8}$/)
  // A line around a bracket, not a word: faint, whatever iii's own is.
  expect(editor.bracketMatchBorder).toMatch(/^#[0-9a-f]{6}4d$/)
})
