/** The wall's layout against the answers the iii apps are tested with (tools/storage-wall/layout.json). */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { placesOf, unitsOf, wrongRule } from '@iii-dev/native-ui/mosaic'
import { describe, expect, it } from 'vitest'
import { covers, inside, type Piece, WALL } from '../src/layout'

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
    const rule = wide(c.size) ? WALL.wide : WALL.narrow
    expect(wrongRule(rule)).toBeNull()
    expect(placesOf(rule, c.files)).toEqual(c.pieces)
  })

  it('has rows an eighth of the page, never under 88, and about a column on a phone', () => {
    expect(unitsOf(WALL.wide, 1200, 800)).toEqual([100, 100])
    expect(unitsOf(WALL.wide, 1200, 400)).toEqual([100, 88])
    expect(unitsOf(WALL.narrow, 390, 780)[1]).toBeCloseTo(63.7)
  })

  it.each(vectors.covers)('of $buckets covers, $size', (c) => {
    expect(covers(c.buckets, wide(c.size))).toEqual(c.pieces)
  })

  it.each(vectors.inside)('of $files files inside a $size cover $cover', (c) => {
    expect(inside(c.files, [0, 0, ...c.cover], wide(c.size))).toEqual(c.pieces)
  })
})
