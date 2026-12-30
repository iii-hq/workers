/** vectors/screen.json holds to remoteScreen and media.mark of catalog.json, checked from outside the arithmetic that made it. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { placeRegion, type Size } from '../src/surface.mjs'
import { pkg } from './helpers'

type Rect = [number, number, number, number]
type Named = { name: string }
type Pictured = Named & { box: Size; picture: Size; region: unknown }

const vectors = JSON.parse(readFileSync(join(pkg, 'vectors/screen.json'), 'utf8')) as {
  drags: (Named & {
    slop: number
    hold?: number
    path: [number, ...Size[]][]
    says: [number, 'up' | 'down'][]
  })[]
  feet: (Named & { foot: unknown; height: number; is: number })[]
  rows: (Pictured & { place: { row: number; pixels: Size; at: Size } | null })[]
  inks: (Named & { pixels: string[]; colours: string[]; drawn: [number, string][] })[]
  reads: (Named & { news: number[]; reads: number[] })[]
  marks: (Pictured & { mark: unknown; part: Rect | null; line?: Rect; open?: boolean })[]
  sights: (Named & { steps: { t: number; box: Rect; within: Rect[]; near: boolean }[]; runs: [number, boolean][] })[]
}

const rgb = (hex: string) => [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16))
const mean = (colours: string[]) =>
  [0, 1, 2].map((c) => colours.reduce((sum, hex) => sum + rgb(hex)[c], 0) / colours.length)

/** The path's gestures: each finger's first place, and all that is said until the last is off. */
const gesturesOf = ({ path, says }: (typeof vectors.drags)[number]) => {
  const ends = path.flatMap(([, ...fingers], i) => (fingers.length ? [] : [i]))
  return ends.map((end, i) => {
    const points = path.slice(i ? ends[i - 1] + 1 : 0, end)
    const [from, to] = [points[0][0], path[end][0]]
    return { points, says: says.filter(([t]) => t >= from && t < to) }
  })
}

describe('screen.json: drags', () => {
  it('says a way only to a finger alone that is 16 dp from where it began or turned, and never the same twice', () => {
    let said = 0
    for (const drag of vectors.drags) {
      for (const { points, says } of gesturesOf(drag)) {
        for (const [i, [t, way]] of says.entries()) {
          said++
          const until = points.filter(([at]) => at <= t)
          expect(
            until.every(([, ...fingers]) => fingers.length === 1),
            drag.name,
          ).toBe(true)
          const now = until[until.length - 1][1]
          if (i) expect(way, drag.name).not.toBe(says[i - 1][1])
          // From where it came down, then from the farthest since the last way.
          const since = i ? until.filter(([at]) => at >= says[i - 1][0]).map(([, [, y]]) => y) : [points[0][1][1]]
          const far = way === 'up' ? Math.max(...since) : Math.min(...since)
          expect(way === 'up' ? far - now[1] : now[1] - far, drag.name).toBeGreaterThanOrEqual(16)
        }
      }
      expect(gesturesOf(drag).flatMap((g) => g.says)).toEqual(drag.says)
    }
    expect(said).toBe(27)
  })

  it('has the cases that two hosts could read two ways', () => {
    const says = (name: string) => vectors.drags.find((d) => d.name === name)?.says.map(([, way]) => way)
    expect(says('sideways first: nothing to its end')).toEqual([])
    expect(says('as far sideways as up: no scroll')).toEqual([])
    expect(says('back by less, again and again')).toEqual(['up'])
    expect(says('the next gesture says its first way again')).toEqual(['up', 'up'])
    expect(says('after a long press')).toEqual([])
    expect(says('nobody listens to a long press')).toEqual(['up'])
  })
})

describe('screen.json: the foot', () => {
  it('is never more than half of the node, nor less than nothing', () => {
    for (const { name, foot, height, is } of vectors.feet) {
      expect(is, name).toBeGreaterThanOrEqual(0)
      expect(is, name).toBeLessThanOrEqual(height / 2)
      if (typeof foot === 'number' && foot >= 0 && foot <= height / 2) expect(is, name).toBe(foot)
    }
  })

  it('goes on from the last row in view, where the page ends at its box', () => {
    for (const { name, box, picture, region, place } of vectors.rows) {
      const { scale, x, y, view } = placeRegion(box, picture, region)
      const ground = box[1] - (y + picture[1] * scale)
      expect(place === null, name).toBe(ground > 1 + 1e-6)
      if (!place) continue
      const { row, pixels, at } = place
      // The row's lower edge is where the picture ends or the box does, or less than a pixel past it.
      const under = y + (row + 1) * scale
      expect(under, name).toBeGreaterThanOrEqual(Math.min(box[1], y + picture[1] * scale) - 1e-6)
      expect(under - scale, name).toBeLessThan(box[1])
      expect(pixels[0] / picture[0], name).toBeLessThanOrEqual(view[0] + 1e-6)
      expect((pixels[1] + 1) / picture[0], name).toBeGreaterThanOrEqual(view[0] + view[2] - 1e-6)
      expect(at, name).toEqual(
        [Math.max(x, 0), Math.min(x + picture[0] * scale, box[0])].map((v) => expect.closeTo(v, 6)),
      )
    }
  })

  it('has the colours of the row, each at the middle of its part', () => {
    for (const { name, pixels, colours, drawn } of vectors.inks) {
      expect(colours, name).toHaveLength(8)
      const [was, is] = [mean(pixels), mean(colours)]
      for (const c of [0, 1, 2]) expect(Math.abs(was[c] - is[c]), name).toBeLessThanOrEqual(1)
      const seen = new Map(drawn)
      expect([seen.get(0), seen.get(0.0625)], name).toEqual([colours[0], colours[0]])
      expect([seen.get(1), seen.get(0.9375)], name).toEqual([colours[7], colours[7]])
      const half = mean([colours[3], colours[4]])
      const middle = rgb(seen.get(0.5) as string)
      for (const c of [0, 1, 2]) expect(Math.abs(middle[c] - half[c]), name).toBeLessThanOrEqual(1)
    }
  })

  it('is read four times a second at most, never without news, and once after the last', () => {
    for (const { name, news, reads } of vectors.reads) {
      expect(reads[0], name).toBe(news[0])
      reads.forEach((t, i) => {
        if (i) expect(t - reads[i - 1], name).toBeGreaterThanOrEqual(250)
        const after = i ? reads[i - 1] : Number.NEGATIVE_INFINITY
        expect(news.filter((n) => n > after && n <= t).length, name).toBeGreaterThan(0)
      })
      for (const n of news) expect(reads.find((t) => t >= n) ?? Number.NaN, name).toBeLessThanOrEqual(n + 250)
    }
  })
})

describe('screen.json: marks', () => {
  it('are of a part of the picture, 3 dp inside the line', () => {
    for (const { name, box, picture, region, part, line, open } of vectors.marks) {
      if (!part) {
        expect([line, open], name).toEqual([undefined, undefined])
        continue
      }
      const [x, y, w, h] = part
      expect(Math.min(x, y, 1 - x - w, 1 - y - h), name).toBeGreaterThanOrEqual(-1e-6)
      const { scale, x: left, y: top } = placeRegion(box, picture, region)
      const [lx, ly, lw, lh] = line as Rect
      expect([(lx + 3 - left) / (picture[0] * scale), (ly + 3 - top) / (picture[1] * scale)], name).toEqual(
        [x, y].map((v) => expect.closeTo(v, 6)),
      )
      expect([(lw - 6) / (picture[0] * scale), (lh - 6) / (picture[1] * scale)], name).toEqual(
        [w, h].map((v) => expect.closeTo(v, 6)),
      )
      expect(open, name).toBe(ly + lh - 3 > box[1] + 0.5)
    }
    expect(vectors.marks.filter(({ part }) => !part)).toHaveLength(11)
  })
})

describe('screen.json: sights', () => {
  it('run while they are within 120 dp, and 250 ms after that', () => {
    for (const { name, steps, runs } of vectors.sights) {
      for (const { box, within, near } of steps) {
        const meets = within.every(([x, y, w, h]) => {
          const over = (at: number, size: number, port: number, room: number) =>
            Math.min(at + size, port + room + 120) - Math.max(at, port - 120)
          return Math.min(over(box[0], box[2], x, w), over(box[1], box[3], y, h)) >= 0
        })
        expect(near, name).toBe(meets)
      }
      runs.forEach(([, on], i) => {
        expect(on, name).toBe(i % 2 === 0)
      })
      const nearAt = (t: number) => steps.filter((s) => s.t <= t).at(-1)?.near ?? false
      const runsAt = (t: number) => runs.filter(([at]) => at <= t).at(-1)?.[1] ?? false
      for (let t = 0; t < 4000; t += 10) {
        // Near, or near at some moment of the last 250 ms.
        const lately = nearAt(t) || steps.some((s) => s.t > t - 250 && s.t <= t && nearAt(s.t - 1))
        expect(runsAt(t), `${name}, ${t} ms`).toBe(lately)
      }
    }
  })
})
