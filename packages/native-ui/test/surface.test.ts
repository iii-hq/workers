/** vectors/surface.json holds to the rules of catalog.json › surface, checked from outside the arithmetic that made it. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { LIMITS } from '../src/generated/catalog'
import {
  type Camera,
  freeArea,
  goTo,
  type Inset,
  MAX_UNITS,
  MAX_ZOOM,
  nearest,
  placed,
  placePage,
  type Rect,
  regionOf,
  resizeTo,
  type Size,
  type World,
  type WorldBoard,
} from '../src/surface.mjs'
import { pkg } from './helpers'

type Named = { name: string }
type InBox = Named & { set: string; box: Size; inset?: Inset; rtl?: boolean }
const vectors = JSON.parse(readFileSync(join(pkg, 'vectors/surface.json'), 'utf8')) as {
  lines: Record<string, number>
  sets: Record<string, World>
  views: (InBox & { view: Record<string, unknown> | null; from?: Camera; bar?: number; to: Camera | null })[]
  moves: (InBox & { from: Camera; move: Record<string, never>; to: Camera })[]
  changes: (InBox & { from: Camera; now: { box: Size; inset?: Inset }; to: Camera })[]
  arrives: (InBox & { from: Camera; board: string; to: Camera })[]
  plays: (InBox & { from: Camera; board: string; page?: { w: number; h?: number }; to: Camera })[]
  outlines: (Named & { set: string; selected: string | string[]; camera: Camera; at: number[] })[]
  nearest: (Named & { set: string; selected?: string | string[] } & Record<
      'left' | 'right' | 'up' | 'down',
      string | null
    >)[]
  pictures: (Named & { widths: number[]; need: number; has?: number[]; asks: number | null; draws: number | null })[]
  bars: (Named & { set: string; board: string; box: Size; inset?: Inset; camera: Camera; plate: number[] | null })[]
  pages: (Named & {
    box: Size
    page: { w: number; h?: number }
    resize?: boolean
    w: number
    h: number
    scale: number
    at: number[]
  })[]
  handles: (Named & { page: { w: number }; resize: { min: number; max: number }; end: { w: number; h?: number } })[]
}
const { sets, lines } = vectors
const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const NEAR = 1e-5
const named = <T extends Named>(list: T[], name: string): T => {
  const found = list.find((c) => c.name === name)
  if (!found) throw new Error(`no case ${name}`)
  return found
}
/** A rectangle of the world as `camera` draws it: [left, top, right, bottom]. */
const edges = ({ x, y, zoom }: Camera, r: { x: number; y: number; w?: number; h?: number }) => [
  (r.x - x) * zoom,
  (r.y - y) * zoom,
  (r.x + (r.w ?? 0) - x) * zoom,
  (r.y + (r.h ?? 0) - y) * zoom,
]
/** From where to where `camera` draws each line of titles and each label, down the box (surface.words). */
const words = (world: World, { y, zoom }: Camera): [number, number][] => {
  const titles = placed(world.boards).filter((b) => b.title || b.playable)
  const over = (from: number, line: number): [number, number] => [from - 6 - line, from - 6]
  return [
    ...titles.map((b) => over((b.y - y) * zoom, 16)),
    ...world.labels.map((l): [number, number] => {
      const at = (l.y - y) * zoom
      if (l.place === 'below') return [at + 10, at + 10 + lines[l.role ?? 'strong'] + (l.detail ? 16 : 0)]
      return over(titles.some((b) => b.y === l.y) ? at - 22 : at, lines[l.role ?? 'heading'])
    }),
  ]
}
const everything = (world: World) => [...placed(world.boards), ...world.labels.filter((l) => typeof l.x === 'number')]

/** Every camera the file ends at, with the free area it is in. */
const ends = [
  ...[...vectors.views, ...vectors.moves, ...vectors.arrives, ...vectors.plays].map((c) => ({
    ...{ name: c.name, set: c.set, camera: c.to, free: freeArea(c.box, c.inset, c.rtl) },
  })),
  ...vectors.changes.map((c) => ({
    ...{ name: c.name, set: c.set, camera: c.to, free: freeArea(c.now.box, c.now.inset) },
  })),
].flatMap(({ camera, ...c }) => (camera ? [{ ...c, camera }] : []))

describe('the limits it counts with', () => {
  it('are the catalogue’s', () => {
    expect(MAX_ZOOM).toBe(LIMITS.maxCanvasZoom)
    expect(MAX_UNITS).toBe(LIMITS.maxCanvasUnits)
    const { pages, handles } = vectors
    expect(named(pages, 'narrower than limits.minPageWidth').w).toBe(LIMITS.minPageWidth)
    expect(named(pages, 'wider than limits.maxPageWidth').w).toBe(LIMITS.maxPageWidth)
    expect(named(handles, 'no further in than limits.minPageWidth').end.w).toBe(LIMITS.minPageWidth)
    expect(placePage([400, 400], { w: 390, h: 1 }).h).toBe(LIMITS.minPageHeight)
    expect(placePage([400, 400], { w: 390, h: 1e6 }).h).toBe(LIMITS.maxPageHeight)
    // null is none, as everywhere: as tall as the room.
    expect(placePage([400, 400], { w: 390, h: null as unknown as undefined }).h).toBe(400)
    // Stops 100 apart from 300 on: the last one that counts is there, the next is not.
    const stops = Array.from({ length: LIMITS.maxPageStops + 1 }, (_, i) => ({ w: 300 + 100 * i }))
    const to = (i: number) => resizeTo({ w: stops[i].w + 10 }, 1, 0, { min: 300, max: 3000, stops }).w
    expect(to(LIMITS.maxPageStops - 1)).toBe(stops[LIMITS.maxPageStops - 1].w)
    expect(to(LIMITS.maxPageStops)).toBe(stops[LIMITS.maxPageStops].w + 10)
  })
})

describe('a camera', () => {
  it('is never past the largest zoom, and always has 48 dp of the boards, or all they take, in the free area', () => {
    expect(ends.length).toBeGreaterThanOrEqual(50)
    for (const { name, set, camera, free } of ends) {
      expect(camera.zoom, name).toBeLessThanOrEqual(LIMITS.maxCanvasZoom + NEAR)
      const all = everything(sets[set]).map((r) => edges(camera, r))
      if (!all.length) continue
      const [left, top] = [0, 1].map((i) => Math.min(...all.map((e) => e[i])))
      const [right, bottom] = [2, 3].map((i) => Math.max(...all.map((e) => e[i])))
      const across = Math.min(right, free.x + free.w) - Math.max(left, free.x)
      const down = Math.min(bottom, free.y + free.h) - Math.max(top, free.y)
      expect(across, name).toBeGreaterThanOrEqual(Math.min(48, right - left) - NEAR)
      expect(down, name).toBeGreaterThanOrEqual(Math.min(48, bottom - top) - NEAR)
    }
  })

  it('comes back where region said it was, asked for with no pad', () => {
    for (const { name, set, camera, free } of ends) {
      const [x, y, w, h] = regionOf(camera, free)
      const back = goTo({ x, y, w, h, pad: 0 }, { world: sets[set], free })
      for (const key of ['x', 'y', 'zoom'] as const) expect(back?.[key], name).toBeCloseTo(camera[key], 5)
    }
  })
})

describe('a view', () => {
  it('has what it asked for whole, inside its pad, in the middle, touching it on one axis', () => {
    let seen = 0
    for (const { name, set, box, inset, rtl, view, to } of vectors.views) {
      const { all, boards, by, pad = 24 } = (view ?? {}) as { all?: true; boards?: string[]; by?: number; pad?: number }
      if (!to || by || /no further than|no smaller|smaller than half|far from|counts? as 0/.test(name)) continue
      seen++
      const free = freeArea(box, inset, rtl)
      const parts = all
        ? everything(sets[set])
        : boards
          ? placed(sets[set].boards).filter((b) => boards.includes(b.id))
          : [view as unknown as Rect]
      const drawn = parts.map((r) => edges(to, r))
      const [left, top, right, bottom] = [0, 1, 2, 3].map((i) =>
        (i < 2 ? Math.min : Math.max)(...drawn.map((e) => e[i])),
      )
      const spare = [left - free.x, free.x + free.w - right, top - free.y, free.y + free.h - bottom]
      for (const s of spare) expect(s, name).toBeGreaterThanOrEqual(pad - NEAR)
      expect(spare[0], name).toBeCloseTo(spare[1], 5)
      // At the largest zoom it may touch nothing. Words take room over and under it, never across.
      if (to.zoom === LIMITS.maxCanvasZoom) continue
      const words = all || boards ? 50 + 56 : 0
      expect(Math.min(spare[0] - pad, spare[2] + spare[3] - 2 * pad - words), name).toBeLessThanOrEqual(NEAR)
    }
    expect(seen).toBeGreaterThanOrEqual(22)
  })

  it('has every title and label whole when it is all, as large as that allows, in the middle with its words', () => {
    let seen = 0
    for (const { name, set, box, inset, rtl, view, to } of vectors.views) {
      if (!to || !view?.all || /no further than|counts? as 0|label alone|not be placed/.test(name)) continue
      seen++
      const free = freeArea(box, inset, rtl)
      const pad = (view.pad as number) ?? 24
      const drawn = everything(sets[set]).map((r) => edges(to, r))
      const said = words(sets[set], to)
      const over = Math.min(...drawn.map((e) => e[1]), ...said.map((w) => w[0])) - free.y
      const under = free.y + free.h - Math.max(...drawn.map((e) => e[3]), ...said.map((w) => w[1]))
      const side = Math.min(...drawn.map((e) => e[0])) - free.x
      expect(over, name).toBeCloseTo(under, 5)
      for (const spare of [over, side]) expect(spare, name).toBeGreaterThanOrEqual(pad - NEAR)
      expect(Math.min(over, side), name).toBeCloseTo(pad, 5)
    }
    expect(seen).toBeGreaterThanOrEqual(12)
  })

  it('leaves no room at an end for words that are in the middle', () => {
    // 760 less two pads of 24, for 1500 units.
    expect(named(vectors.views, 'all, with words in the middle: no room for them at the ends').to?.zoom).toBeCloseTo(
      712 / 1500,
      6,
    )
    // The line of titles takes 22 over y 20, and the label 10, 20 and 16 under y 1480: 644 for the 1460 between them.
    const inside = named(vectors.views, 'all, with words a little in from the ends: room for what they take past them')
    expect(inside.to?.zoom).toBeCloseTo((712 - 22 - 46) / 1460, 6)
  })

  it('leaves its words their room', () => {
    const above = (name: string) => {
      const c = named(vectors.views, name)
      const free = freeArea(c.box, c.inset)
      const drawn = everything(sets[c.set]).map((r) => edges(c.to as Camera, r))
      return {
        over: Math.min(...drawn.map((e) => e[1])) - free.y,
        under: free.y + free.h - Math.max(...drawn.map((e) => e[3])),
      }
    }
    // Checkout is wide: more room than asked, and 50 more over it than under (a title of 22, a heading of 28).
    const checkout = above('all of a drawing, as a computer opens it')
    expect(checkout.over - checkout.under).toBeCloseTo(50, 5)
    // A library's names are under it: 10, a strong line of 20 and a small one of 16.
    const library = above('all of a library, with names under the drawings')
    expect(library.under - library.over).toBeCloseTo(46, 5)
    // The bar of 44, 12 under its board, against the board's title of 22.
    const one = named(vectors.views, 'one board, selected, with room for the bar')
    const [, top, , bottom] = edges(one.to as Camera, sets.checkout.boards[0])
    expect([top, 760 - bottom].map(Math.round)).toEqual([24 + 22, 24 + 12 + 44])
  })

  it('goes nowhere when it asks for nothing, or for what is not there', () => {
    const waits = vectors.views.filter((c) => !c.to).map((c) => c.name)
    expect(waits).toEqual([
      'all of nothing: it waits',
      'no board that is there: it waits',
      'nothing',
      'no step: 0',
      'a part with no width',
      'something else',
    ])
  })

  it('is what the approved pictures show', () => {
    // Desktop-Canvas: "32 %", the Cart at 132, 131 of the window (the surface begins at 72, 56).
    const { to } = named(vectors.views, 'all of a drawing, as a computer opens it')
    expect(Math.round((to as Camera).zoom * 100)).toBe(32)
    const [left, top] = edges(to as Camera, sets.checkout.boards[0])
    expect(Math.abs(left + 72 - 132)).toBeLessThan(5)
    expect(Math.abs(top + 56 - 131)).toBeLessThan(5)
    // Desktop-Play: "84 %". Fold-Play: "86 %".
    const at = (name: string) => Math.round(named(vectors.pages, name).scale * 100)
    expect(at('an unfolded screen with handles, as the approved picture')).toBe(84)
    expect(at('a phone with handles, on a fold')).toBe(86)
  })
})

describe('a move', () => {
  const world = ({ x, y, zoom }: Camera, [px, py]: number[]) => [x + px / zoom, y + py / zoom]
  const free = vectors.moves.filter((c) => !/too far|nothing in the world/.test(c.name))

  it('keeps what is under the finger or the pointer there', () => {
    const middle = ([a, b]: number[][]) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]
    for (const { name, from, move, to } of free) {
      const m = move as Record<string, unknown> as {
        drag?: number[]
        wheel?: number[]
        at?: number[]
        pinch?: number[][]
        to?: number[][]
        notches?: true
        lines?: true
      }
      const dp = m.notches ? 64 : m.lines ? 64 / 3 : 1
      const [before, after] = m.drag
        ? [[0, 0], m.drag]
        : m.pinch
          ? [middle(m.pinch), middle(m.to as number[][])]
          : m.at
            ? [m.at, m.at]
            : [(m.wheel as number[]).map((d) => d * dp), [0, 0]]
      const [had, has] = [world(from, before), world(to, after)]
      for (const i of [0, 1]) expect(has[i], name).toBeCloseTo(had[i], 5)
    }
  })

  it('goes 64 dp for a notch of a mouse, whatever the system counts it in', () => {
    const { from, to } = named(vectors.moves, 'the wheel of a mouse, a notch down')
    expect((to.y - from.y) * from.zoom).toBeCloseTo(64, 5)
    expect(named(vectors.moves, 'the same, where the system counts lines').to).toEqual(to)
  })

  it('enlarges with the wheel up and shrinks with it down, a notch by 64 dp', () => {
    const at = (name: string) => named(vectors.moves, name).to.zoom / 0.6
    expect(at('Ctrl and the wheel up: larger around the pointer')).toBeCloseTo(Math.exp(0.5), 6)
    expect(at('Ctrl and the wheel down')).toBeCloseTo(Math.exp(-0.4), 6)
    for (const name of ['Ctrl and the wheel of a mouse, a notch up', 'Ctrl and a wheel that counts lines']) {
      expect(at(name)).toBeCloseTo(Math.exp(64 / 240), 6)
    }
  })
})

describe('the arrows', () => {
  const ways = ['left', 'right', 'up', 'down'] as const

  it('never go sideways: what they take is more that way than across', () => {
    const middle = (b: WorldBoard) => [b.x + b.w / 2, b.y + b.h / 2]
    for (const c of vectors.nearest) {
      const from = sets[c.set].boards.find((b) => b.id === c.selected)
      if (!from) continue
      const [x, y] = middle(from)
      for (const way of ways) {
        const along = (b: WorldBoard) => {
          const [dx, dy] = [middle(b)[0] - x, middle(b)[1] - y]
          const [a, across] =
            way === 'left' ? [-dx, dy] : way === 'right' ? [dx, dy] : way === 'up' ? [-dy, dx] : [dy, dx]
          return { fits: a > 0 && Math.abs(across) <= a, far: a + 2 * Math.abs(across) }
        }
        const fit = sets[c.set].boards.filter((b) => b !== from && along(b).fits)
        if (!fit.length) expect(c[way], `${c.name}, ${way}`).toBeNull()
        else
          expect(along(fit.find((b) => b.id === c[way]) as WorldBoard).far, `${c.name}, ${way}`).toBe(
            Math.min(...fit.map((b) => along(b).far)),
          )
      }
    }
  })

  it('reach every board of a drawing, whichever one it starts from', () => {
    const { boards } = sets.checkout
    for (const { id } of boards) {
      const seen = new Set([id])
      for (const from of seen) for (const way of ways) seen.add(nearest(boards, [from], way) ?? from)
      expect([...seen].sort(), id).toEqual(boards.map((b) => b.id).sort())
    }
  })

  it('take the first of two that are as near', () => {
    const at = (id: string, x: number, y: number) => ({ id, x, y, w: 100, h: 100 })
    const boards = [at('here', 0, 0), at('over', 300, -100), at('under', 300, 100)]
    expect(nearest(boards, ['here'], 'right')).toBe('over')
    expect(nearest([boards[0], boards[2], boards[1]], ['here'], 'right')).toBe('under')
  })
})

describe('a picture', () => {
  it('is the narrowest that is wide enough, and nothing is asked for when one that is there will do', () => {
    for (const { name, widths, need, has = [], asks, draws } of vectors.pictures) {
      const enough = widths.filter((w) => w >= need)
      const takes = enough.length ? Math.min(...enough) : Math.max(...widths, 0) || null
      const there = takes !== null && has.some((w) => w >= takes)
      expect(asks, name).toBe(there ? null : takes)
      if (has.length) expect(has, name).toContain(draws)
      else expect(draws, name).toBeNull()
    }
  })
})

describe('a board that starts to play', () => {
  const { minPageWidth, maxPageWidth } = LIMITS
  /** How large its page is drawn, and whether the board is whole in what is free. */
  const seen = ({ set, box, inset, board, page }: (typeof vectors.plays)[number], camera: Camera) => {
    const b = sets[set].boards.find((one) => one.id === board) as Rect
    const free = freeArea(box, inset)
    const [left, top, right, bottom] = edges(camera, b)
    return {
      scale: (camera.zoom * b.w) / Math.min(maxPageWidth, Math.max(minPageWidth, page?.w ?? b.w)),
      whole: left >= free.x && top >= free.y && right <= free.x + free.w && bottom <= free.y + free.h,
    }
  }

  it('is left where it is when it is whole and its page at half its size or more, and only then', () => {
    for (const c of vectors.plays) {
      const { scale, whole } = seen(c, c.from)
      expect(JSON.stringify(c.to) === JSON.stringify(c.from), c.name).toBe(whole && scale >= 0.5)
    }
  })

  it('is whole where it is gone to, its page never over its size, and as large as there is room under that', () => {
    const gone = vectors.plays.filter((c) => JSON.stringify(c.to) !== JSON.stringify(c.from))
    for (const c of gone) {
      const { scale, whole } = seen(c, c.to)
      expect(whole, c.name).toBe(true)
      expect(scale, c.name).toBeLessThanOrEqual(1 + NEAR)
      if (scale > 1 - NEAR) continue
      const { selected, bar } = c as { selected?: string; bar?: number }
      const free = freeArea(c.box, c.inset)
      const given = { world: sets[c.set], free, selected: selected ? [selected] : [], bar }
      expect(c.to.zoom, c.name).toBeCloseTo((goTo({ boards: [c.board] }, given) as Camera).zoom, 5)
    }
    expect(gone.filter((c) => seen(c, c.to).scale > 1 - NEAR)).toHaveLength(3)
  })
})

describe('the line around what is selected', () => {
  it('is 3 dp outside one board, and 7 dp outside several and every title drawn over them', () => {
    for (const { name, set, selected, camera, at } of vectors.outlines) {
      const boards = sets[set].boards.filter((b) => [selected].flat().includes(b.id))
      const out = boards.length > 1 ? 7 : 3
      const tops = boards.map((b) => {
        const [left, top, right] = edges(camera, b)
        return out === 7 && (b.title || b.playable) && right - left >= 40 ? top - 22 : top
      })
      const all = boards.map((b) => edges(camera, b))
      const of = (i: number, pick: (...v: number[]) => number) => pick(...all.map((e) => e[i]))
      const [x, y, w, h] = at
      const wanted = [of(0, Math.min) - out, Math.min(...tops) - out, of(2, Math.max) + out, of(3, Math.max) + out]
      for (const [i, v] of [x, y, x + w, y + h].entries()) expect(v, name).toBeCloseTo(wanted[i], 5)
    }
  })
})

describe('the bar', () => {
  it('is always whole in what is free, 12 dp from its edges, and over its board only when there is nowhere else', () => {
    for (const { name, set, board, box, inset, camera, plate } of vectors.bars) {
      if (!plate) continue
      const free = freeArea(box, inset)
      const [x, y, w, h] = plate
      expect(x, name).toBeGreaterThanOrEqual(free.x + 12 - NEAR)
      expect(x + w, name).toBeLessThanOrEqual(free.x + free.w - 12 + NEAR)
      expect(y, name).toBeGreaterThanOrEqual(free.y + 12 - NEAR)
      expect(y + h, name).toBeLessThanOrEqual(free.y + free.h - 12 + NEAR)
      const [, top, , bottom] = edges(camera, sets[set].boards.find((b) => b.id === board) as Rect)
      const apart = y >= bottom + 12 - NEAR || y + h <= top - 12 + NEAR
      expect(apart, name).toBe(!/over the board/.test(name))
    }
    expect(vectors.bars.filter((b) => !b.plate)).toHaveLength(2)
  })
})

describe('a page', () => {
  it('is whole in its room, in the middle, never larger than its size, touching it on one side when it is smaller', () => {
    for (const { name, box, resize, w, h, scale, at } of vectors.pages) {
      const side = resize ? 44 : 0
      expect(scale, name).toBeLessThanOrEqual(1)
      expect(at[2], name).toBeCloseTo(w * scale, 5)
      expect(at[3], name).toBeCloseTo(h * scale, 5)
      expect(at[0], name).toBeGreaterThanOrEqual(side - NEAR)
      expect(at[1], name).toBeGreaterThanOrEqual(-NEAR)
      expect(at[0] * 2 + at[2], name).toBeCloseTo(box[0], 5)
      expect(at[1] * 2 + at[3], name).toBeCloseTo(box[1], 5)
      if (scale < 1) expect(Math.min(at[0] - side, at[1]), name).toBeCloseTo(0, 5)
    }
  })

  it('ends within its limits, in whole dp', () => {
    for (const { name, resize, end } of vectors.handles) {
      expect(end.w, name).toBeGreaterThanOrEqual(Math.max(resize.min, LIMITS.minPageWidth))
      expect(end.w, name).toBeLessThanOrEqual(resize.max)
      for (const v of Object.values(end)) expect(Number.isInteger(v), name).toBe(true)
    }
    expect(catalog.surface.resize).toContain('is within 24 of it')
  })
})
