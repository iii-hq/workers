/** What is worked out without a screen: where a canvas is looked at, the table, the shelves' pictures, the times. */
import {
  type Camera,
  drag,
  enlarge,
  goTo,
  LINES,
  type Rect,
  regionOf,
  type World as Seen,
} from '@iii-dev/native-ui/surface'
import { describe, expect, it } from 'vitest'
import { type Canvas, readDrawing, readListing } from '../src/model/api'
import { withHues } from '../src/model/hues'
import { type Group, goesOn, groupsOf, inColumns, recent, strip, thumb, tight } from '../src/model/library'
import { firstLook, restsAt } from '../src/model/look'
import { boardId, canvasOf, tableOf as drawn, FEW, planOf, softIn, type TableGiven } from '../src/model/table'
import { momentText, whenText } from '../src/model/time'
import { acme, answer, at, checkout, DAY, loans, MINUTE, NOW, repair, SAO_PAULO, type World, world } from './world'

const listing = (w: World = world()) =>
  readListing(answer(w, 'canvas::list', { limit: 200, viewer_timezone: SAO_PAULO }, NOW))
const line = (c: Canvas) => c.title
const box = { w: 1500, h: 1000 }
const given: TableGiven = { line, lit: null, picked: null, sharp: new Map() }
const tableOf = (groups: readonly Group[], size: typeof box, how: TableGiven) => drawn(planOf(groups, size, NOW), how)

describe('where a canvas is looked at first', () => {
  const boards = checkout().scene
  const phone = { w: 390, h: 550 }
  it('shows all of it when a screen can be read from there', () => {
    expect(firstLook(boards, [], { w: 1027, h: 760 }, false)).toEqual({ all: true })
    expect(firstLook(boards.slice(0, 1), [], phone, true)).toEqual({ all: true })
  })
  it('begins at the first screen when it is too large, with room before it', () => {
    const view = firstLook(boards, [], phone, true) as { x: number; y: number; w: number }
    expect(phone.w / view.w).toBeCloseTo(1 / 3)
    expect(view.x).toBeLessThan(0)
    expect(view.x + view.w).toBeGreaterThan(390)
    expect(view.y).toBeLessThan(0)
  })
  it('has what is said in the middle', () => {
    const view = firstLook(boards, boards.slice(1, 3), phone, true) as { x: number; w: number }
    expect(view.x + view.w / 2).toBe(960)
  })
  it('goes no further than the last screen', () => {
    const last = boards.filter((b) => b.id === 'wide')
    const view = firstLook(boards, last, phone, true) as { y: number; h: number }
    expect(view.y + view.h).toBeLessThan(1140 + 900 + 300)
  })
})

describe('screens seen small', () => {
  it('keeps their lines and takes the empty room between them away', () => {
    const small = tight(checkout().scene, 36)
    const place = (id: string) => small.find((b) => b.id === id)
    expect(place('addr')?.x).toBe(390 + 36)
    // The gap between two sections is one gap too, and the second line starts where the first does.
    expect((place('late')?.x ?? 0) - (place('done')?.x ?? 0)).toBe(390 + 36)
    expect(place('fold')).toMatchObject({ x: 0, y: 844 + 36 })
  })
  it('puts the lines of one with many of them in columns, so that it isn’t a thread', () => {
    const room = { w: 620, h: 340 }
    const thread = tight(repair().scene, 36)
    const seen = inColumns(thread, 36, room)
    const place = (id: string) => seen.find((b) => b.id === id)
    expect(place('repair-phone')).toMatchObject({ x: 0, y: 0 })
    expect(place('ready-phone')).toMatchObject({ x: 4 * 36 + 390 * 3 + 1440, y: 0 })
    expect(place('unsure-computer')?.y).toBe(place('with-us-computer')?.y)
    expect(new Set(seen.map((b) => `${b.x} ${b.y}`)).size).toBe(14)
    // One that is seen well as it is keeps its shape.
    const usual = tight(checkout().scene, 36)
    expect(inColumns(usual, 36, room)).toEqual(usual)
    const two = [0, 936].map((y) => ({ x: 0, y, w: 1400, h: 900 }))
    expect(inColumns(two, 36, room)).toEqual(two)
    const [w] = [Math.max(...seen.map((b) => b.x + b.w))]
    expect(w * (340 / Math.max(...seen.map((b) => b.y + b.h)))).toBeGreaterThan(500)
  })
  it('leaves screens that overlap where they are', () => {
    const [a, b] = tight(
      [
        { x: 0, y: 0, w: 100, h: 100 },
        { x: 50, y: 50, w: 100, h: 100 },
      ],
      10,
    )
    expect([a.x, a.y, b.x, b.y]).toEqual([0, 0, 50, 50])
  })
  it('puts as many as go in a shelf, the last one cut where the room ends', () => {
    const boards = listing().canvases.find((c) => c.id === 'checkout')?.boards ?? []
    const pictures = strip(boards, 158, 300, 5)
    expect(pictures.map((p) => p.w)).toEqual([73, 73, 73, 66])
    expect(strip(boards, 158, 90, 5)).toHaveLength(1)
    expect(strip([], 158, 90, 5)).toEqual([])
  })
  it('has one that is cut as sharp as a whole one: its picture is as wide as it is drawn', () => {
    const files = [320, 960, 2880].map((w) => ({ w, fn: 'canvas::file', payload: {}, key: `wide-${w}` }))
    const wide = { id: 'wide', title: 'Wide', x: 0, y: 0, w: 1440, h: 900, files }
    // 253 dp wide at that height, of which 60 are seen.
    const [cut] = strip([wide], 158, 60, 5)
    expect([cut.w, cut.region?.[2], cut.file?.w]).toEqual([60, expect.closeTo(60 / 253, 2), 960])
    const small = thumb(wide, 100, 158)
    expect([small.w, small.region?.[2], small.file?.w]).toEqual([100, expect.closeTo(100 / 253, 2), 960])
    // A tall one is as wide as its frame, and cut at its end.
    const tall = { ...wide, w: 390, h: 844, files: [{ ...files[0] }, { ...files[1], w: 780 }] }
    expect(thumb(tall, 200, 100).file?.w).toBe(780)
    expect(thumb(tall, 40, 80).file?.w).toBe(320)
  })
})

describe('the table', () => {
  const groups = (by: 'project' | 'tag' | 'when') =>
    groupsOf(listing().canvases, by, { clock: listing().clock, now: NOW, hues: new Map() })
  it('has every canvas once, however it is laid, with the same ids', () => {
    const ids = (['project', 'tag', 'when'] as const).map((by) => {
      const { places, boards } = tableOf(groups(by), box, given)
      expect(places.size).toBe(48)
      expect(new Set(boards.map((b) => b.id)).size).toBe(boards.length)
      return new Set(boards.filter((b) => canvasOf(b.id) === 'checkout').map((b) => b.id))
    })
    expect(ids[1]).toEqual(ids[0])
    expect(ids[2]).toEqual(ids[0])
  })
  it('says older under a line of older ones, and nowhere else', () => {
    const { labels, places } = tableOf(groups('project'), box, given)
    const older = labels.filter((l) => l.id.startsWith('older '))
    expect(older.map((l) => l.text)).toEqual(older.map(() => 'older'))
    expect(older.length).toBeGreaterThan(0)
    for (const { x, y } of older) {
      const beside = [...places.values()].filter((p) => p.y < y && p.y + p.h > y - 400 && p.x < x)
      const line = beside.filter((p) => x - (p.x + p.w) < 130 && p.y + p.h > y - 103 && p.y < y)
      expect(line).toEqual([])
    }
  })
  it('puts no canvas over another', () => {
    const { places } = tableOf(groups('project'), box, given)
    const all = [...places]
    for (const [i, [a, p]] of all.entries())
      for (const [b, q] of all.slice(i + 1)) {
        const over = p.x < q.x + q.w && q.x < p.x + p.w && p.y < q.y + q.h && q.y < p.y + p.h
        expect(over, `${a} over ${b}`).toBe(false)
      }
  })
  it('names the ones of the last month, and only counts the others', () => {
    const { labels, boards } = tableOf(groups('project'), box, given)
    const named = labels.filter((l) => !/^(head|older) /.test(l.id))
    // The twelve of the month, and the first of a project that has only older ones.
    expect(named).toHaveLength(13)
    expect(boards.find((b) => b.id.startsWith('wish-list/'))).not.toHaveProperty('files')
    expect(boards.find((b) => b.id === boardId('checkout', 'pay'))).toHaveProperty('files')
  })
  it('gives the canvas gone to its sharp pictures, and lights only the screens found', () => {
    const files = [320, 960].map((w) => ({ w, fn: 'canvas::file', payload: {}, key: `co-pay-${w}` }))
    const [id, lit] = [boardId('checkout', 'pay'), new Map([[boardId('gift', 'gf-1-0-0'), files]])]
    const near = tableOf(groups('project'), box, {
      ...given,
      picked: 'checkout',
      sharp: new Map([[id, files]]),
    })
    expect(near.boards.find((b) => b.id === id)?.files).toBe(files)
    expect(near.labels.some((l) => l.id === 'checkout')).toBe(false)
    // Drawn again since they were read: they are of what it was.
    const old = new Map([[id, files.map((file) => ({ ...file, key: `before-${file.w}` }))]])
    const again = tableOf(groups('project'), box, { ...given, picked: 'checkout', sharp: old })
    expect(again.boards.find((b) => b.id === id)?.files?.map((file) => file.key)).toEqual(['co-pay-320'])
    const found = tableOf(groups('project'), box, { ...given, lit })
    expect(found.boards.filter((b) => b.state !== 'planned')).toHaveLength(1)
  })
  it('stays within what a Canvas takes with 1,000 canvases', () => {
    const w = world()
    w.canvases = Array.from({ length: 1000 }, (_, i) => ({ ...w.canvases[1], id: `c${i}`, updated: at(i % 60, 9) }))
    const all = [...Array(5).keys()].flatMap(
      (page) => readListing(answer(w, 'canvas::list', { limit: 200, cursor: String(page * 200) }, NOW)).canvases,
    )
    const { boards, labels } = tableOf(groupsOf(all, 'when', { clock: null, now: NOW, hues: new Map() }), box, given)
    expect(boards.length).toBeLessThanOrEqual(1000)
    expect(labels.length).toBeLessThanOrEqual(200)
  })
  it('leaves out the oldest ones when there is no room for all, and none that is seen whole', () => {
    const w = world()
    w.canvases = Array.from({ length: 1000 }, (_, i) => ({
      ...w.canvases[0],
      id: `c${i}`,
      project: `p${i % 40}`,
      updated: at(i < 40 ? 1 : 40 + i, 9),
    }))
    const all = [0, 200, 400, 600, 800].flatMap(
      (from) => readListing(answer(w, 'canvas::list', { limit: 200, cursor: String(from) }, NOW)).canvases,
    )
    const { places } = tableOf(groupsOf(all, 'project', { clock: null, now: NOW, hues: new Map() }), box, given)
    const out = all.map((c, i) => ({ i, on: places.has(c.id) }))
    expect(out.filter((c) => c.i < 40 && !c.on)).toEqual([])
    const [last, first] = [out.findLast((c) => c.on)?.i ?? 0, out.find((c) => !c.on)?.i ?? 0]
    expect(first).toBeGreaterThan(40)
    expect(last).toBeLessThan(first)
  })
  it('has every name whole, however far it is seen', () => {
    for (const by of ['project', 'tag', 'when'] as const)
      for (const size of [
        { w: 1052, h: 600 },
        { w: 1352, h: 700 },
        { w: 1852, h: 900 },
      ]) {
        const { whole, labels } = tableOf(groups(by), size, given)
        const zoom = Math.min(size.w / whole.w, size.h / whole.h)
        for (const { id, x, text } of labels.filter((l) => !/^(head|older) /.test(l.id)))
          expect((whole.x + whole.w - x) * zoom, `${id}, by ${by}`).toBeGreaterThan(text.length * 7)
      }
  })
  it('keeps the name of a group clear of the outline around the first canvas under it', () => {
    const { labels, places } = tableOf(
      groupsOf(listing().canvases, 'project', { clock: null, now: NOW, hues: new Map() }),
      box,
      given,
    )
    const top = Math.min(...[...places.values()].map((at) => at.y))
    const heads = labels.filter((l) => l.id.startsWith('head '))
    // The outline is 9 dp around, the words end 6 dp over their place, and a canvas is gone to at its size or larger.
    expect(top - Math.min(...heads.map((l) => l.y)) + 6).toBeGreaterThan(12)
  })
  it('is empty with no canvas', () => {
    expect(tableOf([], box, given).boards).toEqual([])
  })
})

describe('the table of a few canvases', () => {
  /** What the owner's demo had: three with fourteen screens, one with a few, one with four, one with two. */
  const six = () => [
    { ...repair('done', 2), project: 'acme/bikes' },
    { ...repair('done', 2), id: 'repair-android', title: 'Booking a repair, on Android', project: 'acme/mobile' },
    { ...repair('done', 2), id: 'repair-web', title: 'Booking a repair, on the web', project: 'acme/mobile' },
    { ...checkout('calm'), project: 'acme/shop' },
    { ...loans(), project: undefined },
    { ...acme()[1], id: 'other', project: undefined },
  ]
  const groupsFor = (canvases: World['canvases'], by: 'project' | 'tag' | 'when' = 'project') =>
    groupsOf(listing(world({ canvases })).canvases, by, { clock: listing().clock, now: NOW, hues: new Map() })
  /** The free area of a surface, less what a view leaves at its sides: an iPad upright and lying, small and large, and a computer. */
  const SURFACES = [
    { w: 976, h: 1090, times: 2 },
    { w: 1318, h: 750, times: 2 },
    { w: 1146, h: 560, times: 2 },
    { w: 1320, h: 660, times: 1 },
    { w: 1786, h: 840, times: 1 },
  ]
  it('is as near as the surface lets it be, upright and lying: the canvases take the most of its width or height', () => {
    for (const by of ['project', 'tag', 'when'] as const)
      for (const { times, ...size } of SURFACES) {
        const plan = planOf(groupsFor(six(), by), size, NOW, times)
        const { places, boards, whole } = drawn(plan, given)
        const zoom = Math.min(size.w / whole.w, size.h / whole.h)
        const all = [...places.values()]
        const [w, h] = [Math.max(...all.map((p) => p.x + p.w)) * zoom, Math.max(...all.map((p) => p.y + p.h)) * zoom]
        const name = `${by} ${size.w} × ${size.h}`
        expect(places.size, name).toBe(6)
        expect(Math.max(w / size.w, h / size.h), name).toBeGreaterThan(0.85)
        // Nothing is past the end of it, nor over another.
        expect(w, name).toBeLessThanOrEqual(size.w + 1)
        expect(h + 46, name).toBeLessThanOrEqual(size.h + 1)
        for (const [i, p] of all.entries())
          for (const q of all.slice(i + 1))
            expect(p.x < q.x + q.w && q.x < p.x + p.w && p.y < q.y + q.h && q.y < p.y + p.h, name).toBe(false)
        const area = boards.reduce((sum, b) => sum + b.w * b.h, 0) * zoom ** 2
        expect(area / (size.w * size.h), name).toBeGreaterThan(0.17)
      }
  })
  /** So many with one screen of a phone. */
  const thin = (n: number, title = 'One screen of the order') =>
    Array.from({ length: n }, (_, i) => {
      const like = checkout('calm')
      return { ...like, id: `thin-${i}`, title: `${title}, ${i}`, scene: like.scene.slice(0, 1) }
    })
  it('is never larger than its screens were drawn', () => {
    const [small] = thin(1)
    small.scene = small.scene.map((b) => ({ ...b, h: 300 }))
    for (const { times, ...size } of SURFACES) {
      const { boards, whole } = drawn(planOf(groupsFor([small]), size, NOW, times), given)
      const zoom = Math.min(size.w / whole.w, size.h / whole.h)
      expect(boards.map((b) => Math.round(b.h * zoom))).toEqual([300])
    }
  })
  it('has room for every name, and cuts a long one only where the canvas is narrow', () => {
    const letters = (text: string) => text.length * 6.6
    for (const canvases of [six(), thin(6)])
      for (const { times, ...size } of SURFACES) {
        const plan = planOf(groupsFor(canvases), size, NOW, times)
        const { labels, places, whole } = drawn(plan, given)
        const zoom = Math.min(size.w / whole.w, size.h / whole.h)
        const names = labels.filter((l) => !l.id.startsWith('head '))
        expect(names).toHaveLength(6)
        for (const name of names) {
          const beside = names.filter((l) => l.x > name.x && Math.abs(l.y - name.y) < 1).map((l) => l.x - 12 / zoom)
          const room = (Math.min(whole.x + whole.w, ...beside) - name.x) * zoom
          const wide = (places.get(name.id)?.w ?? 0) * zoom
          const least = wide < 104 ? Math.min(letters(name.text), 104) : letters(name.text)
          expect(room + 0.01, `${name.id} on ${size.w}`).toBeGreaterThanOrEqual(least)
        }
      }
    // Eight narrow ones on one line: what is left at its end goes to the names that would be cut.
    const { labels, places, whole } = drawn(planOf(groupsFor(thin(8)), { w: 1320, h: 300 }, NOW), given)
    const zoom = Math.min(1320 / whole.w, 300 / whole.h)
    const [a, b] = labels.filter((l) => l.place === 'below').sort((p, q) => p.x - q.x)
    expect((places.get(a.id)?.w ?? 0) * zoom).toBeLessThan(104)
    expect((b.x - a.x) * zoom).toBeGreaterThan(letters(a.text) - 12)
  })
  it('has no words on other ones, with letters twice as large too', () => {
    for (const { times, ...size } of SURFACES) {
      const { labels, places, whole } = drawn(planOf(groupsFor(six()), size, NOW, times), given)
      const zoom = Math.min(size.w / whole.w, size.h / whole.h)
      const names = labels.filter((l) => l.place === 'below')
      const under = names.map((l) => (l.y * zoom + 10 + 36 * times) as number)
      const over = labels.filter((l) => l.id.startsWith('head ')).map((l) => l.y * zoom - 6 - 22 * times)
      for (const [i, end] of under.entries()) {
        const from = names[i].y * zoom
        for (const top of over) expect(top >= end || top < from, `${size.w} × ${size.h}`).toBe(true)
        for (const p of places.values()) expect(p.y * zoom >= end || p.y * zoom < from).toBe(true)
      }
    }
  })
  it('says which of them are so near that the library’s small pictures aren’t sharp', () => {
    const near = planOf(groupsFor([checkout('calm')]), { w: 1320, h: 660 }, NOW)
    expect(softIn(near).map((c) => c.id)).toEqual(['checkout'])
    expect(softIn(planOf(groupsFor(world().canvases), { w: 1320, h: 660 }, NOW))).toEqual([])
    expect(softIn(planOf(groupsFor(world().canvases), { w: 3600, h: 2000 }, NOW))).toEqual([])
    expect(softIn(null)).toEqual([])
  })
  it('leaves a table of many as it was', () => {
    const many = (n: number) =>
      Array.from({ length: n }, (_, i) => ({ ...world().canvases[i % 48], id: `c${i}`, title: `Canvas ${i}` }))
    const seen = [FEW, FEW + 1, 48, 150].map((n) => {
      const plan = planOf(groupsFor(many(n)), { w: 1352, h: 650 }, NOW)
      return plan && [plan.isNear, Math.round(plan.w), Math.round(plan.h), Math.round(plan.zoom * 1000)]
    })
    // Where they would be nearer the other way too.
    const nearer = [FEW, FEW + 1].map((n) => planOf(groupsFor(thin(n)), { w: 1786, h: 840 }, NOW)?.isNear)
    expect(nearer).toEqual([true, false])
    expect(seen).toEqual([
      [false, 4178, 1908, 324],
      [false, 4178, 1908, 324],
      [false, 5039, 2072, 268],
      [false, 7117, 3618, 180],
    ])
  })
})

describe('what is told', () => {
  const { clock } = listing()
  it('says when by the clock of whoever looks', () => {
    expect(whenText(clock, at(0, 14, 12), NOW)).toBe('14:12')
    expect(whenText(clock, at(2, 15, 12), NOW)).toBe('Wed')
    expect(whenText(clock, at(14, 12), NOW)).toBe('4 Dec')
    expect(momentText(clock, at(0, 14, 31), NOW)).toBe('Today, 14:31')
    expect(momentText(clock, at(4, 10, 2), NOW)).toBe('Mon 14 Dec, 10:02')
  })
  it('says how long ago with no clock', () => {
    expect(whenText(null, NOW - 20 * MINUTE, NOW)).toBe('20 min ago')
    expect(whenText(null, NOW - 3 * DAY, NOW)).toBe('3 days ago')
  })
  it('counts the canvases of the last month, the first at least', () => {
    const shop = listing().canvases.filter((c) => c.project === 'acme/shop')
    expect(recent(shop, NOW)).toBe(4)
    expect(recent(shop.slice(5), NOW)).toBe(1)
  })
  it('gives each project a colour and never takes it back', () => {
    const first = withHues(['a', 'b'], new Map())
    expect([...first]).toEqual([
      ['a', 'green'],
      ['b', 'purple'],
    ])
    expect(withHues(['c', 'b'], first).get('b')).toBe('purple')
    expect(withHues(['c', 'b'], first).get('c')).toBe('green')
  })
})

describe('an answer this app doesn’t know all of', () => {
  it('leaves out only what can’t be read', () => {
    const w = world()
    const said = answer(w, 'canvas::list', { limit: 200 }, NOW) as { canvases: unknown[]; extra?: number }
    said.canvases.splice(1, 0, null, { title: 'No id' }, 7)
    expect(readListing({ ...said, extra: 1 }).canvases).toHaveLength(48)
    const one = answer(w, 'canvas::get', { canvas_id: 'checkout' }, NOW) as { boards: Record<string, unknown>[] }
    one.boards.push({ id: 'odd', state: 'melting' }, {})
    expect(readDrawing(one).boards.length).toBeGreaterThanOrEqual(8)
    expect(() => readListing(null)).not.toThrow()
  })
})

describe('a row that scrolls', () => {
  const row = (widths: number[], edge: number) => {
    const given = goesOn(
      widths.map((w) => (most: number) => Math.min(w, most)),
      300,
      { start: 16, gap: 18, edge },
    )
    let at = 16
    return widths.map((w, i) => {
      const from = at
      at += Math.min(w, given[i]) + 18
      return [from, at - 18]
    })
  }
  const cut = (all: number[][], edge: number) => all.some(([from, to]) => from <= edge - 20 && to >= edge + 10)
  it('never ends whole at the window’s end, whatever its things measure', () => {
    for (let a = 140; a <= 300; a += 7)
      for (let b = 140; b <= 300; b += 7)
        for (const edge of [360, 390, 412])
          expect(cut(row([a, b, 300, 300], edge), edge), JSON.stringify([a, b, edge])).toBe(true)
  })
  it('is left alone when one is cut already, and when there is no other', () => {
    expect(row([240, 300], 390)).toEqual([
      [16, 256],
      [274, 574],
    ])
    expect(row([300], 330)).toEqual([[16, 316]])
  })
})

describe('whether a surface is where it was asked to be', () => {
  const small = checkout('drawn')
  const SCENES = {
    'eight screens in three sections': checkout('calm'),
    'four in a line': { ...small, sections: [] },
    'a tall column': repair(),
    'a button': { ...small, scene: [{ ...small.scene[0], w: 120, h: 44 }], sections: [] },
  }
  const ROOMS = [
    [390, 500],
    [390, 300],
    [514, 700],
    [779, 700],
    [711, 180],
    [600, 126],
    [1104, 780],
  ]
  /** The person's letters, as large as usual and twice as large: the words over the screens take that much. */
  const LETTERS = [1, 2].map((n) => Object.fromEntries(Object.entries(LINES).map(([role, h]) => [role, h * n])))
  const all = Object.entries(SCENES).flatMap(([scene, { scene: boards, sections }]) => {
    const named = sections.flatMap(({ id }) => {
      const on = boards.filter((b) => b.section === id)
      return on.length ? [{ id, x: Math.min(...on.map((b) => b.x)), y: Math.min(...on.map((b) => b.y)), text: id }] : []
    })
    const world = { boards: boards.map((b) => ({ ...b, title: b.id })), labels: named } as unknown as Seen
    return ROOMS.map(([w, h]) => [scene, `${w} × ${h}`, world, { x: 0, y: 0, w, h }] as const)
  })
  it.each(all)('%s, in %s dp: where the host shows all of it, and one of them', (_, __, world, free) => {
    for (const lines of LETTERS)
      for (const view of [{ all: true }, { boards: [world.boards[0].id as string], pad: 24 }] as const) {
        const camera = goTo(view, { world, free, lines } as never) as Camera
        const is = (at: Camera) => restsAt(view, zoomed(regionOf(at, free)), world.boards as unknown as Rect[])
        expect(is(camera)).toBe(true)
        const middle = [free.w / 2, free.h / 2] as [number, number]
        expect(is(drag(camera, [30, 0], world, free))).toBe(false)
        // Nor where a hand took it from there: all of it may be in sight there too. A very low one has little to tell by.
        if (free.h < 300) continue
        const by = [0.01, 2].map((n) => enlarge(camera, n, middle, world, free, lines as never))
        for (const one of [...by, drag(by[0], [0, 70], world, free)])
          if (Math.abs(one.zoom / camera.zoom - 1) > 0.4) expect(is(one)).toBe(false)
      }
  })
  const zoomed = ([x, y, w, h, zoom]: ReturnType<typeof regionOf>) => ({ x, y, w, h, zoom })
})
