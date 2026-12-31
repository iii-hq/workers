/**
 * The faces of the people, the digits of a count, and what there is to choose in a question, as pictures. The app's own
 * faces have six quiet colours; here a person is full in the colour they have everywhere, with black letters. The
 * pictures are PNGs of a few hundred bytes, made here and once for each: nothing of them is asked of anybody.
 */
import { createSignal } from '@iii-dev/native-ui'
import { HUES, hueOf } from '../../ui/src/hue'
import type { PersonRef } from './api'
import { CAPITAL, letters } from './letters'

/** Points to a side: enough for a face of 40 on a screen of the sharpest kind. Four to a byte, and the row's filter. */
const SIDE = 96
const ROW = SIDE / 4 + 1
const BLACK = [10, 10, 10]

const big = (n: number) => [n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255]

function crc(bytes: readonly number[]): number {
  let sum = -1
  for (const byte of bytes) {
    sum ^= byte
    for (let i = 0; i < 8; i++) sum = (sum >>> 1) ^ (sum & 1 ? 0xedb88320 : 0)
  }
  return ~sum >>> 0
}

/** Rows that are like the one above are said once: these pictures have little else in them. */
function deflate(data: Uint8Array): number[] {
  // A block with the usual codes, and the last one.
  const out = [0x78, 1]
  let [held, bits] = [3, 3]
  const put = (value: number, many: number) => {
    held |= value << bits
    bits += many
    for (; bits > 7; bits -= 8) {
      out.push(held & 255)
      held >>>= 8
    }
  }
  /** A code goes out from its highest bit on. */
  const code = (value: number, many: number) => {
    for (let i = many - 1; i >= 0; i--) put((value >> i) & 1, 1)
  }
  let [a, b] = [1, 0]
  for (let at = 0; at < data.length; ) {
    let same = 0
    while (same < 258 && at >= ROW && at + same < data.length && data[at + same] === data[at + same - ROW]) same++
    if (same === 258) code(197, 8)
    else if (same > 2) {
      same = Math.min(same, 10)
      code(same - 2, 7)
    } else {
      same = 1
      const byte = data[at]
      if (byte < 144) code(48 + byte, 8)
      else code(256 + byte, 9)
    }
    // How far back: 25, the first of its code.
    if (same > 2) {
      code(9, 5)
      put(0, 3)
    }
    at += same
  }
  for (const byte of data) {
    a = (a + byte) % 65521
    b = (b + a) % 65521
  }
  code(0, 7)
  put(0, 7)
  return [...out, ...big(((b << 16) | a) >>> 0)]
}

const SIGNS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
function base64(bytes: readonly number[]): string {
  let out = ''
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0)
    for (let j = 0; j < 4; j++) out += i * 8 + j * 6 < bytes.length * 8 ? SIGNS[(n >> (18 - 6 * j)) & 63] : '='
  }
  return out
}

/** Each point is one of four colours, 0 when nothing is said of it. The fourth number of a colour is how full it is. */
function png(height: number, colours: readonly (readonly number[])[], points?: (x: number, y: number) => number) {
  const data = new Uint8Array(ROW * height)
  for (let y = 0; points && y < height; y++)
    for (let x = 0; x < SIDE; x++) data[y * ROW + 1 + (x >> 2)] |= points(x, y) << (6 - 2 * (x & 3))
  const part = (name: string, bytes: readonly number[]) => {
    const said = [...[...name].map((c) => c.charCodeAt(0)), ...bytes]
    return [...big(bytes.length), ...said, ...big(crc(said))]
  }
  return `data:image/png;base64,${base64([
    ...[137, 80, 78, 71, 13, 10, 26, 10],
    ...part('IHDR', [...big(SIDE), ...big(height), 2, 3, 0, 0, 0]),
    ...part(
      'PLTE',
      colours.flatMap((c) => c.slice(0, 3)),
    ),
    ...part(
      'tRNS',
      colours.map((c) => c[3] ?? 255),
    ),
    ...part('IDAT', deflate(data)),
    ...part('IEND', []),
  ])}`
}

/** Parts of a point's height that are looked at. */
const FINE = 4

/**
 * The words in the middle, `size` points tall as type is measured, or as wide as the picture where that is less: for
 * each point how much of it they cover, 0 to 3.
 */
function written(words: string, size: number): Uint8Array | null {
  const all = letters(words)
  if (!all) return null
  const width = all.reduce((sum, l) => sum + l.width, 0)
  const step = Math.min((size * 0.7275) / CAPITAL, SIDE / width)
  let from = (SIDE - width * step) / 2
  const foot = (SIDE + CAPITAL * step) / 2
  const cuts: number[][] = Array.from({ length: SIDE * FINE }, () => [])
  for (const { width, lines } of all) {
    for (const line of lines)
      for (let i = 0; i < line.length; i += 2) {
        const [x0, y0] = [from + line[i] * step, foot - line[i + 1] * step]
        const [x1, y1] = [from + line[(i + 2) % line.length] * step, foot - line[(i + 3) % line.length] * step]
        const [top, end] = [Math.min(y0, y1), Math.max(y0, y1)]
        for (let row = Math.ceil(top * FINE - 0.5); row < end * FINE - 0.5; row++)
          cuts[row]?.push(x0 + ((x1 - x0) * ((row + 0.5) / FINE - y0)) / (y1 - y0))
      }
    from += width * step
  }
  const cover = new Float32Array(SIDE * SIDE)
  cuts.forEach((cut, row) => {
    cut.sort((a, b) => a - b)
    const at = Math.floor(row / FINE) * SIDE
    for (let i = 0; i + 1 < cut.length; i += 2)
      for (let x = Math.floor(cut[i]); x < cut[i + 1]; x++)
        cover[at + x] += (Math.min(x + 1, cut[i + 1]) - Math.max(x, cut[i])) / FINE
  })
  return Uint8Array.from(cover, (part) => Math.round(part * 3))
}

const made = new Map<string, string | null>()
const once = (key: string, make: () => string | null): string | null => {
  const before = made.get(key)
  if (before !== undefined) return before
  const now = make()
  made.set(key, now)
  return now
}

/** The app stops a script that works for long at a time: so many faces get their letters in one go, others in the next. */
const AT_ONCE = 12
let left = AT_ONCE
const [turn, setTurn] = createSignal(0)
/** Whether there is time for one more. Who is told no is asked again. */
function mayDraw(): boolean {
  if (left === AT_ONCE)
    setTimeout(() => {
      const waits = left === 0
      left = AT_ONCE
      if (waits) setTurn((n) => n + 1)
    })
  if (left > 0) left -= 1
  else turn()
  return left > 0
}

/** Goes up when the team has its colours: what was drawn before that is drawn again. */
export const [painted, setPainted] = createSignal(0)

const parts = (colour: string) => [1, 3, 5].map((i) => Number.parseInt(colour.slice(i, i + 2), 16))
const colourOf = (name: string) => parts(HUES[hueOf(name)])
const between = (a: readonly number[], b: readonly number[], part: number) =>
  a.map((from, i) => Math.round(from + (b[i] - from) * part))

/** The first letter of the first word and of the last one, as the app takes them. */
const initials = (name: string) => {
  const words = name.trim().split(/\s+/)
  const [first, last] = [words[0], words.length > 1 ? words[words.length - 1] : ''].map((w) => [...w][0] ?? '')
  return (first + last).normalize('NFD').replace(/\p{M}/gu, '').toUpperCase()
}

/** How tall the letters are on a face of so many points. A smaller one has none. */
const TALL: Record<number, number> = { 28: 11, 32: 12, 36: 12, 40: 13, 64: 22 }

/** Somebody's face at this size, for `Avatar`. Null: the app draws its own, for a name in other letters. */
export function faceOf({ name, display_name }: PersonRef, size: number): string | null {
  painted()
  const full = colourOf(name)
  const key = `${size} ${full} ${display_name}`
  if (!TALL[size] || (!made.has(key) && !mayDraw())) return once(String(full), () => png(SIDE, [full]))
  return once(key, () => {
    const cover = written(initials(display_name), (TALL[size] / size) * SIDE)
    return (
      cover &&
      png(
        SIDE,
        [0, 1, 2, 3].map((i) => between(full, BLACK, i / 3)),
        (x, y) => cover[y * SIDE + x],
      )
    )
  })
}

/** A face of 20 without letters, or two and the second over the first: 20 wide, or 28. */
export function pairOf(first: string, second?: string): string | null {
  painted()
  const colours = [colourOf(first), colourOf(second ?? first)]
  return once(`${colours.join()} ${!!second}`, () => {
    const [step, over] = [SIDE / (second ? 28 : 20), second ? 18 : 99]
    return png(Math.round(20 * step), [[0, 0, 0, 0], ...colours], (x, y) => {
      // The one below ends where the ring of the other would begin.
      const from = (middle: number) => Math.hypot((x + 0.5) / step - middle, (y + 0.5) / step - 10)
      return from(over) < 10 ? 2 : from(10) < 10 && from(over) > 12 ? 1 : 0
    })
  })
}

const black = (words: string, size: number): string | null =>
  once(`${words} ${size}`, () => {
    const cover = written(words, size)
    return (
      cover &&
      png(
        SIDE,
        [0, 85, 170, 255].map((part) => [...BLACK, part]),
        (x, y) => cover[y * SIDE + x],
      )
    )
  })

/** The digits of a count in black, for a round of 20. */
export const digitsOf = (count: number): string | null =>
  count > 99 ? black('99+', 0.45 * SIDE) : black(String(count), 0.55 * SIDE)

/* what somebody can choose: a colour, the number of it, and who chose it */

/** Nothing but a colour, to lay under something. In its shape, for the app rounds the corners of the whole picture. */
export const groundOf = (colour: string, width: number, height: number): string => {
  const rows = Math.round((SIDE * height) / width)
  return once(`${colour} ${rows}`, () => png(rows, [parts(colour)])) as string
}

/** The number that stands large on a choice, across all of its picture. */
export const figureOn = (words: string): string | null => black(words, SIDE)

/** How tall those who chose stand, one beside the other. */
const TALLEST = 36
const STEMS = [20, 12, 16]
/** So many of them are drawn. */
const CREW = 3
/** A small figure for each who chose, a head with two eyes on a stem: 48 wide, the last one at its end. */
export const crewOf = (many: number): string | null => {
  const some = Math.min(many, CREW)
  if (some === 0) return null
  return once(`crew ${some}`, () =>
    png(TALLEST * 2, [[0, 0, 0, 0], BLACK], (x, y) => {
      const [left, up] = [x / 2 - (48 - some * 17 + 5), TALLEST - y / 2]
      const [who, across] = [Math.floor(left / 17), left % 17]
      const over = up - STEMS[who]
      if (left < 0 || across >= 12 || !(over > 3 ? over <= 15 : over <= 0)) return 0
      const isEye = over > 7 && over <= 11 && [3, 7].some((eye) => across >= eye && across < eye + 2)
      return isEye ? 0 : 1
    }),
  )
}

/** What takes a choice away. */
export const crossOf = (): string =>
  once('cross', () =>
    png(SIDE, [[0, 0, 0, 0], BLACK], (x, y) => {
      const [a, b] = [Math.abs(x - y), Math.abs(x + y - SIDE + 1)]
      return Math.min(a, b) < 4 && Math.max(a, b) < SIDE * 0.32 ? 1 : 0
    }),
  ) as string
