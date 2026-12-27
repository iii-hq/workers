/**
 * The keyboard on the screen comes with the field of a note, and takes a half of the page or more. This is the table of
 * what happens to the view and to the field then: every size, every way a note is begun, the keyboard as tall as it is
 * there, from the moment it comes until it is gone.
 *
 * What is written about stays in what is seen, with what is around it. The surface moves only when it has to, no
 * further than that asks and never to another size; it stays there once the keyboard is gone. On a computer nothing of
 * this happens.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, changed, DESKTOP, FOLD, PHONE } from './fake'
import { heights, type Node } from './letters'
import { type Region, Sight } from './sight'
import { checkout, only, repair, type World } from './world'

let host: TestHost
let sight: Sight
afterEach(() => {
  calm(host)
  host.dispose()
})
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)

interface Place {
  env: { width: number; height: number; windowClass: 'compact' | 'wide'; platform?: string }
  /** How tall the page is, and how much of it is seen while the keyboard is open. */
  page: number
  seen: number
  /** The window says that it is shorter while the keyboard is open. */
  says?: boolean
}
/** A tablet's keyboard takes half of the screen. */
const tablet = (width: number, height: number, platform = 'ipados'): Place => ({
  env: { windowClass: 'wide', width, height: height - 24, platform },
  page: height - 24,
  seen: height / 2 - 24,
  says: platform === 'ipados',
})
const [phone, fold]: Place[] = [
  { env: { ...PHONE, height: 788 }, page: 788, seen: 490 },
  { env: { ...FOLD, height: 826 }, page: 826, seen: 506 },
]
const TOUCH: Record<string, Place> = {
  'a phone': phone,
  'an iPhone': { env: { ...PHONE, height: 751, platform: 'ios' }, page: 751, seen: 449, says: true },
  'a fold, open': fold,
  'a fold, half open on a table': {
    env: { ...FOLD, width: 882, height: 851, posture: 'tabletop', hinge: { at: 414, size: 24 } } as never,
    page: 851,
    seen: 545,
  },
  'a tablet lying, 1366 × 1024': tablet(1366, 1024),
  'a tablet lying, 1194 × 834': tablet(1194, 834),
  'a tablet lying, 1280 × 800': tablet(1280, 800, 'android'),
  'a tablet upright, 1024 × 1366': tablet(1024, 1366),
  'a tablet upright, 834 × 1194': tablet(834, 1194),
}
const isWide = ({ env }: Place) => env.windowClass === 'wide'

/** Two notes wait to be sent, and the agent asks something about the second screen. */
function noted(): World {
  const w = only({ ...checkout('done'), seen: 4 })
  const [first, second] = checkout('draft').drafts
  w.canvases[0].drafts = [
    { ...first, id: 'low', n: 1, board: 'addr', x: 0.5, y: 0.93 },
    { ...second, id: 'far', n: 2, board: 'kept', x: 0.6, y: 0.2, words: 'Say until when' },
  ]
  Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'asked', question: 'Before the total, or after it?' })
  return w
}
async function open({ env, page }: Place, letters = 1, w = noted(), storage = {}): Promise<void> {
  host = await app(w, {
    storage,
    env: env as never,
    ui: {
      actionMenu: (args) =>
        (args as { actions: { label: string }[] }).actions.findIndex((one) => one.label === 'Write a note'),
    },
  })
  await host.mount('canvas', { id: w.canvases[0].id } as never)
  await host.tick(300)
  sight = new Sight(host, env.width, page, letters)
  await sight.rest()
  sight.asked.length = 0
}
const settle = async () => {
  await host.settle()
  await host.tick(600)
  await sight.rest()
}
const keyboard = async (at: Place, isOpen: boolean) => {
  if (at.says) await host.env({ height: isOpen ? at.seen : at.env.height } as never)
  await sight.page(isOpen ? at.seen : at.page)
  await settle()
}

const VIEWS: Record<string, () => Promise<void>> = {
  'as it opens': async () => {},
  'moved and larger': async () => {
    await sight.enlarge(1.8)
    await sight.drag(-120, -90)
  },
  'with nothing beside it': async () => {},
}
/** What is pressed in the panel. */
const INSIDE = ['“Answer it”', 'a draft in the list', '“Go on” with words that wait']
/** The next tap says where. */
const point = async () => {
  if (has('add-note')) await host.press('add-note')
  else if (has('drafts')) await host.press('drafts')
  else await host.shortcut('n')
  await settle()
}
const tap = (x: number, y: number) => host.press('surface', ...sight.nearest(x, y))
const WAYS: Record<string, () => Promise<void>> = {
  ...Object.fromEntries(
    (
      [
        ['in the middle', 0.5, 0.5],
        ['at the top', 0.5, 0.03],
        ['at the bottom', 0.5, 0.97],
        ['at the start', 0.04, 0.8],
        ['at the end', 0.96, 0.2],
      ] as const
    ).map(([where, x, y]) => [
      `a tap ${where}`,
      async () => {
        await point()
        await tap(x, y)
      },
    ]),
  ),
  '“Note”, and a tap on the screen that is picked': async () => {
    await host.press('surface', 'done', 0.5, 0.9)
    await host.press(has('bar-note') ? 'bar-note' : 'note')
    await settle()
    await host.press('surface', 'done', 0.5, 0.9)
  },
  '“Write a note” in the menu of a screen': async () => {
    await host.longPress('surface', 'done')
  },
  '“Answer it”': async () => {
    await host.press('answer-it')
  },
  'a draft in the list': async () => {
    if (!has('note-far')) await point()
    await host.press({ text: 'Say until when' })
  },
  'a draft’s pin': async () => {
    await host.open('surface', 'low')
  },
  '“Go on” with words that wait': async () => {
    await point()
    await host.press('surface', 'late', 0.4, 0.95)
    await host.type('words', 'Say how long')
    // Another place is pointed at, and given up.
    await host.press('surface', 'cart', 0.5, 0.5)
    await host.press('cancel')
    await host.press('stop')
    await settle()
    await sight.drag(400, 200)
    await host.press('go-on')
  },
}

/** In dp: what stays around the place, and past the edge of its screen; and how far off a keyboard may be that nobody saw yet. */
const [NEAR, PIN, UNSEEN] = [72, 14, 30]
/** How far down the camera must go to have the place, and what of its screen is around it, in `high` dp of `seen`. */
function asks({ y, zoom, h }: Region, high: number): number {
  const { board, at } = sight.pin() as NonNullable<ReturnType<Sight['pin']>>
  // The middle stays the middle.
  const down = (unit: number) => (unit - y - h / 2) * zoom + high / 2
  const [top, end] = [down(at.y - 0) - NEAR, down(at.y) + NEAR]
  const [from, to] = [Math.max(top, down(board.y) - PIN), Math.min(end, down(board.y + board.h) + PIN)]
  if (to - from > high) return down(at.y) - high / 2
  return from < 0 ? from : to > high ? to - high : 0
}
const middle = ({ x, y, w, h }: Region) => ({ x: x + w / 2, y: y + h / 2 })
/** How far the camera went from one to the other, in dp of the second. */
const went = (from: Region, to: Region) => ({
  x: (middle(to).x - middle(from).x) * to.zoom,
  y: (middle(to).y - middle(from).y) * to.zoom,
})
const near = (a: number, b: number, by = 1.5) => expect(a).toBeCloseTo(b, -Math.log10(2 * by))

describe.each(Object.entries(TOUCH))('on %s', (_, place) => {
  const looks: [look: string, letters: number][] = [
    ['as it opens', 1],
    ['moved and larger', 1],
    ['as it opens', 2],
  ]
  looks.push(['with nothing beside it', 1], ['with nothing beside it', 2])
  describe.each(looks)('%s, with letters %i times the usual', (look, letters) => {
    const isAlone = look === 'with nothing beside it'
    const ways = Object.entries(WAYS).filter(([way]) => !isAlone || !INSIDE.includes(way))
    it.each(ways)('a note begun by %s stays in sight', async (way, begin) => {
      await open(place, letters, noted(), isAlone ? { side: 'away' } : {})
      await VIEWS[look]()
      await begin()
      const before = sight.region
      // Where it was tapped: its pin may be cut there, but not once it was gone to.
      const isSeen = sight.isSeen(0)
      if (way.startsWith('a tap')) expect(isSeen).toBe(true)
      const asked = sight.asked.length
      await settle()
      expect(sight.asked.length - asked).toBe(1)
      const [field, begun] = [host.find('words')?.id, sight.region]
      expect(field).toBeDefined()
      if (isWide(place)) expect([has('over'), has('side')]).toEqual([isAlone, !isAlone])

      // The keyboard comes: at no moment is the place out of sight, and it is where it has to be.
      sight.lost = 0
      await keyboard(place, true)
      const typing = sight.region
      expect([sight.isSeen(), sight.lost]).toEqual([true, 0])
      near(typing.zoom, begun.zoom, 0.0005)
      near(asks(typing, typing.h * typing.zoom), 0)
      const across = went(before, typing)
      if (!isWide(place)) {
        // A phone has the screen as wide as it is, and the place in the middle, or near it at the ends of the screen.
        const { board, at } = sight.pin() as NonNullable<ReturnType<Sight['pin']>>
        near(typing.w, board.w + 32)
        const far = (at.y - middle(typing).y) * typing.zoom
        const isEnd = Math.min(at.y - board.y, board.y + board.h - at.y) * typing.zoom < 48
        near(far, 0, isEnd ? 48 : 1.5)
      } else if (isSeen) {
        // Not enlarged, not moved across, and down or up only by what the keyboard asks for.
        near(typing.zoom, before.zoom, 0.0005)
        near(across.x, 0)
        const least = asks(before, typing.h * typing.zoom)
        near(across.y, least, UNSEEN)
        if (!least) near(across.y, 0, UNSEEN)
      }

      // It goes, and nothing with it: then, and once there is a note or none.
      await host.type('words', 'Closer together')
      await keyboard(place, false)
      expect(host.find('words')?.id).toBe(field)
      const stays = () => {
        near(sight.region.zoom, typing.zoom, 0.0005)
        near(went(typing, sight.region).x, 0)
        near(went(typing, sight.region).y, 0)
      }
      stays()
      await host.press(way.startsWith('a tap') ? 'add' : 'cancel')
      await settle()
      expect(has('words')).toBe(false)
      stays()
    })
  })
})

describe.each([
  ['beside the panel', {}],
  ['with nothing beside it', { side: 'away' }],
])('a tap behind the zoom, %s', (_, storage) => {
  it.each(
    Object.entries(TOUCH).filter(([, place]) => isWide(place)),
  )('makes nothing larger, on %s', async (_, place) => {
    await open(place, 1, noted(), storage)
    await host.shortcut('0')
    await settle()
    // Every screen is small, and the lower ones end behind the zoom.
    for (const dp of [30, 50]) {
      await sight.enlarge(Math.min(1, 0.2 / sight.region.zoom))
      const { zoom, y, h } = sight.region
      const [last] = [...((host.prop('surface', 'boards') ?? []) as { y: number; h: number }[])].sort(
        (a, b) => b.y - a.y,
      )
      await sight.drag(0, (y + h - last.y - last.h / 2) * zoom + 16)
      await host.shortcut('n')
      const before = sight.region
      expect(before.zoom).toBeLessThan(0.25)
      await host.press('surface', ...sight.low(dp))
      await settle()
      near(sight.region.zoom, before.zoom, 0.0005)
      near(went(before, sight.region).x, 0)
      await keyboard(place, true)
      expect(sight.isSeen()).toBe(true)
      near(sight.region.zoom, before.zoom, 0.0005)
      await keyboard(place, false)
      await host.press('cancel')
      await host.press('stop')
      await settle()
    }
  })
})

describe('on a phone that lies down, where the keyboard leaves 70 dp under the bar', () => {
  const LOW: Place = { env: { windowClass: 'wide', width: 796, height: 350 }, page: 350, seen: 126 }
  const looks = [
    ['beside the panel', 1],
    ['beside the panel', 2],
    ['with nothing beside it', 1],
    ['with nothing beside it', 2],
  ] as const
  describe.each(looks)('%s, with letters %i times the usual', (look, letters) => {
    const isAlone = look === 'with nothing beside it'
    // Another place can't be tapped where the line is: “Go on” is “Answer it” there.
    const left = '“Go on” with words that wait'
    const ways = Object.entries(WAYS).filter(([way]) => way !== left && (!isAlone || !INSIDE.includes(way)))
    it.each(ways)('a note begun by %s has its place and all one writes with in sight', async (way, begin) => {
      await open(LOW, letters, noted(), isAlone ? { side: 'away' } : {})
      await begin()
      const before = sight.region
      const isSeen = sight.isSeen(0)
      await settle()
      const free = () => {
        // The line is at one end, and the place at the other.
        const [{ x, zoom }, pin] = [sight.region, sight.pin()]
        const at = ((pin?.at.x ?? 0) - x) * zoom
        const wide = Number(host.prop('over', 'width'))
        const isEnd = host.prop('stage', 'contentAlign') === 'bottomEnd'
        return isEnd ? 796 - wide - at : at - wide
      }
      expect(['over', 'side', 'strip', 'zoom'].map(has)).toEqual([true, false, false, false])
      sight.lost = 0
      await keyboard(LOW, true)
      expect([sight.isSeen(), sight.lost]).toEqual([true, 0])
      expect(free()).toBeGreaterThanOrEqual(14)
      if (isSeen) near(sight.region.zoom, before.zoom, 0.0005)
      const all = heights(host.tree() as Node, 796, LOW.seen, letters)
      // With the largest letters the bar leaves 1 dp less than they are tall: the line itself is whole.
      const least = letters < 2 ? 44 : 43
      expect([all.get('cancel'), all.get('add')]).toEqual([least, least])
      expect(all.get('words')).toBeGreaterThanOrEqual(20 * letters)
      const typing = sight.region
      await host.type('words', 'Closer together')
      await keyboard(LOW, false)
      await host.press(way.startsWith('a tap') ? 'add' : 'cancel')
      await settle()
      // What comes back makes nothing smaller. Up or down it is half of the zoom's room, and the end of the canvas.
      near(sight.region.zoom, typing.zoom, 0.0005)
      near(went(typing, sight.region).x, 0)
      near(went(typing, sight.region).y, 0, 28 + 14)
      if (has('stop')) await host.press('stop')
      // What was kept stays so.
      expect([has('words'), has('side')]).toEqual([false, !isAlone])
    })
  })
})

const same = (a: Region, b: Region) => {
  near(b.zoom, a.zoom, 0.0005)
  near(went(a, b).x, 0)
  near(went(a, b).y, 0)
}
const WIDE = Object.entries(TOUCH).filter(([, place]) => isWide(place))
const LYING = TOUCH['a tablet lying, 1280 × 800']

describe('the keyboard that was seen once', () => {
  it.each(WIDE)('asks for no more than it takes, and in one move, on %s', async (_, place) => {
    await open(place)
    await VIEWS['moved and larger']()
    await point()
    for (const [i, y] of [0.5, 0.03, 0.97, 0.2, 0.85].entries()) {
      const [before, from] = [sight.region, sight.asked.length]
      await tap(0.5, y)
      await settle()
      await keyboard(place, true)
      if (i) near(went(before, sight.region).y, asks(before, sight.region.h * sight.region.zoom))
      if (i) expect(sight.asked.length - from).toBe(1)
      await keyboard(place, false)
      await host.press('cancel')
      await settle()
    }
  })
  it('takes nothing where one types on another: then nothing moves', async () => {
    await open(LYING)
    await VIEWS['moved and larger']()
    await point()
    for (const [i, y] of [0.97, 0.03, 0.97].entries()) {
      const before = sight.region
      await tap(0.5, y)
      expect(sight.isSeen()).toBe(true)
      await settle()
      // Whatever the agent draws meanwhile.
      await changed(host, 'checkout')
      await host.tick(2000)
      await sight.rest()
      // The first time nobody knows.
      if (i) same(before, sight.region)
      await host.press('cancel')
    }
    // Until one comes after all.
    await tap(0.5, 0.97)
    await settle()
    await keyboard(LYING, true)
    expect(sight.isSeen()).toBe(true)
  })
})

/** The place is where it has to be over the keyboard before that comes, and in sight all the while. */
async function isReady(at: Place): Promise<void> {
  await settle()
  const { zoom } = sight.region
  near(asks(sight.region, sight.region.h * zoom - (at.page - at.seen)), 0, UNSEEN)
  sight.lost = 0
  await keyboard(at, true)
  expect([sight.isSeen(), sight.lost]).toEqual([true, 0])
  near(sight.region.zoom, zoom, 0.0005)
}
describe('what isn’t the keyboard’s', () => {
  it.each(WIDE)('a notice over the page before one writes is not as tall as a keyboard, on %s', async (_, place) => {
    await open(place)
    await VIEWS['moved and larger']()
    const less = { ...place, page: place.page - 90, seen: place.seen - 90 }
    await sight.page(less.page)
    await settle()
    await point()
    await tap(0.5, 0.97)
    await isReady(less)
    // Nor what goes with the notice, once the keyboard is known.
    await keyboard(less, false)
    await host.press('cancel')
    await sight.page(place.page)
    await settle()
    await tap(0.5, 0.97)
    await isReady(place)
  })
  it.each(WIDE)('a window that is split before one writes is a shorter page, on %s', async (_, place) => {
    await open(place)
    const page = Math.round(place.page * 0.75)
    const part = { ...place, env: { ...place.env, height: page }, page, seen: page - (place.page - place.seen) * 0.6 }
    await host.env({ height: page } as never)
    await sight.page(page)
    await settle()
    await point()
    await tap(0.5, 0.97)
    await settle()
    await keyboard(part, true)
    expect(sight.isSeen()).toBe(true)
    await keyboard(part, false)
    await host.press('cancel')
    await settle()
    // From then on it is known there.
    await tap(0.5, 0.9)
    await isReady(part)
  })
  it.each(WIDE)('one that is open when the canvas is takes nothing twice, on %s', async (_, place) => {
    // With a row of words over its keys: taller than anybody counts with.
    const high = place.seen - 20
    host = await app(noted(), { env: place.env as never })
    await host.mount('root')
    await host.tick(300)
    if (place.says) await host.env({ height: high } as never)
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    sight = new Sight(host, place.env.width, high)
    await sight.rest()
    await point()
    const before = sight.region
    await tap(0.5, 0.75)
    await settle()
    near(went(before, sight.region).y, asks(before, before.h * before.zoom))
    near(asks(sight.region, sight.region.h * sight.region.zoom), 0)
    // It was there all along: the next note has its room for one again.
    await host.tick(2000)
    await keyboard(place, false)
    await host.press('cancel')
    await settle()
    await tap(0.5, 0.97)
    await isReady(place)
  })
})

describe('while one writes', () => {
  it.each(Object.entries(TOUCH))('the app is left and comes back, on %s', async (_, place) => {
    await open(place)
    await point()
    await tap(0.5, 0.8)
    await host.type('words', 'Say until when')
    await settle()
    await keyboard(place, true)
    const [typing, asked, field] = [sight.region, sight.asked.length, host.find('words')?.id]
    // The keyboard goes with it, and the agent draws meanwhile.
    await host.env({ visible: false } as never)
    await keyboard(place, false)
    await host.tick(60_000)
    await changed(host, 'checkout')
    await host.env({ visible: true } as never)
    await settle()
    expect(sight.isSeen()).toBe(true)
    await keyboard(place, true)
    expect(sight.asked).toHaveLength(asked)
    same(typing, sight.region)
    expect([host.find('words')?.id, host.prop('words', 'value'), sight.isSeen()]).toEqual([
      field,
      'Say until when',
      true,
    ])
  })
  it.each(
    Object.entries(TOUCH),
  )('the person takes the surface elsewhere, and it stays there, on %s', async (_, place) => {
    await open(place)
    await point()
    await tap(0.5, 0.6)
    await settle()
    await keyboard(place, true)
    await sight.drag(-900, 40)
    const [seen, asked] = [sight.region, sight.asked.length]
    expect(sight.isSeen()).toBe(false)
    await settle()
    await keyboard(place, false)
    same(seen, sight.region)
    // Nor when the agent draws meanwhile.
    await changed(host, 'checkout')
    await settle()
    expect(sight.asked).toHaveLength(asked)
    // To write on: the place is there with the keyboard.
    await keyboard(place, true)
    expect(sight.isSeen()).toBe(true)
  })
  it.each(Object.entries(TOUCH))('another place is pointed at, over the keyboard, on %s', async (_, place) => {
    await open(place)
    await point()
    await tap(0.5, 0.5)
    await settle()
    await keyboard(place, true)
    const field = host.find('words')?.id
    for (const y of [0.9, 0.1]) {
      const [before, focused] = [sight.region, host.focusRequests.length]
      await tap(0.5, y)
      await settle()
      near(sight.region.zoom, before.zoom, 0.0005)
      near(asks(sight.region, sight.region.h * sight.region.zoom), 0)
      if (isWide(place)) near(went(before, sight.region).y, asks(before, before.h * before.zoom))
      // The same field, and the keyboard again if it was put away.
      expect(host.find('words')?.id).toBe(field)
      expect(host.focusRequests.slice(focused)).toEqual([{ node: field, focused: true }])
    }
  })
  it.each(Object.entries(TOUCH))('about all of it, the view keeps its size, on %s', async (_, place) => {
    await open(place)
    await point()
    const before = sight.region
    await host.press('whole')
    await settle()
    await keyboard(place, true)
    same(before, sight.region)
    await keyboard(place, false)
    same(before, sight.region)
  })
  it('a fold is closed and opened again', async () => {
    await open(fold)
    await point()
    await tap(0.9, 0.9)
    await host.type('words', 'Say until when')
    await settle()
    await keyboard(fold, true)
    for (const [place, isOpen] of [
      [phone, false],
      [fold, false],
      [phone, true],
      [fold, true],
    ] as const) {
      await host.env(place.env as never)
      await sight.page(isOpen ? place.seen : place.page, place.env.width)
      await settle()
      expect([sight.isSeen(), host.prop('words', 'value')]).toEqual([true, 'Say until when'])
      near(asks(sight.region, sight.region.h * sight.region.zoom), 0)
      const { zoom, w } = sight.region
      const board = sight.pin()?.board.w ?? 0
      if (place === phone) near(w, board + 32)
      // Opened, its screen is what one sees, not all of them.
      else expect(board / w).toBeGreaterThan(0.6)
      await keyboard(place, !isOpen)
      near(sight.region.zoom, zoom, 0.0005)
      await keyboard(place, isOpen)
      near(sight.region.zoom, zoom, 0.0005)
    }
  })
  it.each(Object.entries(TOUCH))('more screens are planned while the first ones are drawn, on %s', async (_, place) => {
    const w = only(checkout('born'))
    const last = w.canvases[0].scene.pop() as World['canvases'][0]['scene'][0]
    await open(place, 1, w)
    await host.shortcut('n')
    await tap(0.2, 0.5)
    await settle()
    for (const isOpen of [false, true]) {
      await keyboard(place, isOpen)
      const before = sight.region
      w.canvases[0].scene.push({ ...last, id: `${last.id}-${isOpen}`, x: last.x + (isOpen ? 1_000 : 0) })
      await changed(host, 'checkout')
      await settle()
      expect(host.prop('surface', 'boards')).toHaveLength(isOpen ? 5 : 4)
      same(before, sight.region)
      expect(sight.isSeen()).toBe(true)
    }
  })
})

describe('a note begun somewhere else', () => {
  it.each(Object.entries(TOUCH))('or before the app was closed is in sight, on %s', async (_, place) => {
    await open(place)
    await point()
    await host.press('surface', 'wide', 0.9, 0.9)
    await host.type('words', 'Wider')
    await settle()
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    host = await app(noted(), { env: place.env as never, storage })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    expect(host.prop('words', 'value')).toBe('Wider')
    // The very first look is at its screen.
    const board = (host.prop('surface', 'boards') as unknown as { id: string; x: number; w: number }[]).find(
      (one) => one.id === 'wide',
    )
    const first = host.prop('surface', 'view') as unknown as { boards?: string[]; x?: number }
    expect(first.boards ?? first.x).toEqual(isWide(place) ? ['wide'] : (board?.x ?? 0) - 16)
    sight = new Sight(host, place.env.width, place.page)
    await sight.rest()
    expect(sight.isSeen()).toBe(true)
    const { zoom } = sight.region
    await keyboard(place, true)
    expect(sight.isSeen()).toBe(true)
    near(sight.region.zoom, zoom, 0.0005)
    near(asks(sight.region, sight.region.h * sight.region.zoom), 0)
  })
  it('on the page that plays over it leaves the surface alone until one is back', async () => {
    const place = TOUCH['a fold, half open on a table']
    await open(place)
    await VIEWS['moved and larger']()
    const before = sight.region
    await host.press('surface', 'wide', 0.5, 0.5)
    await host.press('play')
    await host.tick(300)
    await host.type(host.findAll('words').slice(-1)[0].id, 'Say how long')
    await settle()
    // The keyboard takes from the page under it too.
    const { x, y, w, h, zoom } = before
    await host.region('surface', [x, y + h / 4, w, h / 2, zoom])
    await host.region('surface', [x, y, w, h, zoom])
    await sight.rest()
    expect(sight.asked).toEqual([])
    same(before, sight.region)
    await host.back()
    await settle()
    expect([host.prop('words', 'value'), sight.isSeen()]).toEqual(['Say how long', true])
    // Seen once, it is left where the person takes it, also when they come back from another page.
    await sight.drag(-900, 40)
    const [left, asked] = [sight.region, sight.asked.length]
    await host.press('play')
    await host.tick(300)
    expect(host.findAll('words')).toHaveLength(2)
    await host.back()
    await settle()
    expect(sight.asked).toHaveLength(asked)
    same(left, sight.region)
  })
  it('is large enough to be read when it is gone to from far away', async () => {
    const w = only(repair('draft'))
    w.canvases[0].drafts = [
      { ...checkout('draft').drafts[0], id: 'day', n: 1, board: 'unsure-phone', words: 'Which day' },
    ]
    await open(LYING, 1, w)
    await host.press('surface', 'repair-phone', 0.5, 0.5)
    await host.shortcut('0')
    await settle()
    await sight.enlarge(0.7)
    await sight.drag(0, 300)
    const small = sight.region.zoom
    expect(small).toBeLessThan(0.15)
    // One that is seen has its size.
    await point()
    await tap(0.5, 0.5)
    await settle()
    near(sight.region.zoom, small, 0.0005)
    await host.press('cancel')
    await sight.drag(0, 400)
    await host.press({ text: 'Which day' })
    expect(sight.isSeen()).toBe(false)
    await settle()
    expect(sight.isSeen()).toBe(true)
    near(sight.region.zoom, 0.25, 0.0005)
  })
})

describe('on a computer', () => {
  const computer: Place = { env: DESKTOP, page: 900, seen: 900 }
  it.each(
    Object.entries(WAYS).filter(([way]) => !way.includes('“Answer') && !way.includes('“Go on')),
  )('nothing moves for a note begun by %s', async (_, begin) => {
    await open(computer)
    await VIEWS['moved and larger']()
    const before = sight.region
    await begin()
    await settle()
    await host.type('words', 'Closer together')
    await host.press('add')
    await settle()
    expect(sight.asked).toEqual([])
    expect(sight.region).toEqual(before)
  })
  it.each(['“Answer it”', '“Go on” with words that wait'])('%s brings its screen when it isn’t seen', async (way) => {
    await open(computer)
    await WAYS[way]()
    await settle()
    expect(sight.isSeen()).toBe(true)
    const asked = sight.asked.length
    await host.press('cancel')
    await sight.enlarge(3)
    await sight.drag(-3000, -3000)
    await WAYS[way]()
    await settle()
    expect([sight.isSeen(), sight.asked.length > asked]).toEqual([true, true])
  })
})
