import { expect, it } from 'vitest'
import { contrast, flatten, parseColor } from '../theme/color'
import type { Role } from '../theme/palette'
import { spotsOf, veilColor, veilOver, WRITTEN_ROLES } from './veil'

// iii's own look with more contrast, as `index.css` has it.
const LIGHT: Partial<Record<Role, string>> = {
  background: 'oklch(1 0 0)',
  foreground: 'oklch(0 0 0)',
  'muted-foreground': 'oklch(0.37 0 0)',
  'accent-ink': 'oklch(0.42 0.2 264.376)',
  destructive: 'oklch(0.34 0.14 27.518)',
  'destructive-ink': 'oklch(0.34 0.14 27.518)',
  warning: 'oklch(0.48 0.12 58.318)',
  success: 'oklch(0.48 0.14 149.214)',
}
const DARK: Partial<Record<Role, string>> = {
  background: 'oklch(0.145 0 0)',
  foreground: 'oklch(1 0 0)',
  'muted-foreground': 'oklch(0.87 0 0)',
  'accent-ink': 'oklch(0.707 0.165 254.624)',
  destructive: 'oklch(0.72 0.18 22.216)',
  'destructive-ink': 'oklch(0.72 0.18 22.216)',
  warning: 'oklch(0.769 0.188 70.08)',
  success: 'oklch(0.86 0.19 149.579)',
}
const color = (text: string | undefined) => {
  const parsed = parseColor(text)
  if (!parsed) throw new Error(`no colour: ${text}`)
  return parsed
}

type Rgb = [number, number, number]
const greys = (from: number, to: number): Rgb[] =>
  Array.from({ length: to - from + 1 }, (_, at) => {
    const grey = from + at
    return [grey, grey, grey]
  })
const random = (count: number): Rgb[] => {
  // The same colours each time.
  let seed = 7
  const next = () => {
    seed = (seed * 16807) % 2147483647
    return seed % 256
  }
  return Array.from({ length: count }, () => [next(), next(), next()])
}

/** Every colour that is in the picture, not only the ones that are looked at. */
const PICTURES: Record<string, Rgb[]> = {
  'black and white': [
    [0, 0, 0],
    [255, 255, 255],
  ],
  'a neon sign at night': [...greys(5, 75), [255, 0, 0]],
  'a magenta one': [...greys(5, 95), [255, 0, 255]],
  'all one grey': [[119, 119, 119]],
  'every kind of colour': random(3000),
}
const hex = (rgb: Rgb) =>
  `#${rgb.map((part) => part.toString(16).padStart(2, '0')).join('')}`
const pixels = (colors: Rgb[]) => colors.flatMap((rgb) => [...rgb, 255])

for (const [mode, colors] of Object.entries({ light: LIGHT, dark: DARK })) {
  for (const [name, picture] of Object.entries(PICTURES)) {
    it(`everything written reads over a picture: ${name}, ${mode}`, () => {
      const needed = veilOver(spotsOf(pixels(picture)), colors)
      expect(needed).not.toBeNull()
      // At full strength, as it is put on the page.
      const veil = color(
        veilColor(colors.background ?? '', needed ?? 1, 100) ?? '',
      )
      // An eighth of the picture is left to see: the green of added lines, on
      // white, asks for the most.
      expect(veil.alpha).toBeLessThan(0.875)
      let worst = 99
      for (const spot of picture) {
        const ground = flatten(veil, color(hex(spot)))
        for (const role of WRITTEN_ROLES) {
          worst = Math.min(worst, contrast(color(colors[role]), ground))
        }
      }
      expect(worst).toBeGreaterThanOrEqual(4.48)
    })
  }
}

it('each step of the strength shows less of the picture, down to none', () => {
  const at = (strength: number) =>
    color(veilColor('oklch(1 0 0)', 0.7, strength) ?? '').alpha
  expect(at(100)).toBeCloseTo(0.7)
  expect(at(50)).toBeCloseTo(0.85)
  expect(at(10)).toBeCloseTo(0.97)
  expect(at(0)).toBe(1)
})

it('shows no picture where a colour or the picture says nothing', () => {
  expect(veilOver([], LIGHT)).toBeNull()
  expect(veilOver(['#000000'], { ...LIGHT, warning: '' })).toBeNull()
  expect(veilOver(['#000000', 'x'], LIGHT)).toBeNull()
  expect(veilColor('var(--x)', 0.5, 100)).toBeNull()
})

it('keeps few colours of a picture, the outermost ones', () => {
  const ramp = spotsOf(pixels(greys(0, 255)))
  expect(ramp.sort()).toEqual(['#000000', '#ffffff'])
  expect(spotsOf(pixels(random(20_000))).length).toBeLessThan(100)
})
