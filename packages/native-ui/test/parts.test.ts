/** The arithmetic of `parts` (catalogue 8): what its rules promise, on the cases of vectors/parts.json and on many more. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { LIMITS } from '../src/generated/catalog'
import {
  arcAt,
  capsuleParts,
  countsOf,
  isLate,
  layoutAt,
  linesOf,
  type PartIn,
  type PartState,
  type PlacedLane,
  type PlacedRing,
  type PlacedRoad,
  type PlacedSpan,
  type PlacedTile,
  placeRing,
  placeRoad,
  placeSpan,
  placeTiles,
  placeWords,
  type SpanIn,
  STATES,
  stretch,
} from '../src/parts.mjs'
import { pkg } from './helpers'

type Named<T> = (T & { name: string })[]
const vectors: {
  stretches: Named<{ length: number; parts: PartIn[]; total?: number; least: Record<string, number>; one?: PartState }>
  rings: Named<{
    size: number
    place: Omit<PlacedRing, 'arcs'> & { outside: PlacedRing['arcs'] }
    taps?: { at: [number, number]; arc: string | null }[]
  }>
  middles: Named<{ size: number; h: number; text: number; detail: boolean }>
  roads: Named<{ w: number; from?: number; now: number; place: PlacedRoad }>
  lanes: Named<{ zone: string; spans: SpanIn[]; lines: number; at: (number | null)[] }>
  words: Named<{
    ends: [number, number]
    now?: number
    faces?: [number, number]
    label: number
    detail?: number
    place: ReturnType<typeof placeWords>
  }>
  written: Named<{ at: (number | null)[]; words: ([number, number] | null)[]; written: boolean[] }>
  tall: Named<{ lines: number; place: PlacedLane }>
  spans: Named<{ w: number; place: PlacedSpan | null }>
  tiles: Named<{ width: number; gap?: number; place: { layout: number | null; height: number; tiles: PlacedTile[] } }>
} = JSON.parse(readFileSync(join(pkg, 'vectors/parts.json'), 'utf8'))

type Over = Parameters<typeof placeWords>[1]

const LEAST = { done: 3, review: 3, doing: 3 }

describe('parts of a whole', () => {
  it('are in the order of the states, out of a total that is never less than their sum', () => {
    const back = [
      { state: 'todo', value: 1 },
      { state: 'past', value: 2 },
      { state: 'done', value: 1 },
    ]
    expect(countsOf(back, 10)).toEqual({ done: 3, review: 0, doing: 0, todo: 7, total: 10 })
    expect(countsOf(back, 2)).toMatchObject({ todo: 1, total: 4 })
    expect(countsOf(null)).toMatchObject({ total: 0 })
    expect(countsOf([{ state: 'done', value: Number.POSITIVE_INFINITY }, {}])).toMatchObject({ done: 0, total: 0 })
  })

  it('fill the stretch, none that is there shorter than its least, however many there are', () => {
    for (const length of [9, 9.5, 12, 40, 240]) {
      for (const [done, review, doing, todo] of [
        [1, 1, 1, 0],
        [1, 1, 1, 9000],
        [9000, 1, 1, 1],
        [40, 39, 1, 0],
        [0, 0, 1, 500],
        [5, 0, 0, 0],
      ]) {
        const share = stretch(length, { done, review, doing, todo, total: done + review + doing + todo }, LEAST)
        const name = `${length}: ${[done, review, doing, todo]}`
        if (share.one) throw new Error(name)
        expect(
          STATES.reduce((sum, s) => sum + share[s], 0),
          name,
        ).toBeCloseTo(length, 9)
        for (const s of ['done', 'review', 'doing'] as const) {
          if ({ done, review, doing }[s]) expect(share[s], `${name} ${s}`).toBeGreaterThanOrEqual(3 - 1e-9)
          else expect(share[s], `${name} ${s}`).toBe(0)
        }
      }
    }
  })

  it('are one colour where there is room for none of them', () => {
    expect(vectors.stretches.filter((s) => s.one).map((s) => s.one)).toEqual(['todo', 'done', 'done', 'todo'])
    expect(capsuleParts(5, [{ state: 'doing', value: 2 }, { state: 'review', value: 2 }, { value: 1 }])).toEqual([
      { state: 'review', x: 0, w: 5 },
    ])
  })
})

describe('a Ring', () => {
  it('has a hole, lines that never touch, and nothing past its box', () => {
    for (let z = 20; z <= 330; z += 0.5) {
      for (const numbers of [false, true]) {
        const ring = placeRing(z, { arcs: [{ id: 'a', n: 1 }], numbers })
        expect(ring.h, `${z}`).toBeGreaterThan(0)
        expect(ring.R - ring.w / 2 - (ring.r + ring.v / 2), `${z}`).toBeCloseTo(ring.c, 9)
        expect(ring.R + Math.max(ring.w, ring.chip) / 2, `${z}`).toBeLessThanOrEqual(ring.z / 2 + 1e-9)
      }
    }
  })

  it('shares its outside among its arcs, all the way round, and every direction is one of theirs', () => {
    for (const { name, place } of vectors.rings) {
      const arcs = place.outside
      if (!arcs?.length) continue
      const ring = placeRing(place.z, { arcs: arcs.map((a) => ({ id: a.id, value: a.to - a.from })) })
      const held = ring.arcs?.map((a) => a.holds) ?? []
      expect(held[0][0], name).toBeCloseTo(0, 6)
      expect(held.at(-1)?.[1], name).toBeCloseTo(1, 6)
      for (const [i, [from]] of held.entries()) if (i) expect(from, name).toBeCloseTo(held[i - 1][1], 9)
      for (const a of arcs)
        for (const part of a.parts) {
          expect(part.from, `${name} ${a.id}`).toBeGreaterThanOrEqual(a.from - 1e-9)
          expect(part.to, `${name} ${a.id}`).toBeLessThanOrEqual(a.to + 1e-9)
        }
    }
  })

  it('gives an arc the length of its value, of its own total when that is no number, and none to one under 0', () => {
    const parts = [{ state: 'done', value: 3 }]
    const long = (value: unknown) => {
      const [a, b] = placeRing(184, {
        arcs: [
          { id: 'a', parts, value: value as number },
          { id: 'b', parts, value: 3 },
        ],
      }).arcs as { from: number; to: number }[]
      return (a.to - a.from) / (b.to - b.from)
    }
    for (const none of [undefined, null, '6', Number.NaN, Number.POSITIVE_INFINITY])
      expect(long(none)).toBeCloseTo(1, 9)
    expect([long(6), long(0), long(-6)]).toEqual([expect.closeTo(2, 9), 0, 0])
  })

  it('draws an arc that is alone as a circle with its own parts, from the top', () => {
    const [a] = placeRing(184, { arcs: [{ id: 'a', parts: [{ state: 'review', value: 1 }], total: 4 }] }).arcs ?? []
    expect(a).toMatchObject({ from: 0, to: 1 })
    expect(a.parts).toEqual([{ state: 'review', from: 0, to: 0.25, ends: [false, false] }])
  })

  it('takes a tap by its direction, and all of it in the hole', () => {
    const ring = placeRing(184, { arcs: ['a', 'b', 'c', 'd'].map((id) => ({ id })) })
    const corner = (x: number, y: number) => arcAt(ring, x * 60, y * 60)
    expect([corner(1, -1), corner(1, 1), corner(-1, 1), corner(-1, -1)]).toEqual(['a', 'b', 'c', 'd'])
    expect(arcAt(ring, 5, 5)).toBe(null)
    expect(arcAt(placeRing(184, { arcs: [] }), 80, 0)).toBe(null)
    expect(vectors.rings.flatMap((r) => r.taps ?? []).length).toBeGreaterThan(8)
  })

  it('leaves a chip out rather than let it touch another', () => {
    const arcs = Array.from({ length: LIMITS.maxRingArcs + 3 }, (_, i) => ({
      id: `${i}`,
      n: i + 1,
      value: i < 20 ? 0 : 1,
    }))
    const { chips, chip, R, arcs: placed } = placeRing(184, { arcs, numbers: true, selected: '3' })
    expect(placed).toHaveLength(LIMITS.maxRingArcs)
    expect(chips[0].id).toBe('3')
    expect(chips.length).toBeLessThan(LIMITS.maxRingArcs)
    for (const [i, a] of chips.entries())
      for (const b of chips.slice(i + 1))
        expect(2 * R * Math.abs(Math.sin(Math.PI * (a.at - b.at)))).toBeGreaterThanOrEqual(chip + 2)
  })
})

describe('a Road', () => {
  it('never puts a mark out of itself, and goes on past the last of them', () => {
    for (const { name, w, place } of vectors.roads) {
      for (const key of ['now', 'due', 'lands'] as const) {
        const x = place[key]
        if (x === null) continue
        expect(x, `${name} ${key}`).toBeGreaterThanOrEqual(0)
        expect(x, `${name} ${key}`).toBeLessThanOrEqual(w)
      }
      expect(place.end, name).toBeGreaterThan(place.start)
      if (place.dash) expect(place.dash[0], name).toBeGreaterThanOrEqual(place.now)
    }
  })

  it('puts what is before its start at the start', () => {
    const at = (x: number) => Math.round(x * 100) / 100
    const road = placeRoad(300, { from: 100, now: 400, due: 50, lands: 60 }, 'Etc/UTC')
    expect([road.start, at(road.due as number), road.dash]).toEqual([100, 6.36, null])
    const all = placeRoad(300, { from: 900, now: 400, due: 50, lands: 60 }, 'Etc/UTC')
    expect([all.start, all.now, at(all.due as number), all.hue]).toEqual([900, 1, 6.36, 0])
  })

  it('is late by days, in its zone', () => {
    const at = (hour: number) => Date.UTC(2026, 11, 20, hour)
    expect(isLate(at(23), at(1), 'Etc/UTC')).toBe(false)
    expect(isLate(at(23), at(1), 'America/Sao_Paulo')).toBe(true)
    expect(isLate(at(23), null, 'Etc/UTC')).toBe(false)
    expect(() => isLate(at(23), at(1), 'Nowhere/Land')).not.toThrow()
  })
})

describe('the lines of a lane', () => {
  it('has its words clear of now and of the faces, and moves none that begin after them', () => {
    const clear = (name: string, ends: [number, number], over: Over, wide: { label: number; detail?: number }) => {
      const place = placeWords(ends, over, wide)
      const { now = null, faces = null } = over
      const things = [...(now === null ? [] : [[now - 1, now + 1]]), ...(faces ? [faces] : [])]
      const start = ends[0] + 12
      if (things.every(([, to]) => to <= start) && place) expect(place.x, name).toBe(start)
      if (!place) return
      const end = place.x + place.label + (place.detail ? 6 + (wide.detail ?? 0) : 0)
      for (const [from, to] of things) expect(end <= from || place.x >= to, `${name}: ${from}..${to}`).toBe(true)
      expect(place.x, name).toBeGreaterThanOrEqual(start)
      expect(end, name).toBeLessThanOrEqual(ends[1] - 12)
    }
    for (const { name, ends, now, faces, label, detail } of vectors.words)
      clear(name, ends, { now, faces }, { label, detail })
    for (let now = 90; now < 320; now += 0.5)
      for (const label of [20, 60, 140, 400])
        for (const detail of [0, 30])
          for (const faces of [null, [now + 5, now + 29], [now - 12, now + 12]] as const)
            clear(`${now} ${label} ${detail} ${faces}`, [100, 300], { now, faces }, { label, detail })
    const place = (name: string) => vectors.words.find((v) => v.name.startsWith(name))?.place
    expect(place('they begin 1 dp after now: they stay')).toEqual({ x: 112, label: 100, detail: true })
    expect(place('they begin 1 dp after now and')).toEqual({ x: 112, label: 176, detail: false })
    expect(place('they begin 8 dp after now')).toEqual({ x: 112, label: 100, detail: false })
    expect(place('they begin 3 dp after a face')).toEqual({ x: 112, label: 100, detail: false })
    expect(place('they begin under now')).toEqual({ x: 124, label: 100, detail: false })
    expect(place('they begin under a face')).toEqual({ x: 131, label: 100, detail: false })
  })

  it('has no words over one another on a line, and the first has its own', () => {
    for (const { name, at, words, written } of vectors.written) {
      const [there, lost] = [true, false].map((is) => words.flatMap((w, i) => (w && written[i] === is ? [i] : [])))
      const near = (i: number, j: number) => {
        const [a, b] = [words[i] ?? [0, 0], words[j] ?? [0, 0]]
        return at[i] === at[j] && a[0] < b[1] + 6 && b[0] < a[1] + 6
      }
      for (const i of there) for (const j of there) if (i !== j) expect(near(i, j), `${name}: ${i}, ${j}`).toBe(false)
      for (const i of lost)
        expect(
          there.some((j) => near(i, j)),
          `${name}: ${i} lost its words to one`,
        ).toBe(true)
      expect(words.flatMap((w, i) => (!w && written[i] ? [i] : []))).toEqual([])
    }
    const [pile] = vectors.written
    expect(pile.at.slice(10)).toEqual([10, 11, 11, 11])
    expect(pile.written.slice(10)).toEqual([true, true, false, false])
  })

  it('have no two spans over one another, but those that ask for their line', () => {
    for (const { name, spans, lines, at } of vectors.lanes) {
      expect(lines, name).toBeLessThanOrEqual(LIMITS.maxTimelineLines)
      if (spans.length > LIMITS.maxTimelineLines) continue
      const free = spans.filter((s, i) => at[i] !== null && s.line === undefined)
      for (const [i, a] of free.entries())
        for (const b of free.slice(i + 1)) {
          if (at[spans.indexOf(a)] !== at[spans.indexOf(b)]) continue
          expect(linesOf([a, b], 'Etc/UTC').lines, `${name}: ${a.id}, ${b.id}`).toBe(1)
        }
    }
  })

  it('take a whole number from 0 alone, and are the last one past the limit', () => {
    const at = (line: unknown) =>
      linesOf([
        { id: 'x', from: 0, to: 9 },
        { id: 'a', from: 0, to: 9, line: line as number },
      ]).at
    expect([1.5, -1, '2', null].map(at)).toEqual([1.5, -1, '2', null].map(() => [0, 1]))
    expect(at(40)).toEqual([0, LIMITS.maxTimelineLines - 1])
  })

  it('are as far apart whatever the height of the lane', () => {
    for (const { name, lines, place } of vectors.tall) {
      expect(place.middles, name).toHaveLength(lines)
      expect(place.middles[0] - place.one / 2, name).toBeCloseTo(
        place.height - (place.middles[lines - 1] + place.one / 2),
        9,
      )
    }
  })

  it('and a span out of the axis isn’t there, nor anything of it', () => {
    const strip = { from: 0, to: 100, w: 500, h: 26, now: 50 }
    expect(placeSpan({ id: 'a', from: 100, to: 120 }, strip)).toBe(null)
    expect(placeSpan({ id: 'a', from: -20, to: 0 }, strip)).toBe(null)
    expect(placeSpan({ id: 'a', from: -20, to: 20 }, strip)).toMatchObject({ box: [0, 100], cut: [true, false] })
    expect(placeSpan({ id: 'a', from: 60 }, strip)).toBe(null)
  })
})

describe('Tiles', () => {
  it('stand side by side without touching, inside the node, on the lines of their row', () => {
    for (const { name, width, gap = 12, place } of vectors.tiles) {
      for (const [i, a] of place.tiles.entries()) {
        expect(a.w, `${name} ${a.id}`).toBeGreaterThanOrEqual(0)
        // One with no width is there where the gaps alone are wider than the node.
        if (a.w) expect(a.x + a.w, `${name} ${a.id}`).toBeLessThanOrEqual(width + 1e-6)
        expect(a.y + a.h, `${name} ${a.id}`).toBeLessThanOrEqual(place.height + 1e-6)
        for (const b of place.tiles.slice(i + 1)) {
          const clear = Math.max(b.x - a.x - a.w, a.x - b.x - b.w, b.y - a.y - a.h, a.y - b.y - b.h)
          expect(clear, `${name}: ${a.id}, ${b.id}`).toBeGreaterThanOrEqual(gap - 1e-6)
        }
      }
    }
  })

  it('change layout at its width, neither before nor after', () => {
    const layouts = [{ rows: [] }, { from: 600, rows: [] }, { from: 900, rows: [] }]
    expect([0, 599.9, 600, 899, 5000].map((w) => layoutAt(layouts, w))).toEqual([0, 0, 1, 1, 2])
    expect(layoutAt([], 400)).toBe(null)
  })

  it('ask how tall each is once, at the width it gets', () => {
    const asked: [string, number][] = []
    const rows = [{ cells: [{ w: 3, tiles: ['a'] }, { tiles: ['b', 'c'] }] }]
    placeTiles(412, { ids: ['a', 'b', 'c'], layouts: [{ rows }], gap: 12 }, (id, w) => {
      asked.push([id, w])
      return 10
    })
    expect(asked).toEqual([
      ['a', 300],
      ['b', 100],
      ['c', 100],
    ])
  })
})
