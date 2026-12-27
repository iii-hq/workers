import {
  type Color,
  contrast,
  flatten,
  formatColor,
  parseColor,
} from '../theme/color'
import { BLACK, type Role } from '../theme/palette'

/** What is written straight on the chat's page. Red and green are words too:
 *  the lines a reply took out of a file and added. */
export const WRITTEN_ROLES = [
  'foreground',
  'muted-foreground',
  'accent-ink',
  'destructive',
  'destructive-ink',
  'warning',
  'success',
] as const satisfies readonly Role[]

/** How well words have to read. */
const READS = 4.5

/** How light a colour is, as contrast counts it. */
const light = (color: Color) => contrast(color, BLACK)

/**
 * How thick the page's own colour has to lie over a picture, 0 to 1, so that
 * everything written on it reads over every one of the picture's `spots`.
 * `null` if a colour can't be read: then there is no picture either.
 */
export function veilOver(
  spots: readonly string[],
  colors: Partial<Record<Role, string>>,
): number | null {
  const page = parseColor(colors.background)
  const below = spots.map(parseColor).filter((spot) => spot !== null)
  if (!page || below.length === 0 || below.length < spots.length) return null
  const inks: { ink: number; least: number; darker: boolean }[] = []
  for (const role of WRITTEN_ROLES) {
    const color = parseColor(colors[role])
    if (!color) return null
    const ink = light(color)
    const bare = contrast(color, page)
    inks.push({
      ink,
      darker: ink < light(page),
      // Never asks for more than the bare page gives.
      least: Math.min(READS, bare),
    })
  }
  const reads = (veil: number) =>
    below.every((spot) => {
      const ground = light(flatten({ ...page, alpha: veil }, spot))
      // Dark words need a ground lighter than they are, as on the page: one
      // that is dark enough the other way round would fail halfway between.
      return inks.every(({ ink, least, darker }) =>
        darker ? ground / ink >= least : ink / ground >= least,
      )
    })
  if (reads(0)) return 0
  // The page's colour alone always does; look for the least that still does.
  let enough = 1
  let tooThin = 0
  for (let step = 0; step < 10; step += 1) {
    const middle = (enough + tooThin) / 2
    if (reads(middle)) enough = middle
    else tooThin = middle
  }
  return enough
}

type Rgb = readonly [number, number, number]
const MOST_SPOTS = 48

/** Those no other one beats in red, green and blue at once. */
function outermost(
  colors: Iterable<Rgb>,
  beats: (a: number, b: number) => boolean,
) {
  const kept: Rgb[] = []
  const sum = (color: Rgb) => color[0] + color[1] + color[2]
  // The strongest first: what comes later can't beat what is kept.
  const sorted = [...colors].sort((a, b) => (beats(sum(a), sum(b)) ? -1 : 1))
  for (const color of sorted) {
    if (!kept.some((one) => one.every((part, at) => beats(part, color[at])))) {
      kept.push(color)
    }
  }
  if (kept.length <= MOST_SPOTS) return kept
  // Too many to look at each time: one that beats them all is on the safe side.
  const strongest = (at: 0 | 1 | 2) =>
    kept.reduce(
      (part, one) => (beats(part, one[at]) ? part : one[at]),
      kept[0][at],
    )
  return [[strongest(0), strongest(1), strongest(2)] as const]
}

/**
 * The colours of a small copy of the picture that matter. A ground gets
 * lighter with each of red, green and blue, so what reads on the outermost
 * ones reads on every colour between them. `pixels` is red, green, blue,
 * alpha, one byte each; steps of 8 are rounded to the unfavourable side.
 */
export function spotsOf(pixels: ArrayLike<number>): string[] {
  const lights = new Map<number, Rgb>()
  const darks = new Map<number, Rgb>()
  for (let at = 0; at + 3 < pixels.length; at += 4) {
    const [r, g, b] = [pixels[at], pixels[at + 1], pixels[at + 2]]
    const key = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3)
    if (darks.has(key)) continue
    darks.set(key, [r & ~7, g & ~7, b & ~7])
    lights.set(key, [r | 7, g | 7, b | 7])
  }
  const spots = [
    ...outermost(darks.values(), (a, b) => a <= b),
    ...outermost(lights.values(), (a, b) => a >= b),
  ]
  const hex = (color: Rgb) =>
    `#${color.map((part) => part.toString(16).padStart(2, '0')).join('')}`
  return [...new Set(spots.map(hex))]
}

/** The veil as a colour. At full strength it is as thin as text allows, and
 *  every step below shows less of the picture. */
export function veilColor(
  background: string,
  needed: number,
  strength: number,
): string | null {
  const page = parseColor(background)
  if (!page) return null
  const alpha = 1 - ((1 - needed) * strength) / 100
  // Rounded up: the last digit must not make it thinner.
  return formatColor({ ...page, alpha: Math.ceil(alpha * 1000) / 1000 })
}
