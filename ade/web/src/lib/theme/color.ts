/**
 * The colour maths behind themes: reading a colour, writing it one way,
 * measuring contrast and moving a colour until it reads.
 *
 * The OKLCH conversion, the gamut mapping and the search for a readable
 * lightness are T3 Code's (`packages/shared/src/themeColors.ts`, see
 * `ade/NOTICE`), without its colour library: a theme file holds hex, `rgb()`,
 * `hsl()` or `oklch()`.
 */
export interface Color {
  L: number
  C: number
  h: number
  alpha: number
}

/** Red, green and blue, 0 to 1. */
type Triple = readonly [number, number, number]

const clamp = (value: number, low: number, high: number) =>
  Math.min(high, Math.max(low, value))

const toLight = (channel: number) =>
  channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4
const fromLight = (light: number) =>
  light <= 0.0031308 ? 12.92 * light : 1.055 * light ** (1 / 2.4) - 0.055

/** OKLab, where a distance is about as large as it looks. */
function labOf([r, g, b]: Triple): Triple {
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ]
}

function fromRgb([r, g, b]: Triple, alpha: number): Color {
  const [L, x, y] = labOf([toLight(r), toLight(g), toLight(b)])
  return {
    L: clamp(L, 0, 1),
    C: Math.hypot(x, y),
    h: (Math.atan2(y, x) * 180) / Math.PI,
    alpha,
  }
}

function lightOf({ L, C, h }: Color): Triple {
  const a = C * Math.cos((h * Math.PI) / 180)
  const b = C * Math.sin((h * Math.PI) / 180)
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ]
}

/** The same colour, as strong as a screen can show it. */
export function onScreen(color: Color): Color {
  const shows = (C: number) =>
    lightOf({ ...color, C }).every((light) => light >= -1e-4 && light <= 1.0001)
  if (shows(color.C)) return color
  let low = 0
  let high = color.C
  for (let step = 0; step < 20; step += 1) {
    const middle = (low + high) / 2
    if (shows(middle)) low = middle
    else high = middle
  }
  return { ...color, C: low }
}

function parseHex(text: string): Color | null {
  const digits = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(text)?.[1]
  if (!digits) return null
  const full =
    digits.length < 6
      ? [...digits].map((digit) => digit + digit).join('')
      : digits
  const at = (index: number) =>
    Number.parseInt(full.slice(index * 2, index * 2 + 2), 16) / 255
  return fromRgb([at(0), at(1), at(2)], full.length === 8 ? at(3) : 1)
}

/** One part of a colour function; `null` for what isn't a plain number. */
function part(text: string | undefined, percentOf: number): number | null {
  const match = /^([+-]?(?:\d+\.?\d*|\.\d+))(%|deg)?$/i.exec(text ?? '')
  if (!match) return null
  const value = Number(match[1])
  return match[2] === '%' ? (value / 100) * percentOf : value
}

function hslToRgb(h: number, s: number, l: number): Triple {
  const channel = (n: number) => {
    const k = (n + (((h % 360) + 360) % 360) / 30) % 12
    return l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1))
  }
  return [channel(0), channel(8), channel(4)]
}

/** A hex, `rgb()`, `hsl()` or `oklch()` colour; `null` for anything else. */
export function parseColor(value: unknown): Color | null {
  // The longest honest colour is far shorter; a file could hold megabytes.
  if (typeof value !== 'string' || value.length > 120) return null
  const text = value.trim()
  if (text.startsWith('#')) return parseHex(text)
  const call = /^(rgb|hsl|oklch)a?\(([^()]*)\)$/i.exec(text)
  if (!call) return null
  const parts = call[2]
    .trim()
    .split(/\s*[,/]\s*|\s+/)
    .filter(Boolean)
  if (parts.length < 3 || parts.length > 4) return null
  const kind = call[1].toLowerCase()
  const full =
    kind === 'rgb'
      ? [255, 255, 255]
      : kind === 'hsl'
        ? [360, 100, 100]
        : [1, 0.4, 360]
  const [x, y, z] = full.map((percentOf, index) =>
    part(parts[index], percentOf),
  )
  const given = parts.length === 4 ? part(parts[3], 1) : 1
  if (x === null || y === null || z === null || given === null) return null
  const alpha = clamp(given, 0, 1)
  const share = (channel: number, of: number) => clamp(channel / of, 0, 1)
  if (kind === 'oklch') {
    return { L: clamp(x, 0, 1), C: clamp(y, 0, 0.5), h: z, alpha }
  }
  if (kind === 'hsl') {
    return fromRgb(hslToRgb(x, share(y, 100), share(z, 100)), alpha)
  }
  return fromRgb([share(x, 255), share(y, 255), share(z, 255)], alpha)
}

const short = (value: number, digits: number) =>
  String(Number(value.toFixed(digits)))

/** The one way a colour is written in a theme and on the page. */
export function formatColor(color: Color): string {
  const { L, C, h, alpha } = onScreen(color)
  const hue = C < 0.00005 ? 0 : ((h % 360) + 360) % 360
  const body = `${short(L, 4)} ${short(C, 4)} ${short(hue, 2)}`
  return alpha < 1 ? `oklch(${body} / ${short(alpha, 3)})` : `oklch(${body})`
}

/** What `formatColor` writes, and nothing else: safe to put on the page. */
export const CANONICAL_COLOR =
  /^oklch\([01](?:\.\d{1,4})? 0(?:\.\d{1,4})? \d{1,3}(?:\.\d{1,2})?(?: \/ [01](?:\.\d{1,3})?)?\)$/

/** A colour out of a file or from a server, the way `formatColor` writes it;
 *  `null` if it is none. */
export function plainColor(value: unknown): string | null {
  // Written once more, its last digit could be another one.
  if (typeof value === 'string' && CANONICAL_COLOR.test(value)) return value
  const color = parseColor(value)
  return color && formatColor(color)
}

/** A see-through colour as it looks on `below`. */
export function flatten(color: Color, below: Color): Color {
  if (color.alpha >= 1) return color
  const seen = (one: Color) =>
    lightOf(onScreen(one)).map((light) => fromLight(clamp(light, 0, 1)))
  const under = seen(below)
  const [r, g, b] = seen(color).map(
    (channel, index) =>
      channel * color.alpha + under[index] * (1 - color.alpha),
  )
  return fromRgb([r, g, b], 1)
}

function luminance(color: Color): number {
  const [r, g, b] = lightOf(onScreen(color)).map((light) => clamp(light, 0, 1))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** `share` of `other` mixed into `color`, as `color-mix(in oklab, …)` does. */
export function mix(color: Color, other: Color, share: number): Color {
  const at = ({ C, h }: Color) => [
    C * Math.cos((h * Math.PI) / 180),
    C * Math.sin((h * Math.PI) / 180),
  ]
  const [x, y] = at(color).map(
    (value, index) => value * (1 - share) + at(other)[index] * share,
  )
  return {
    L: color.L * (1 - share) + other.L * share,
    C: Math.hypot(x, y),
    h: (Math.atan2(y, x) * 180) / Math.PI,
    alpha: 1,
  }
}

/** WCAG contrast of `color` on `surface`, 1 to 21. */
export function contrast(color: Color, surface: Color): number {
  const a = luminance(flatten(color, surface))
  const b = luminance(surface)
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
}

/**
 * `color` made lighter (in a dark theme) or darker (in a light one) until it
 * has `least` contrast on every surface. Its hue stays. A colour that already
 * reads comes back as it is. All of them solid.
 */
export function readableOn(
  color: Color,
  surfaces: readonly Color[],
  least: number,
  mode: 'light' | 'dark',
): Color {
  // `color` is solid here, so each surface has to be measured only once.
  const grounds = surfaces.map((surface) => luminance(surface) + 0.05)
  const reads = (candidate: Color) => {
    const own = luminance(candidate) + 0.05
    return grounds.every(
      (ground) => Math.max(own, ground) / Math.min(own, ground) >= least,
    )
  }
  if (reads(color)) return color
  const solid = { ...color, alpha: 1 }
  let near = mode === 'dark' ? 1 : 0
  let far = color.L
  for (let step = 0; step < 18; step += 1) {
    const middle = (near + far) / 2
    if (reads({ ...solid, L: middle })) near = middle
    else far = middle
  }
  // A hair further, so that it still reads once written with four digits.
  const L = clamp(near + (mode === 'dark' ? 0.0008 : -0.0008), 0, 1)
  return { ...solid, L }
}

/** What eyes without red or without green cones make of red, green and blue
 *  light (Machado, Oliveira and Fernandes, 2009). */
const COLOUR_BLIND: readonly (readonly Triple[])[] = [
  [
    [0.152286, 1.052583, -0.204868],
    [0.114503, 0.786281, 0.099216],
    [-0.003882, -0.048116, 1.051998],
  ],
  [
    [0.367322, 0.860646, -0.227968],
    [0.280085, 0.672501, 0.047413],
    [-0.01182, 0.04294, 0.968881],
  ],
]

/** `#rrggbb`, with `aa` where it is see-through, for the code editor. */
export function toHex(color: Color): string {
  const byte = (value: number) =>
    Math.round(clamp(value, 0, 1) * 255)
      .toString(16)
      .padStart(2, '0')
  const rgb = lightOf(onScreen(color)).map((light) =>
    byte(fromLight(clamp(light, 0, 1))),
  )
  return `#${rgb.join('')}${color.alpha < 1 ? byte(color.alpha) : ''}`
}

/** How far apart two colours look, in OKLab. */
export function distance(one: Color, other: Color): number {
  const [a, b] = [one, other].map((color) =>
    labOf(
      lightOf(onScreen(color)).map((light) =>
        clamp(light, 0, 1),
      ) as unknown as Triple,
    ),
  )
  return Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2])
}

/** How a colour looks to eyes without red and to eyes without green cones. */
export type Seen = readonly Triple[]

export function seenWithoutRedGreen(color: Color): Seen {
  const light = lightOf(onScreen(color)).map((one) => clamp(one, 0, 1))
  return COLOUR_BLIND.map(([red, green, blue]) => {
    const through = (row: Triple) =>
      clamp(row[0] * light[0] + row[1] * light[1] + row[2] * light[2], 0, 1)
    return labOf([through(red), through(green), through(blue)])
  })
}

/**
 * How far apart two colours are for somebody who can't tell red from green,
 * in OKLab: 0 is the same, 0.1 is told apart at a glance.
 */
export function apartAsSeen(one: Seen, other: Seen): number {
  return Math.min(
    ...one.map((a, eye) => {
      const b = other[eye]
      return Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2])
    }),
  )
}

export const apartWithoutRedGreen = (one: Color, other: Color): number =>
  apartAsSeen(seenWithoutRedGreen(one), seenWithoutRedGreen(other))
