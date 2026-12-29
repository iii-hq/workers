import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

const channel = (value: number) => {
  const part = value / 255
  return part <= 0.03928 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4
}
const light = (hex: string) =>
  0.2126 * channel(Number.parseInt(hex.slice(1, 3), 16)) +
  0.7152 * channel(Number.parseInt(hex.slice(3, 5), 16)) +
  0.0722 * channel(Number.parseInt(hex.slice(5, 7), 16))
const contrast = (a: string, b: string) => {
  const [low, high] = [light(a), light(b)].sort((x, y) => x - y)
  return (high + 0.05) / (low + 0.05)
}

/** The page, a card and the bubble, in the sheet's order: with more contrast
    in the light and in the dark, then as it comes. */
const LOOKS = [
  { grounds: ['#ffffff', '#e8e8e8'], least: 7 },
  { grounds: ['#0a0a0a', '#171717', '#262626'], least: 7 },
  { grounds: ['#ffffff', '#f5f5f5'], least: 5 },
  { grounds: ['#0a0a0a', '#171717', '#262626'], least: 4.95 },
]

it('gives a named thing a colour that reads wherever it stands', () => {
  const css = readFileSync('src/index.css', 'utf8')
  const tones = [...css.matchAll(/--color-chip-(\w+): (#[0-9a-f]{6});/g)]
  expect(tones).toHaveLength(32)
  for (const [index, [line, , tone]] of tones.entries()) {
    const { grounds, least } = LOOKS[Math.floor(index / 8)]
    for (const ground of grounds)
      expect(contrast(tone, ground), line).toBeGreaterThan(least)
  }
})

it('gives code colours that read on its block', () => {
  const css = readFileSync('src/components/ui/code-block.css', 'utf8')
  for (const [index, part] of css
    .split('[data-theme="dark"] .chat-code-block.code-theme-editor')
    .entries()) {
    const tones = [...part.matchAll(/--(?:color-)?syntax-\w+: (#\w+);/g)]
    expect(tones).toHaveLength(13)
    for (const [line, tone] of tones)
      expect(
        contrast(tone, ['#f9f9f9', '#171717'][index]),
        line,
      ).toBeGreaterThan(4.45)
  }
})
