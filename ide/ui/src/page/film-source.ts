/* Where a film says that its sound and pictures are. QuickTime and MP4 files are
   boxes, each with its size, its type and what is in it. A film can hold only
   the address of another one, and WebKit asks for that without a word; the
   tracks of one can have their data at another address too. */

/** The boxes that can hold such an address somewhere inside. */
const HOLDERS = new Set(['moov', 'trak', 'mdia', 'minf', 'dinf', 'udta', 'meta'])
/** Boxes in each other: no film has more than seven of these. */
const MOST_LEVELS = 10
/** More boxes than any film of the size that is shown here has. */
const MOST_BOXES = 100_000

const BROKEN = 'Its header is broken, so it is not known what it would load.'
const TOO_MANY = 'It has too many parts to look through.'

type Visit = (type: string, start: number, end: number) => string | null

/** Why a film is not shown, or null for one that holds what it plays. A header
    that is broken is refused: a player may go on behind the place where this
    stops, and find an address there. */
export function dataElsewhere(film: DataView): string | null {
  let boxes = 0
  const typeAt = (at: number) => String.fromCharCode(film.getUint8(at), film.getUint8(at + 1), film.getUint8(at + 2), film.getUint8(at + 3))

  /** Calls `visit` with each box until one gives a reason. Only the file itself
      may be cut off, or have a last box without a size. */
  const walk = (from: number, to: number, inside: boolean, visit: Visit): string | null => {
    for (let at = from; at + 8 <= to; ) {
      if (++boxes > MOST_BOXES) return TOO_MANY
      let start = at + 8
      let size = film.getUint32(at)
      if (size === 0 && !inside) size = to - at
      else if (size === 1) {
        if (at + 16 > to) return inside ? BROKEN : null
        size = film.getUint32(at + 8) * 2 ** 32 + film.getUint32(at + 12)
        start = at + 16
      }
      if (at + size < start || (inside && at + size > to)) return BROKEN
      const found = visit(typeAt(at + 4), start, Math.min(to, at + size))
      if (found !== null) return found
      at += size
    }
    return null
  }

  const place: Visit = (_, start, end) =>
    // Its lowest bit says that the data is in this file. Without that and
    // without an address it names nothing.
    end - start > 4 && (film.getUint8(start + 3) & 1) === 0 ? 'Its sound or pictures are in another place, which is not loaded here.' : null

  const look = (level: number): Visit => (type, start, end) => {
    if (type === 'rmra') return 'It holds no film, only the address of another one, which is not loaded here.'
    if (type === 'cmov') return 'Its header is packed in an old way of QuickTime, so it is not known what it would load.'
    if (type === 'dref') return walk(start + 8, end, true, place)
    if (!HOLDERS.has(type)) return null
    if (level === MOST_LEVELS) return TOO_MANY
    if (type === 'meta' && end - start >= 8) {
      // MP4 has four bytes, all zero, before what is in it. QuickTime has not:
      // there `hdlr` comes first.
      if (film.getUint32(start) === 0) start += 4
      else if (typeAt(start + 4) !== 'hdlr') return BROKEN
    }
    return walk(start, end, true, look(level + 1))
  }
  return walk(0, film.byteLength, false, look(1))
}
