/** The wall's layout against the answers the iii apps are tested with (tools/storage-wall/layout.json). */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { covers, frames, inside, type Piece, wall } from '../src/layout'

interface Vectors {
  wall: { size: string; files: number; pieces: Piece[]; frames: Piece[] }[]
  covers: { size: string; buckets: number; pieces: Piece[] }[]
  /** `cover`: its width and its height. */
  inside: { size: string; cover: [number, number]; files: number; pieces: Piece[] }[]
}
const vectors = JSON.parse(readFileSync(join(import.meta.dirname, 'vectors/wall.json'), 'utf8')) as Vectors
const wide = (size: string) => size === 'wide'

describe('the layout', () => {
  it.each(vectors.wall)('of a $size wall of $files files', (c) => {
    expect(wall(c.files, wide(c.size))).toEqual(c.pieces)
    expect(frames(c.files, wide(c.size))).toEqual(c.frames)
  })

  it.each(vectors.covers)('of $buckets covers, $size', (c) => {
    expect(covers(c.buckets, wide(c.size))).toEqual(c.pieces)
  })

  it.each(vectors.inside)('of $files files inside a $size cover $cover', (c) => {
    expect(inside(c.files, [0, 0, ...c.cover], wide(c.size))).toEqual(c.pieces)
  })
})
