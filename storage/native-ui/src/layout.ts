/**
 * Where every piece of the wall goes: the four functions of `tools/storage-wall/layout.py` in the iii app's repository,
 * tested against its answers (test/vectors/wall.json).
 *
 * A column is the page's width / 12 (wide) or / 6 (narrow, under 600). A row is max(88, page height / 8) on wide and
 * 0.98 of a column on narrow. A piece is [x, y, w, h] in those units.
 */

export type Piece = readonly [x: number, y: number, w: number, h: number]
type Open = [x: number, y: number, w: number, h: number]

const WIDE_FIRST: readonly Piece[] = [
  [0, 0, 6, 5],
  [6, 0, 3, 3],
  [9, 0, 3, 3],
  [6, 3, 2, 2],
  [8, 3, 4, 2],
  [0, 5, 3, 3],
  [3, 5, 2, 3],
  [5, 5, 3, 3],
  [8, 5, 2, 3],
  [10, 5, 2, 3],
]
/** Three rows high each, over and over. */
const WIDE_ROWS = [
  [2, 3, 2, 3, 2],
  [3, 3, 3, 3],
]
const NARROW_FIRST: readonly Piece[] = [
  [0, 0, 6, 5],
  [0, 5, 3, 3],
  [3, 5, 3, 3],
  [0, 8, 2, 3],
  [2, 8, 4, 3],
]
const NARROW_ROWS = [
  [3, 3],
  [4, 2],
  [3, 3],
  [2, 4],
]

const first = (wide: boolean) => (wide ? WIDE_FIRST : NARROW_FIRST)

/** The pieces of a wall of `n` files, newest first. The last one of a row that isn't full takes the rest of it. */
export function wall(n: number, wide: boolean): Piece[] {
  const out: Open[] = first(wide)
    .slice(0, n)
    .map((p) => [...p])
  const rows = wide ? WIDE_ROWS : NARROW_ROWS
  const across = wide ? 12 : 6
  for (let r = 0, y = wide ? 8 : 11; out.length < n; r++, y += 3) {
    let x = 0
    for (const w of rows[r % rows.length]) {
      if (out.length === n) break
      out.push([x, y, w, 3])
      x += w
    }
    const last = out[out.length - 1]
    last[2] = across - last[0]
  }
  return out
}

/** The empty frames beside the first files, while there are few: only on Latest. */
export const frames = (n: number, wide: boolean): Piece[] => first(wide).slice(n)

const WIDE_COVERS: readonly (readonly Piece[])[] = [
  [[0, 0, 12, 8]],
  [
    [0, 0, 10, 8],
    [10, 0, 2, 8],
  ],
  [
    [0, 0, 7, 8],
    [7, 0, 5, 5],
    [7, 5, 5, 3],
  ],
  [
    [0, 0, 7, 8],
    [7, 0, 5, 5],
    [7, 5, 3, 3],
    [10, 5, 2, 3],
  ],
]
const NARROW_COVERS: readonly (readonly Piece[])[] = [
  [[0, 0, 6, 5]],
  [
    [0, 0, 6, 6],
    [0, 6, 6, 2],
  ],
  [
    [0, 0, 6, 4],
    [0, 4, 6, 3],
    [0, 7, 6, 2],
  ],
]

/** The covers of `n` buckets, the one with the newest file first. The last piece is "Another bucket". */
export function covers(n: number, wide: boolean): Piece[] {
  const few = (wide ? WIDE_COVERS : NARROW_COVERS)[n]
  if (few) return [...few]
  const out: Piece[] = [...(wide ? WIDE_COVERS[2] : NARROW_COVERS[2].slice(0, 2))]
  const [across, each, high] = wide ? [12, 3, 4] : [6, 2, 3]
  let y = wide ? 8 : 7
  for (let left = n + 1 - out.length; left > 0; y += high) {
    const k = Math.min(each, left)
    const w = Math.floor(across / k)
    for (let i = 0; i < k; i++) out.push([Math.floor((i * across) / k), y, w, high])
    left -= k
  }
  return out
}

const INSIDE: readonly (readonly [a: number, b: number, pieces: readonly Piece[]])[] = [
  [1, 1, [[0, 0, 1, 1]]],
  [
    5,
    1,
    [
      [0, 0, 3, 1],
      [3, 0, 2, 1],
    ],
  ],
  [
    2,
    2,
    [
      [0, 0, 2, 1],
      [0, 1, 1, 1],
      [1, 1, 1, 1],
    ],
  ],
  [
    7,
    2,
    [
      [0, 0, 3, 2],
      [3, 0, 4, 1],
      [3, 1, 2, 1],
      [5, 1, 2, 1],
    ],
  ],
  [
    8,
    7,
    [
      [0, 0, 5, 4],
      [5, 0, 3, 4],
      [0, 4, 2, 3],
      [2, 4, 3, 3],
      [5, 4, 3, 3],
    ],
  ],
  [
    8,
    7,
    [
      [0, 0, 5, 4],
      [5, 0, 3, 2],
      [5, 2, 3, 2],
      [0, 4, 2, 3],
      [2, 4, 3, 3],
      [5, 4, 3, 3],
    ],
  ],
]

/** `part` of `of` in thousandths, a half going to the even one (as the rule's own language rounds). */
function thousandths(part: number, of: number): number {
  const x = (part * 1000) / of
  const low = Math.floor(x)
  if (x - low !== 0.5) return Math.round(x)
  return low % 2 ? low + 1 : low
}

/** The pieces inside a cover, as parts of 1000 of its width and height. A small cover shows three. */
export function inside(files: number, cover: Piece, wide: boolean): Piece[] {
  const small = cover[2] < (wide ? 5 : 6) || cover[3] < (wide ? 5 : 4)
  const k = Math.min(files, small ? 3 : 6)
  if (k < 1) return []
  const [a, b, pieces] = INSIDE[k - 1]
  return pieces.map(([x, y, w, h]) => {
    const [left, top] = [thousandths(x, a), thousandths(y, b)]
    return [left, top, thousandths(x + w, a) - left, thousandths(y + h, b) - top]
  })
}
