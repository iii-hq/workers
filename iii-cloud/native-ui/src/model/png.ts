/**
 * Small pictures of one color made here, as the data URI an Image takes: the
 * catalogue rounds everything it fills, and a square needs a picture of it.
 * One bit for each pixel (the color, or nothing), not compressed: a version
 * as tall as a finger is about 500 bytes.
 */

/** A box, in dp: filled, or only its edge. */
export interface Rect {
  x: number
  y: number
  w: number
  h: number
  /** How thick its edge is; none: it is filled. */
  edge?: number
}

/** Pixels for each dp: enough for a phone's screen. */
const SCALE = 3

const CRC: number[] = Array.from({ length: 256 }, (_, n) => {
  let c = n
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
  return c >>> 0
})
const u32 = (n: number): number[] => [(n >>> 24) & 255, (n >>> 16) & 255, (n >>> 8) & 255, n & 255]
function chunk(name: string, data: readonly number[]): number[] {
  const body = [...[...name].map((c) => c.charCodeAt(0)), ...data]
  let c = 0xffffffff
  for (const b of body) c = CRC[(c ^ b) & 255] ^ (c >>> 8)
  return [...u32(data.length), ...body, ...u32((c ^ 0xffffffff) >>> 0)]
}

const LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
/** In pieces: a long text that grows letter by letter is copied at each. */
export function base64(bytes: readonly number[]): string {
  const out: string[] = []
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0)
    out.push(
      LETTERS[n >>> 18],
      LETTERS[(n >>> 12) & 63],
      i + 1 < bytes.length ? LETTERS[(n >>> 6) & 63] : '=',
      i + 2 < bytes.length ? LETTERS[n & 63] : '=',
    )
  }
  return out.join('')
}

/** The pixels from `a` to `b` of a row, eight in a byte after the first one. */
function ink(row: number[], a: number, b: number): void {
  const end = Math.min(b, (row.length - 1) * 8)
  for (let x = Math.max(0, a); x < end; ) {
    const whole = x % 8 === 0 && end - x >= 8
    row[1 + (x >> 3)] |= whole ? 255 : 128 >> (x % 8)
    x += whole ? 8 : 1
  }
}

/** `rects` in one color (`#EDEDED`; with two more letters, `#EDEDED66`, it lets through what is under it) on nothing, `w` by `h` dp. */
export function picture(w: number, h: number, rects: readonly Rect[], color: string): string {
  const px = rects.map((r) => ({
    x: Math.round(r.x * SCALE),
    y: Math.round(r.y * SCALE),
    w: Math.round(r.w * SCALE),
    h: Math.round(r.h * SCALE),
    edge: r.edge && Math.max(1, Math.round(r.edge * SCALE)),
  }))
  const [wide, tall] = [Math.max(1, Math.round(w * SCALE)), Math.max(1, Math.round(h * SCALE))]
  // Rows repeat: a new one begins only where a box or its edge does.
  const breaks = new Set(px.flatMap((r) => [r.y, r.y + r.h, ...(r.edge ? [r.y + r.edge, r.y + r.h - r.edge] : [])]))
  const raw: number[] = []
  let row: number[] = []
  for (let y = 0; y < tall; y++) {
    if (y === 0 || breaks.has(y)) {
      row = new Array(1 + Math.ceil(wide / 8)).fill(0)
      for (const r of px) {
        if (y < r.y || y >= r.y + r.h) continue
        const [from, to] = [r.x, Math.min(wide, r.x + r.w)]
        if (!r.edge || y < r.y + r.edge || y >= r.y + r.h - r.edge) ink(row, from, to)
        else {
          ink(row, from, Math.min(to, from + r.edge))
          ink(row, Math.max(from, r.x + r.w - r.edge), to)
        }
      }
    }
    for (const b of row) raw.push(b)
  }
  let [a, b] = [1, 0]
  for (const n of raw) {
    a = (a + n) % 65521
    b = (b + a) % 65521
  }
  const data = [0x78, 0x01]
  for (let i = 0; i < raw.length; i += 65535) {
    const part = raw.slice(i, i + 65535)
    const n = part.length
    data.push(i + n >= raw.length ? 1 : 0, n & 255, n >>> 8, ~n & 255, (~n >>> 8) & 255, ...part)
  }
  data.push(...u32(((b << 16) | a) >>> 0))
  const [red, green, blue, over] = [1, 3, 5, 7].map((i) => Number.parseInt(color.slice(i, i + 2) || 'ff', 16))
  const rgb = [red, green, blue]
  return `data:image/png;base64,${base64([
    137,
    80,
    78,
    71,
    13,
    10,
    26,
    10,
    ...chunk('IHDR', [...u32(wide), ...u32(tall), 1, 3, 0, 0, 0]),
    ...chunk('PLTE', [...rgb, ...rgb]),
    ...chunk('tRNS', [0, over]),
    ...chunk('IDAT', data),
    ...chunk('IEND', []),
  ])}`
}
