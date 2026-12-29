/** How wide a table's words are drawn, to know that a column has room for them. */
import type { ValueOption } from '@iii-dev/native-ui'

/**
 * The advance of each letter in thousandths of an em, measured in the iii app's Inter.ttf as the app sets it: weight
 * 400, with `cv11` and `ss01`, which make its a and its digits other shapes. Without the pairs' kerning, a hair wider.
 */
// biome-ignore format: letters by the line
const INTER: Record<string, number> = {
  ' ': 281, '.': 288, ',': 288, ':': 288, '-': 460, '+': 662, '_': 456, '/': 360, '@': 966, '’': 261, '–': 500, '…': 864,
  '0': 631, '1': 407, '2': 610, '3': 620, '4': 646, '5': 593, '6': 582, '7': 566, '8': 619, '9': 582,
  a: 612, b: 612, c: 571, d: 612, e: 583, f: 370, g: 613, h: 591, i: 242, j: 242, k: 549, l: 242, m: 876, n: 591,
  o: 600, p: 612, q: 612, r: 376, s: 528, t: 327, u: 591, v: 562, w: 818, x: 546, y: 562, z: 552,
  A: 690, B: 654, C: 730, D: 722, E: 601, F: 590, G: 746, H: 743, I: 269, J: 571, K: 672, L: 565, M: 903, N: 753,
  O: 765, P: 639, Q: 765, R: 644, S: 642, T: 646, U: 744, V: 690, W: 985, X: 682, Y: 679, Z: 629,
}
const inter = (text: string, size: number): number =>
  ([...text].reduce((n, c) => {
    if (!(c in INTER)) throw new Error(`“${c}”, of “${text}”, is not measured`)
    return n + INTER[c]
  }, 0) *
    size) /
  1000
/** JetBrains Mono: each letter is 0.6 em. */
const mono = (text: string, size: number): number => [...text].length * 0.6 * size

export interface Drawn {
  id: string
  title: string
  type?: string
  width?: number
  options?: readonly ValueOption[]
  summary?: { kind: string; text?: string }
}

/** At each side of a cell. */
const PAD = 12
/** The arrow of the order after the title, in the app that gives it the most: 14, and a gap at each side. */
const ARROW = 30
/** What a column has by its type when it names no width. */
const BY_TYPE: Record<string, number> = { number: 120, time: 120, choice: 160, toggle: 88 }

/** The room the head of a column needs: its title, with the arrow or before it has it, and the words under it. */
export const headOf = (c: Drawn, arrow = true): number =>
  Math.ceil(2 * PAD + Math.max(mono(c.title, 12) + (arrow ? ARROW : 0), inter(c.summary?.text ?? '', 12)))

/** The room a cell needs. A choice has a dot before it. */
export function cellOf(c: Drawn, cell: unknown): number {
  const option = c.options?.find((o) => typeof o === 'object' && o.value === cell)
  const text = String((typeof option === 'object' ? option.label : null) ?? cell ?? '')
  return Math.ceil(2 * PAD + (c.type === 'number' ? mono(text, 14) : inter(text, 14) + (c.type === 'choice' ? 16 : 0)))
}

/** How wide each column is drawn in a table `room` wide: they grow together, or they go on past its edge. */
export function drawn(columns: readonly Drawn[], room: number): { widths: Record<string, number>; past: number } {
  const own = columns.map((c) => c.width ?? BY_TYPE[c.type ?? ''] ?? 180)
  const all = own.reduce((a, b) => a + b, 0)
  const grow = Math.max(1, room / all)
  return {
    widths: Object.fromEntries(columns.map((c, i) => [c.id, own[i] * grow])),
    past: Math.max(0, all - room),
  }
}
