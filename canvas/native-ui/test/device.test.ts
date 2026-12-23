/** What the first canvases on a real phone showed: where they open, the names of their sections, pull to refresh, what the library says of them. */
import { type Camera, drawnRect, freeArea, goTo, LINES, MAX_ZOOM, regionOf } from '@iii-dev/native-ui/surface'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { toldApart } from '../src/model/api'
import { firstLook } from '../src/model/look'
import { app, called, calm, changed, DESKTOP, FOLD, Held, PHONE, words } from './fake'
import { acme, type Canvas, checkout, loans, only, repair, type World, world } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const said = () => words(host).join(' | ')
const text = (tag: string) => host.prop(tag, 'text')

// ── The surface as a host draws it ──────────────────────────────────────────

type Box = [w: number, h: number]
/** The surface of a phone between the bar and the panel, of a fold and of a computer. */
const SMALL: Box = [390, 469]
const HALF: Box = [514, 741]
const LARGE: Box = [1027, 759]
type Label = { x: number; y: number; text: string; minZoom: number; role: string }
type OnIt = { id: string; title: string; x: number; y: number; w: number; h: number; playable?: boolean }
const surface = () => {
  const [boards, labels] = [host.prop('surface', 'boards') as OnIt[], host.prop('surface', 'labels') as Label[]]
  return { boards, labels, view: host.prop('surface', 'view') }
}
/** Where the camera comes to rest for what is asked now. */
const camera = (box: Box): Camera => {
  const { boards, labels, view } = surface()
  return goTo(view ?? { all: true }, { world: { boards, labels }, free: freeArea(box) }) as Camera
}
/** The host says so, and what is asked then is where it goes next. */
const rests = async (box: Box, at = camera(box)): Promise<Camera> => {
  await host.region('surface', regionOf(at, freeArea(box)))
  return camera(box)
}
/** The words that are drawn over the screens, in dp of the surface. */
const names = (at: Camera) =>
  surface()
    .labels.filter((l) => at.zoom >= l.minZoom)
    .map((l) => {
      const [x, y] = [(l.x - at.x) * at.zoom, (l.y - at.y) * at.zoom]
      const top = y - 6 - LINES.smallStrong - 6 - LINES.heading
      return { text: l.text, x, y: top, w: l.text.length * 8, h: LINES.heading }
    })
const onIt = (id: string, at: Camera) => drawnRect(at, surface().boards.find((b) => b.id === id) as OnIt)
const covered = (at: Camera): string[] =>
  names(at)
    .filter((n) =>
      surface().boards.some((b) => {
        const r = drawnRect(at, b)
        return n.x < r.x + r.w && r.x < n.x + n.w && n.y < r.y + r.h && r.y < n.y + n.h
      }),
    )
    .map((n) => n.text)

async function open(canvas: Canvas, env: object = PHONE, more: object = {}): Promise<void> {
  host = await app(only(canvas), { env })
  await host.mount('canvas', { id: canvas.id, ...more } as never)
  await host.tick(300)
}

const CANVASES = { repair, loans: () => loans(2), checkout: () => checkout('calm') }
const PLACES = [
  ['a phone', PHONE, SMALL],
  ['a fold', FOLD, HALF],
  ['a computer', DESKTOP, LARGE],
] as const

describe('the names of the sections', () => {
  for (const [name, canvas] of Object.entries(CANVASES))
    for (const [where, env, box] of PLACES)
      it(`never lie on a screen: ${name} on ${where}, however far it is seen from`, async () => {
        await open(canvas(), env)
        const opened = await rests(box)
        expect(covered(opened)).toEqual([])
        // The first one is there from the start.
        expect(names(opened)[0]?.text).toBe(surface().labels[0].text)
        const { boards, labels } = surface()
        const all = goTo({ all: true }, { world: { boards, labels }, free: freeArea(box) }) as Camera
        for (let zoom = all.zoom / 2; zoom < MAX_ZOOM; zoom *= 1.07) expect(covered({ ...all, zoom })).toEqual([])
      })
  it('are there as soon as the lines are far enough from each other', async () => {
    await open(repair())
    const from = (name: string) => surface().labels.find((l) => l.text === name)?.minZoom
    // 56 dp for the words, and 300 units under the computer above them; the short ones end before it: 356 under the phone.
    expect(from('While you have the bike')).toBeCloseTo(56 / 300)
    expect(from('Booked')).toBeCloseTo(56 / 356)
    expect(from('Booking')).toBe(0)
    expect(names({ x: 0, y: 0, zoom: 1 / 3 })).toHaveLength(6)
  })
  it('that end before the screen beside them stay', async () => {
    const canvas = repair()
    // A tall screen at the right, down to the second line.
    canvas.scene = canvas.scene.map((b) => (b.id === 'book-computer' ? { ...b, h: 1300 } : b))
    await open(canvas)
    expect(surface().labels.find((l) => l.text === 'Booked')?.minZoom).toBeCloseTo(56 / 356)
  })
  it('that have a screen under them are left out', async () => {
    const canvas = repair()
    canvas.scene = canvas.scene.map((b) => (b.id === 'repair-phone' ? { ...b, h: 1300 } : b))
    await open(canvas)
    expect(surface().labels.map((l) => l.text)).not.toContain('Booked')
    expect(surface().labels).toHaveLength(5)
  })
})

describe('where a canvas opens', () => {
  it('on a phone: a third of the width for a phone’s screen, the first section under the bar', async () => {
    await open(repair())
    const at = await rests(SMALL)
    expect(onIt('repair-phone', at).w).toBeCloseTo(130, 0)
    expect(names(at)[0].y).toBeCloseTo(12, 0)
    expect(onIt('repair-phone', at).x).toBeCloseTo(16, 0)
    expect(host.prop('surface', 'map')).not.toBe(false)
  })
  it('never narrower than 104 dp, and never all of it while that is too small to read', async () => {
    const { scene } = repair()
    const at = goTo(firstLook(scene, [], { w: 300, h: 400 }, true), {
      world: { boards: scene, labels: [] },
      free: freeArea([300, 400]),
    }) as Camera
    expect(390 * at.zoom).toBeCloseTo(104, 0)
  })
  it('on a phone: a screen of a computer is as wide as the phone', async () => {
    await open(loans(2))
    const at = await rests(SMALL)
    expect(onIt('loans-computer', at)).toMatchObject({ x: 16, w: 358 })
    expect(names(at)[0].y).toBeCloseTo(12, 0)
  })
  it('on a computer: the first section whole, under the bar', async () => {
    await open(repair(), DESKTOP)
    const at = await rests(LARGE as Box)
    expect(onIt('repair-phone', at).x).toBeGreaterThan(0)
    const last = onIt('book-computer', at)
    expect(last.x + last.w).toBeLessThan(LARGE[0])
    expect(names(at)[0].y).toBeCloseTo(12, 0)
  })
  it('on a fold: whole only while its names can be read, else from its start', async () => {
    await open(repair(), FOLD)
    const at = await rests(HALF)
    expect(onIt('repair-phone', at)).toMatchObject({ x: 12 })
    expect(onIt('repair-phone', at).w).toBeCloseTo(72, 0)
    const last = onIt('book-computer', at)
    expect(last.x).toBeLessThan(HALF[0])
    expect(names(at)[0].y).toBeCloseTo(12, 0)
    host.dispose()
    // Its screens are wider: they can be read, and all of it is there.
    await open(loans(2), FOLD)
    const two = await rests(HALF)
    const tablet = onIt('loans-tablet', two)
    expect(tablet.x + tablet.w).toBeLessThan(HALF[0])
  })
  it('on a fold: at what is said of a screen that would be out of view', () => {
    const scene = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map((i) => ({
      x: i * 510,
      y: 0,
      w: 390,
      h: 844,
      section: 'a',
    }))
    const seen = (said: number[]) => {
      const view = firstLook(
        scene,
        said.map((i) => scene[i]),
        { w: 500, h: 700 },
        false,
      ) as { x: number; w: number }
      return scene.flatMap((b, i) => (b.x >= view.x && b.x + b.w <= view.x + view.w ? [i] : []))
    }
    expect(seen([])[0]).toBe(0)
    expect(seen([2])[0]).toBe(0)
    expect(seen([8])).toContain(8)
    expect(seen([11])).toContain(11)
  })
  it('all of it when it can be read from there', async () => {
    await open(checkout('calm'), DESKTOP)
    expect(surface().view).toEqual({ all: true })
  })
  it('goes to the same place once the surface has its size, and again when the panel takes some of it', async () => {
    await open(repair())
    await rests([390, 560])
    const at = await rests([390, 560])
    expect(names(at)[0].y).toBeCloseTo(12, 0)
    await rests([390, 380], goTo(surface().view, { world: surface(), free: freeArea([390, 380]) }) as Camera)
    const then = camera([390, 380])
    expect(names(then)[0].y).toBeCloseTo(12, 0)
    expect(then.zoom).toBeCloseTo(at.zoom)
  })
  it('stays where the person moved it', async () => {
    await open(repair())
    await rests(SMALL)
    await rests(SMALL)
    const before = surface().view
    await rests([390, 380], { x: 900, y: 2300, zoom: 0.5 })
    await rests([390, 300], { x: 900, y: 2300, zoom: 0.5 })
    expect(surface().view).toEqual(before)
  })
  it('after a round, on a phone: the screen of the first note, whole, with its note', async () => {
    await open(repair('done'))
    expect(surface().view).toEqual({ boards: ['day-phone'], pad: 24 })
    const at = await rests(SMALL)
    const { x, y, w, h } = onIt('day-phone', at)
    expect(x).toBeGreaterThan(0)
    expect(y).toBeGreaterThan(6 + LINES.smallStrong)
    expect(x + w).toBeLessThan(390)
    expect(y + h).toBeLessThan(469)
    expect(said()).toContain('We open on Sundays and close on Mondays.')
  })
  it('after a round, where there is room: with the others of its line that can be read, under the bar', async () => {
    for (const [env, box, ids] of [
      [DESKTOP, LARGE, ['repair-phone', 'day-phone', 'details-phone', 'book-computer']],
      [FOLD, HALF, ['repair-phone', 'day-phone', 'details-phone']],
    ] as const) {
      await open(repair('done'), env)
      const at = await rests(box as Box)
      const line = surface().boards.filter((b) => b.y === 0)
      const inside = line.filter((b) => {
        const { x, y, w, h } = drawnRect(at, b)
        return x >= 0 && y >= 0 && x + w <= box[0] && y + h <= box[1]
      })
      expect(inside.map((b) => b.id)).toEqual(ids)
      expect(at.zoom).toBeGreaterThan(1 / 4)
      expect(names(at)[0].y).toBeCloseTo(12, 0)
      host.dispose()
    }
    await open(repair('done'))
  })
  it('after a round nobody can read: at what it changed', async () => {
    const w = only(repair('done'), { broken: { 'canvas::rounds::get': { code: 'timeout', message: 'x' } } })
    host = await app(w)
    await host.mount('canvas', { id: 'repair' } as never)
    await host.tick(300)
    expect(surface().view).toEqual({ boards: ['repair-phone'], pad: 24 })
  })
})

// ── Pull to refresh ─────────────────────────────────────────────────────────

const PAGES: [page: string, params: object][] = [
  ['root', {}],
  ['search', {}],
  ['shelf', { project: 'acme/shop' }],
  ['shelf', { away: true }],
  ['canvas', { id: 'checkout' }],
  ['play', { id: 'checkout', board: 'pay' }],
  ['rounds', { id: 'checkout' }],
  ['round', { id: 'checkout', round: 4 }],
  ['agent', { id: 'checkout' }],
]
const pulled = () => host.findAll({}).filter((n) => (n.props?.events as string[] | undefined)?.includes('refresh'))

describe('pull to refresh', () => {
  const seen = new Set<string>()
  for (const [where, env] of PLACES)
    for (const [page, params] of PAGES)
      it(`turns while it reads and then stops: ${page} ${JSON.stringify(params)} on ${where}`, async () => {
        const w = world({ canvases: [...acme(), { ...repair(), archived: true }] })
        const hold = new Held([])
        host = await app(w, { env, hold })
        await host.mount(page, params as never)
        await host.tick(300)
        for (const { id } of pulled()) {
          seen.add(`${page} ${where}`)
          expect(host.prop(id, 'refreshing')).not.toBe(true)
          hold.fns.push('canvas::list')
          await host.emit(id, 'refresh')
          expect(host.prop(id, 'refreshing')).toBe(true)
          await hold.let(host, 'canvas::list')
          hold.fns.length = 0
          await host.tick(300)
          expect(host.prop(id, 'refreshing')).not.toBe(true)
          w.broken = { 'canvas::list': { code: 'timeout', message: 'x' } }
          await host.emit(id, 'refresh')
          await host.tick(300)
          expect(host.prop(id, 'refreshing')).not.toBe(true)
          w.broken = {}
        }
      })
  it('is there wherever canvases are listed', () => {
    expect([...seen].sort()).toEqual(['root a fold', 'root a phone', ...PLACES.map(([at]) => `shelf ${at}`)].sort())
  })
})

// ── What the library says of them ───────────────────────────────────────────

async function library(w: World, env: object = PHONE): Promise<void> {
  host = await app(w, { env })
  await host.mount('root')
  await host.tick(300)
}
const QUESTION = 'Should a title typed by hand go to the list for everybody, or only to this loan?'

describe('what is new in the library', () => {
  it('is the question itself, with the canvas under it', async () => {
    await library(world({ canvases: [repair('done'), loans(1)] }))
    expect(host.prop('news-loans', 'title')).toBe(QUESTION)
    expect(host.prop('news-loans', 'titleLines')).toBe(2)
    expect(host.prop('news-loans', 'subtitle')).toBe('Loans desk')
    // Read once for all that show it, and again only when the canvas changes.
    await changed(host, 'repair')
    await host.mount('root')
    await host.tick(300)
    expect(called(host, 'canvas::rounds::get')).toEqual([{ canvas_id: 'loans', round: 2 }])
  })
  it('is the question at the top too, and on a computer', async () => {
    await library(world({ canvases: [loans(1)] }))
    expect(text('news-title')).toBe(QUESTION)
    expect(host.findAll({ type: 'Button', testTag: 'see' })).toHaveLength(1)
    expect(said()).toContain('Open it')
    host.dispose()
    await library(world({ canvases: [loans(1)] }), DESKTOP)
    expect(host.prop('new-loans', 'title')).toBe(QUESTION)
  })
  it('counts them when there are several', async () => {
    const canvas = loans(1)
    const [note] = canvas.rounds[1].notes
    canvas.rounds[1].notes = [note, { ...note, id: 'q2', n: 2, question: 'And who may do it?' }]
    await library(world({ canvases: [repair('done'), canvas] }))
    expect(host.prop('news-loans', 'title')).toBe(QUESTION)
    expect(host.prop('news-loans', 'subtitle')).toBe('Loans desk · 2 questions')
  })
  it('says that something is asked while the question can’t be read', async () => {
    await library(
      world({
        canvases: [repair('done'), loans(1)],
        broken: { 'canvas::rounds::get': { code: 'timeout', message: 'x' } },
      }),
    )
    expect(host.prop('news-loans', 'title')).toBe('The agent asks you something')
  })
  it('is all of it for a canvas nobody opened yet, however many rounds it has', async () => {
    await library(world({ canvases: [repair('done', 0)] }))
    expect(text('news-title')).toBe('New: 14 screens')
    expect(text('news-line')).toBe('Booking a repair')
  })
  it('counts the rounds of one that was opened', async () => {
    await library(world({ canvases: [repair('done', 1)] }))
    expect(text('news-title')).toBe('2 rounds are done')
  })
})

describe('screens that are wider than their frame', () => {
  const pictures = () =>
    host.findAll({ type: 'Image' }).map((n) => [n.props?.width, n.props?.height, n.props?.region ?? null] as const)
  it('show their start, where their name is: on a shelf and in a list', async () => {
    const canvas = repair()
    await library(world({ canvases: [canvas] }))
    const cut = pictures().filter(([, , region]) => region)
    expect(cut.length).toBeGreaterThan(0)
    for (const [w, h, region] of cut) {
      const [x, y, part, all] = region as number[]
      expect([x, y, all]).toEqual([0, 0, 1])
      expect(part).toBeLessThan(1)
      // Drawn as tall as the frame, that part is as wide as it.
      expect(((h as number) * 1.6 * part) / (w as number)).toBeCloseTo(1)
    }
    host.dispose()
    await library(world({ canvases: [loans(2)] }), FOLD)
    await host.tick(300)
    const row = host.items('canvases').find((i) => (i as { id?: string }).id === 'loans') as { region: number[] }
    expect(row.region[2]).toBeCloseTo(900 / 1440)
  })
  it('of a phone are cut at their bottom, as before', async () => {
    await library(world({ canvases: [checkout('calm')] }))
    expect(pictures()[0][2]).toBeNull()
  })
})

describe('on a phone half open on a table', () => {
  const HALF_OPEN = { ...FOLD, width: 745, posture: 'tabletop', hinge: { at: 414, size: 24 } }
  const play = async (canvas: Canvas, board: string, env: object = HALF_OPEN) => {
    host = await app(only(canvas), { env })
    await host.mount('play', { id: canvas.id, board } as never)
    await host.tick(300)
  }
  it('what one writes with has the room while one writes', async () => {
    await play(repair(), 'day-phone')
    const texts = () => words(host)
    expect(texts()).toContain('Say what should change')
    expect(texts()).toContain('Screens')
    await host.emit('words', 'focus', [true])
    expect(texts()).not.toContain('Say what should change')
    expect(texts()).not.toContain('Screens')
    expect(text('stop')).toBe('Stop')
    await host.emit('words', 'focus', [false])
    expect(texts()).toContain('Say what should change')
    expect(text('stop')).toBe('Stop playing')
  })
  it('a screen of a computer keeps its width, and one of a phone takes the half', async () => {
    await play(repair(), 'book-computer')
    expect(host.prop('page', 'page')).toEqual({ w: 1440 })
    await host.press('play-day-phone')
    expect(host.prop('page', 'page') ?? null).toBe(null)
  })
})

describe('two screens with one title', () => {
  it('are told apart where their pictures aren’t seen, and only there', async () => {
    host = await app(only(repair()), {
      env: { ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } },
    })
    await host.mount('play', { id: 'repair', board: 'booked-computer' } as never)
    await host.tick(300)
    expect(words(host)).toContain('Booked, phone')
    expect(words(host)).toContain('Booked, computer')
    expect(words(host)).toContain('Your details')
    expect(host.prop('words', 'placeholder')).toBe('Note on Booked, computer')
    host.dispose()
    await open(repair())
    expect(surface().boards.filter((b) => (b as { title?: string }).title === 'Booked')).toHaveLength(2)
  })
  it('are told apart under a note too', async () => {
    const canvas = repair()
    canvas.drafts = [{ id: 'd1', n: 1, state: 'draft', board: 'ready-computer', words: 'Larger.' }]
    host = await app(only(canvas), { env: FOLD })
    await host.mount('canvas', { id: 'repair' } as never)
    await host.tick(300)
    expect(words(host)).toContain('Ready, computer')
  })
  it('by what they are for, then by their order', () => {
    const b = (id: string, title: string, w: number) => ({ id, title, w })
    const names = (all: { title: string; w: number }[]) => toldApart(all).map((one) => one.name)
    expect(names([b('a', 'Ready', 390), b('b', 'Ready', 1440), b('c', 'Ready', 820), b('d', 'Pay', 390)])).toEqual([
      'Ready, phone',
      'Ready, computer',
      'Ready, tablet',
      'Pay',
    ])
    expect(names([b('a', 'Ready', 390), b('b', 'Ready', 390)])).toEqual(['Ready, phone', 'Ready, phone 2'])
  })
  it('in the chips of a round', async () => {
    const canvas = repair('done')
    canvas.rounds[2].notes[0].board = 'booked-phone'
    host = await app(only(canvas), { env: PHONE })
    await host.mount('round', { id: 'repair', round: 3 } as never)
    await host.tick(300)
    expect(host.prop('which-booked-phone', 'text')).toBe('Booked, phone')
    expect(host.prop('which-day-phone', 'text')).toBe('The day')
  })
})

// ── The rest of the walk ────────────────────────────────────────────────────

/** What a phone makes no wider than it is when its column stretches: the others take the whole width. */
const OWN_WIDTH = ['Icon', 'Badge', 'StatusDot', 'Spinner', 'Image', 'Spacer', 'Button', 'IconButton', 'Chip', 'Avatar']
const kids = (node: Node): Node[] => Object.values(node.slots ?? {}).flat()
/** The nodes in `node` that make it as wide as what it floats over, measured as the phones do. */
function wideIn(node: Node, path = ''): string[] {
  const props = node.props ?? {}
  if (props.width !== undefined && props.width !== -1) return []
  const stretches = node.type === 'Card' || (node.type === 'Column' && (props.align ?? 'stretch') === 'stretch')
  return kids(node).flatMap((child) => {
    const mine = child.props ?? {}
    const where = `${path}/${child.type}${mine.testTag ? `#${mine.testTag}` : ''}`
    const fills =
      mine.width === -1 ||
      mine.alignSelf === 'stretch' ||
      (node.type === 'Row' && Number(mine.weight ?? 0) > 0) ||
      (stretches && !mine.alignSelf && mine.width === undefined && !OWN_WIDTH.includes(child.type))
    return [...(fills ? [where] : []), ...wideIn(child, where)]
  })
}
/** Everything that floats in a page: over the first child of a Box, and in the bar of a surface. */
function floating(node: Node): string[] {
  const over = node.type === 'Box' ? kids(node).filter((n) => n.props?.width !== -1) : []
  const bar = node.type === 'Canvas' ? kids(node) : []
  return [
    ...[...over, ...bar].flatMap((n) => wideIn({ type: 'Box', slots: { children: [n] } })),
    ...kids(node).flatMap(floating),
  ]
}

describe('before and now, on a phone', () => {
  const compare = (name: string) => host.prop('compare', name)
  const rounds = async (canvas: Canvas, env: object = PHONE) => {
    host = await app(only(canvas), { env })
    await host.mount('rounds', { id: canvas.id } as never)
    await host.tick(300)
  }
  /** What is drawn of it: its size in dp of the page, and where the note is in the frame, 0..1. */
  const seen = (screen: { w: number; h: number }, note: number) => {
    const [x, y, w, h] = compare('region') as number[]
    const shape = (screen.w * w) / (screen.h * h)
    const tall = Math.min(compare('height') as number, 358 / shape)
    return { x, y, w: tall * shape, h: tall, scale: (tall * shape) / (screen.w * w), at: (note - y) / h }
  }
  it('begins from near, at the place of the first note, with the notes at theirs', async () => {
    const canvas = repair('done')
    canvas.rounds[2].notes[0].y = 0.8
    canvas.rounds[2].notes[1] = { ...canvas.rounds[2].notes[1], board: 'day-phone', x: 0.9, y: 0.1 }
    await rounds(canvas)
    const near = seen({ w: 390, h: 844 }, 0.8)
    expect(near.w).toBeCloseTo(358, 0)
    expect(near.h).toBe(460)
    expect(near.at).toBeGreaterThan(0.3)
    expect(near.at).toBeLessThan(0.8)
    // Whole, it is contained: a host that doesn't know the region draws it so.
    expect(compare('fit') ?? 'contain').toBe('contain')
    expect(compare('aspect')).toBeCloseTo(390 / 844)
    // Each on the side of the line where it is seen.
    expect(compare('pins')).toMatchObject([
      { x: 0.24, y: 0.8, n: 1, side: 'before' },
      { x: 0.9, y: 0.1, n: 2, side: 'after' },
    ])
  })
  it('shows it whole when that is asked, and from near again; another screen begins anew', async () => {
    await rounds(repair('done'))
    expect(text('near')).toBe('Whole screen')
    await host.press('near')
    expect(compare('region') ?? null).toBe(null)
    expect(text('near')).toBe('Close up')
    await host.press('near')
    expect(compare('region')).toMatchObject([0, 0, 1, expect.any(Number)])
    await host.press('near')
    await host.press('pick-book-computer')
    expect(text('near')).toBe('Whole screen')
  })
  it('without a place, begins whole', async () => {
    const canvas = repair('done')
    const { x: _x, y: _y, ...note } = canvas.rounds[2].notes[0]
    canvas.rounds[2].notes[0] = note as (typeof canvas.rounds)[2]['notes'][0]
    await rounds(canvas)
    expect(compare('region') ?? null).toBe(null)
    expect(text('near')).toBe('Close up')
  })
  it('shows about half the width of a computer’s, in the frame it has whole', async () => {
    const canvas = repair('done')
    canvas.rounds[2].notes = [canvas.rounds[2].notes[1]]
    await rounds(canvas)
    expect(compare('label')).toBe('Booking, all in one page, before and now')
    expect(compare('height')).toBe(Math.round(358 / 1.6))
    const near = seen({ w: 1440, h: 900 }, 0.27)
    expect(near.scale).toBeCloseTo(358 / 720, 1)
    expect(near.at).toBeGreaterThan(0.2)
    expect(near.at).toBeLessThan(0.8)
    expect((compare('region') as number[])[2]).toBe(0.5)
  })
  it('with room for it, a phone’s is whole at once and a computer’s from near where it is small', async () => {
    await rounds(repair('done'), FOLD)
    expect(compare('region') ?? null).toBe(null)
    expect(host.prop('near', 'visible')).toBe(false)
    await host.press('pick-book-computer')
    expect((compare('region') as number[])[2]).toBe(0.5)
  })
  it('the page of a round does the same for a computer’s, and shows a phone’s whole', async () => {
    for (const env of [PHONE, FOLD]) {
      host = await app(only(repair('done')), { env })
      await host.mount('round', { id: 'repair', round: 3, board: 'day-phone' } as never)
      await host.tick(300)
      expect(compare('region') ?? null).toBe(null)
      expect(host.prop('near', 'visible')).toBe(false)
      await host.press(env === PHONE ? 'which-book-computer' : 'board-book-computer')
      expect((compare('region') as number[])[2]).toBe(0.5)
      await host.press('near')
      expect(compare('region') ?? null).toBe(null)
      host.dispose()
    }
    await rounds(repair('done'))
  })
  it('begins with the screen of the first note, and its words have the whole width under the row', async () => {
    await rounds(repair('done'))
    expect(text('picked')).toBe('The day')
    expect(text('picked-line')).toMatch(/^Every screen now opens Sundays/)
    const row = host.findAll({ type: 'Scroll', axis: 'horizontal' })[0]
    expect(host.findAll('picked', { within: row.id })).toEqual([])
    expect(host.findAll('pick-repair-phone', { within: row.id })).toHaveLength(1)
    await host.press('open-round')
    expect(host.deck[host.deck.length - 1]).toMatchObject({
      name: 'round',
      params: { id: 'repair', round: 3, board: 'day-phone' },
    })
  })
})

describe('a screen kept on Home', () => {
  const keepIt = async (board: string) => {
    await host.longPress('surface', board)
    await host.tick(300)
  }
  it('says how it comes there and stays until that is read; from then on it is one line', async () => {
    host = await app(only(checkout('calm')), {
      ui: {
        actionMenu: (args) =>
          (args as { actions: { label: string }[] }).actions.findIndex((a) => a.label === 'Keep it on Home'),
      },
    })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await keepIt('cart')
    expect(host.prop('kept-first', 'open')).toBe(true)
    expect(host.prop('kept-first', 'title')).toBe('Cart is kept')
    expect(said()).toContain('add the widget “A screen” there once')
    expect(host.toasts).toEqual([])
    await host.tick(60_000)
    expect(host.prop('kept-first', 'open')).toBe(true)
    await host.press('got-it')
    expect(host.prop('kept-first', 'open')).not.toBe(true)
    await keepIt('pay')
    expect(host.prop('kept-first', 'open')).not.toBe(true)
    expect(host.toasts.map((t) => t.text)).toEqual(['Payment is kept on Home'])
    expect(host.storage.get('home')).toMatchObject({ board: 'pay' })
  })
})

// ── What takes the whole height ─────────────────────────────────────────────

interface Node {
  type: string
  props?: Record<string, unknown>
  slots?: Record<string, Node[]>
}
/** Rows whose children fill a height that nobody gives: Android and Apple take all there is left, a browser what they need. */
function endless(node: Node, tall = true, path = ''): string[] {
  const props = node.props ?? {}
  const row = node.type === 'Row' && !props.wrap
  return Object.values(node.slots ?? {})
    .flat()
    .flatMap((child) => {
      const mine = child.props ?? {}
      const fills = row && (mine.alignSelf ? mine.alignSelf === 'stretch' : props.align === 'stretch')
      const has = Boolean(mine.height) || (row ? fills && tall : Number(mine.weight ?? 0) > 0)
      const where = `${path}/${child.type}${mine.testTag ? `#${mine.testTag}` : ''}`
      const line = child.type === 'Divider' && mine.vertical === true
      const bad = row && !tall && (fills || line) && !mine.height
      return [...(bad ? [where] : []), ...endless(child, has, where)]
    })
}

describe('nothing takes the height of what is under it, nor floats wider than it needs', () => {
  const POSTURES = [
    ['half open', { ...PHONE, posture: 'tabletop', hinge: { at: 420, size: 0 } }],
    ['half open, unfolded', { ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } }],
    ['a book', { ...FOLD, posture: 'book', hinge: { at: 353.5, size: 0 } }],
  ] as const
  for (const [where, env] of [...PLACES, ...POSTURES])
    it(`on ${where}`, async () => {
      for (const stage of ['draft', 'done', 'sent', 'born'] as const)
        for (const [page, params] of PAGES) {
          host = await app(world({ canvases: [...acme(stage), repair('done')] }), { env })
          await host.mount(page, params as never)
          await host.tick(300)
          expect([stage, page, ...endless(host.tree() as Node)]).toEqual([stage, page])
          expect([stage, page, ...floating(host.tree() as Node)]).toEqual([stage, page])
          calm(host)
          host.dispose()
        }
      host = await app(world())
    })
  it('and one that did would be found', () => {
    const row = (props: object, height?: number): Node => ({
      type: 'Column',
      slots: {
        children: [
          { type: 'Row', props: { ...props, height }, slots: { children: [{ type: 'Card' }] } },
          { type: 'Row', slots: { children: [{ type: 'Divider', props: { vertical: true, height } }] } },
        ],
      },
    })
    expect(endless(row({ align: 'stretch' }))).toEqual(['/Row/Card', '/Row/Divider'])
    expect(endless(row({ align: 'stretch' }, 40))).toEqual([])
    // As the pill was: its Column was in the middle, and the Row in its Card still took the whole width.
    const pill = (column: Record<string, unknown>, inner: Record<string, unknown>): Node => ({
      type: 'Box',
      slots: {
        children: [
          { type: 'HtmlView', props: { width: -1 } },
          {
            type: 'Column',
            props: column,
            slots: { children: [{ type: 'Card', slots: { children: [{ type: 'Row', props: inner }] } }] },
          },
        ],
      },
    })
    expect(floating(pill({}, { alignSelf: 'center' }))).toEqual(['/Column/Card'])
    expect(floating(pill({ align: 'center' }, {}))).toEqual(['/Column/Card/Row'])
    expect(floating(pill({ align: 'center' }, { alignSelf: 'center' }))).toEqual([])
  })
  it('the pill over a page that plays, open and put away', async () => {
    host = await app(only(checkout('calm')))
    await host.mount('play', { id: 'checkout', board: 'pay' } as never)
    await host.tick(300)
    for (const what of ['hide', 'show']) {
      expect(floating(host.tree() as Node)).toEqual([])
      expect(host.prop('stage', 'contentAlign')).toBe('topCenter')
      await host.press(what)
    }
  })
  it('the bar of a canvas that is picked on the table, and of a screen', async () => {
    host = await app(world(), { env: DESKTOP })
    await host.mount('root', {} as never)
    await host.tick(300)
    const [first] = host.prop('table', 'boards') as { id: string }[]
    await host.press('table', first.id)
    await host.tick(300)
    expect(words(host)).toContain('Open')
    expect(host.prop('table', 'selected')).toContain(first.id)
    expect(floating(host.tree() as Node)).toEqual([])
  })
})

// ── What the desktop's walk showed ──────────────────────────────────────────

describe('on a computer', () => {
  it('the zoom has a room of its own, out of the way of what is picked', async () => {
    await open(checkout('calm'), DESKTOP)
    expect(host.prop('surface', 'inset')).toEqual({ bottom: 56 })
    host.dispose()
    host = await app(world(), { env: DESKTOP })
    await host.mount('root', {} as never)
    await host.tick(300)
    expect(host.prop('table', 'inset')).toEqual({ bottom: 56 })
  })
  it('the table is only enlarged and made smaller: how much says nothing there', async () => {
    host = await app(world(), { env: DESKTOP })
    await host.mount('root', {} as never)
    await host.tick(300)
    expect(words(host).filter((one) => one.endsWith('%'))).toEqual([])
    await host.press('zoom-in')
    expect(host.prop('table', 'view')).toEqual({ by: 1.35 })
  })
  it('a phone has no zoom, and gives nothing away for one', async () => {
    await open(checkout('calm'))
    expect(host.prop('surface', 'inset')).toBeUndefined()
  })
  it('the arrow in the title of a screen plays it, as Play in the bar does', async () => {
    await open(checkout('calm'), DESKTOP)
    await host.emit('surface', 'play', ['pay'])
    expect(host.prop('surface', 'playing')).toMatchObject({ board: 'pay' })
    host.dispose()
    await open(checkout('calm'))
    await host.emit('surface', 'play', ['pay'])
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'play', params: { board: 'pay' } })
  })
  it('while a page plays in its place, Play is Stop', async () => {
    for (const env of [DESKTOP, FOLD]) {
      await open(checkout('calm'), env)
      await host.press('surface', 'pay', 0.5, 0.5)
      expect(text('play')).toBe('Play')
      await host.press('bar-play')
      expect(host.prop('surface', 'playing')).toMatchObject({ board: 'pay' })
      expect(text('play')).toBe('Stop')
      await host.press('play')
      expect(host.prop('surface', 'playing') ?? null).toBe(null)
      expect(text('play')).toBe('Play')
      expect(host.deck).toHaveLength(1)
      host.dispose()
    }
    await open(checkout('calm'))
  })
})

describe('a round in which nothing was drawn and nothing was asked', () => {
  const blank = (canvas: Canvas, at: number): Canvas => {
    const { about: _about, ...first } = canvas.rounds[at]
    canvas.rounds[at] = { ...first, notes: [], before: canvas.scene, after: canvas.scene } as (typeof canvas.rounds)[0]
    return canvas
  }
  const cells = () =>
    host
      .findAll({ type: 'Card' })
      .flatMap(({ props }) => (/^round-/.exec(String(props?.testTag)) ? [String(props?.testTag)] : []))
  it('is not in the strip nor among the rounds, and the others keep their numbers', async () => {
    await open(blank(repair('done'), 1), DESKTOP)
    expect(cells()).toEqual(['round-1', 'round-3'])
    host.dispose()
    host = await app(only(blank(repair('done'), 1)))
    await host.mount('rounds', { id: 'repair' } as never)
    await host.tick(300)
    expect(host.findAll('round-2')).toEqual([])
    expect(host.findAll('round-1')).toHaveLength(1)
  })
  it('as the last one leaves the one before it as how the canvas is now', async () => {
    const w = only(blank(repair('done'), 2))
    host = await app(w, { env: DESKTOP })
    await host.mount('canvas', { id: 'repair' } as never)
    await host.tick(300)
    expect(cells()).toEqual(['round-1', 'round-2'])
    expect(host.prop('round-2', 'selected')).toBe(true)
    await host.press('round-1')
    await host.press('round-2')
    expect(
      called(host, 'canvas::get')
        .filter((p) => p.round !== undefined)
        .map((p) => p.round),
    ).toEqual([1])
    host.dispose()
    // Undone, it is as after the round that is really the last one.
    host = await app(w, { ui: { toast: () => true } })
    await host.mount('rounds', { id: 'repair' } as never)
    await host.tick(300)
    await host.press('bring-1')
    await host.settle()
    expect(called(host, 'canvas::rounds::bring-back').map((p) => p.round)).toEqual([1, 3])
  })
})
