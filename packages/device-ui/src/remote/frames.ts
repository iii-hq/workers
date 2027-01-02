/**
 * Simlock's picture stream, cut into frames: a length (4 bytes, big-endian,
 * counting the tag), a tag, and what belongs to it. The worker has checked the
 * bytes already (src/frames.rs), so this only reads them.
 */

const KINDS = {
  1: 'description',
  2: 'key',
  3: 'delta',
  4: 'seed',
  5: 'meta',
  7: 'ended',
} as const

export type Kind = (typeof KINDS)[keyof typeof KINDS]

export interface Frame {
  kind: Kind
  payload: Uint8Array<ArrayBuffer>
}

const HEAD = 5

export function createSplitter() {
  let held = new Uint8Array(0)
  return (piece: Uint8Array): Frame[] => {
    const joined = new Uint8Array(held.length + piece.length)
    joined.set(held)
    joined.set(piece, held.length)
    const view = new DataView(joined.buffer)
    const frames: Frame[] = []
    let at = 0
    while (joined.length - at >= HEAD) {
      const end = at + 4 + view.getUint32(at)
      if (end > joined.length) break
      const kind = KINDS[joined[at + 4] as keyof typeof KINDS]
      if (kind) frames.push({ kind, payload: joined.slice(at + HEAD, end) })
      at = end
    }
    held = joined.slice(at)
    return frames
  }
}

/** The codec WebCodecs asks for, from H.264's parameter sets. */
export function codecOf(description: Uint8Array): string {
  const hex = [1, 2, 3].map((i) => (description[i] ?? 0).toString(16).padStart(2, '0'))
  return `avc1.${hex.join('')}`
}
