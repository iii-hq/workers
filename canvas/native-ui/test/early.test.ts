/**
 * The window changes while a canvas opens, which takes a while: it is read, its last round too, a slow phone draws it
 * and says late where it is, and it goes to what is new. At any moment of that it is seen as it opens in the window
 * there is then. Where the person took it, it stays.
 */
import { around, type Rect } from '@iii-dev/native-ui/surface'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, changed, FOLD, PHONE } from './fake'
import { Live, type Phone, Slow } from './live'
import type { Region, Window } from './sight'
import { type Canvas, checkout, loans, only, repair, type World } from './world'

let host: TestHost
let live: Live
let w: World
const close = () => {
  calm(host)
  host.dispose()
}
afterEach(close)

const OPEN: Window = { ...FOLD, height: 826 }
const TURNS: [turn: string, from: Window, to: Window][] = [
  ['folded', OPEN, PHONE],
  ['opened', PHONE, OPEN],
]
const PHONES = {
  'a quick phone': { builds: 0, hears: 0, sizes: 0 },
  'one that draws slowly': { builds: 300, hears: 0, sizes: 0 },
  'one that draws very slowly': { builds: 700, hears: 0, sizes: 0 },
  'one that draws slowly, and knows its size late': { builds: 200, hears: 0, sizes: 260 },
  'one whose script hears late': { builds: 60, hears: 200, sizes: 100 },
} satisfies Record<string, Phone>
type Name = keyof typeof PHONES
/** What is on it, how long it takes to be read, and how the panel is. `asks`: the last round changed no screen, and asks about one. `born`: all of it is shown. */
const CANVASES = {
  asks: { made: loans, reads: [60, 40], storage: {} },
  done: { made: () => repair('done'), reads: [200, 300], storage: { side: 'away' } },
  'done, read late': { made: loans, reads: [60, 740], storage: {} },
  born: { made: () => checkout('born'), reads: [60, 40], storage: {} },
} satisfies Record<string, { made: () => Canvas; reads: [canvas: number, round: number]; storage: object }>
type What = keyof typeof CANVASES

async function open(window: Window, what: What, name: Name): Promise<void> {
  const { made, reads, storage } = CANVASES[what]
  const canvas = made()
  const hold = new Slow({ 'canvas::get': reads[0], 'canvas::rounds::get': reads[1] })
  const env = { ...window, platform: 'android' }
  w = only(canvas)
  host = await app(w, { env: env as never, storage: storage as never, hold })
  await host.mount('canvas', { id: canvas.id } as never)
  live = new Live(host, window, PHONES[name], hold)
}
/** Long enough for all of it. */
const settle = () => live.pass(2400)

/** How far one is from the other: nothing where they are the same. */
const off = (a: Region, b: Region): string => {
  // A surface that isn't laid out has no place, and nothing is as far from it as from itself.
  if (![a, b].every((one) => Object.values(one).every(Number.isFinite) && one.zoom > 0 && one.w > 0 && one.h > 0))
    return 'not laid out'
  const larger = Math.round((b.zoom / a.zoom) * 100)
  if (Math.abs(larger - 100) > 2) return `${larger} % as large`
  const x = Math.round((b.x + b.w / 2 - a.x - a.w / 2) * b.zoom)
  const y = Math.round((b.y + b.h / 2 - a.y - a.h / 2) * b.zoom)
  return Math.max(Math.abs(x), Math.abs(y)) > 3 ? `${x}, ${y} dp off` : ''
}
/** All that is wrong, with the moment it is wrong at. */
async function at(moments: number[], from: Window, what: What, name: Name, look: (moment: number) => Promise<object>) {
  const wrong: string[] = []
  for (const moment of moments) {
    if (moment !== moments[0]) close()
    await open(from, what, name)
    await live.pass(moment)
    for (const [when, is] of Object.entries(await look(moment))) if (is) wrong.push(`${moment} ms, ${when}: ${is}`)
  }
  expect(wrong).toEqual([])
}
const every = (step: number, first = 0) =>
  Array.from({ length: Math.floor((1500 - first) / step) + 1 }, (_, i) => first + i * step)

const CASES = [
  ...(Object.keys(PHONES) as Name[]).map((name) => ['asks', name] as const),
  ['done', 'one that draws slowly'] as const,
  ['done', 'one whose script hears late'] as const,
  ['done, read late', 'one whose script hears late'] as const,
  ['born', 'one whose script hears late'] as const,
]

describe.each(TURNS)('a canvas that opens and is %s meanwhile', (_, from, to) => {
  /** Where it opens in either window when nothing happens. */
  const opens = async (what: What, name: Name) => {
    const seen: Region[] = []
    for (const window of [to, from]) {
      await open(window, what, name)
      await settle()
      seen.push(live.region)
      close()
    }
    return seen
  }
  it.each(CASES)('is where it opens there, at any moment: %s, on %s', async (what, name) => {
    const [there, here] = await opens(what, name)
    const isRead = Math.max(...CANVASES[what].reads) * 2
    await at(every(150), from, what, name, async (moment) => {
      live.turn(to)
      await settle()
      const is: Record<string, string> = { there: off(there, live.region) }
      // It begins there too, once all of it is read: nothing is seen to move.
      const begins = Math.round((live.begins / live.region.zoom) * 100)
      if (moment > isRead && !PHONES[name].sizes && Math.abs(begins - 100) > 3) is.begins = `${begins} % as large`
      live.turn(from)
      await settle()
      return { ...is, back: off(here, live.region) }
    })
  })
  it.each(CASES.slice(1))('and also when it is turned three times: %s, on %s', async (what, name) => {
    const [there] = await opens(what, name)
    await at(every(300), from, what, name, async () => {
      for (const [window, ms] of [
        [to, 240],
        [from, 180],
        [to, 2400],
      ] as const) {
        live.turn(window)
        await live.pass(ms)
      }
      return { there: off(there, live.region) }
    })
  })
  // The last one is as small on a phone as no larger window can have it.
  it.each(CASES.slice(1, -1))('stays where the person took it on its way: %s, on %s', async (what, name) => {
    let stayed = 0
    await at(every(300, 300), from, what, name, async () => {
      while (!live.isThere) await live.pass(100)
      await live.drag(-90, -60)
      const asked = live.asked.length
      await live.pass(1200)
      // It goes to what is new all the same.
      if (live.asked.length > asked) return {}
      stayed++
      const before = live.region
      live.turn(to)
      await live.pass(1600)
      const there = off(before, live.region)
      // And from there.
      await live.drag(70, 80)
      await live.pass(1200)
      const after = live.region
      live.turn(from)
      await settle()
      return { there, back: off(after, live.region) }
    })
    expect(stayed).toBeGreaterThan(1)
  })
  it('stays as far as the person made it, all of it in sight', async () => {
    await open(from, 'done', 'a quick phone')
    await settle()
    // Both windows can have it as far away as this.
    await live.enlarge(0.06 / live.region.zoom)
    const { x, y, w, h, zoom } = live.region
    const all = around((host.prop('surface', 'boards') ?? []) as unknown as Rect[]) as Rect
    await live.drag((x + w / 2 - all.x - all.w / 2) * zoom, (y + h / 2 - all.y - all.h / 2) * zoom)
    await live.pass(600)
    const before = live.region
    expect(before.x < all.x && before.y < all.y && before.h > all.h).toBe(true)
    live.turn(to)
    await settle()
    expect(off(before, live.region)).toBe('')
  })
})

describe('all of it is shown, and the person makes it smaller by hand, with all of it still in sight', () => {
  const NAMES = Object.keys(PHONES) as Name[]
  const smaller = async () => {
    await live.enlarge(0.01)
    await live.pass(900)
    const { region } = live
    const all = around((host.prop('surface', 'boards') ?? []) as unknown as Rect[]) as Rect
    const [right, end] = [region.x + region.w, region.y + region.h]
    expect([region.x < all.x, region.y < all.y, right > all.x + all.w, end > all.y + all.h]).toEqual(
      Array(4).fill(true),
    )
    return region
  }
  it.each(NAMES)('that stays when it is folded, on %s', async (name) => {
    await open(OPEN, 'born', name)
    await settle()
    const by = await smaller()
    live.turn(PHONE)
    await settle()
    expect(off(by, live.region)).toBe('')
  })
  it.each(NAMES)('and also on its way to a screen that is new, on %s', async (name) => {
    await open(OPEN, 'born', name)
    await settle()
    const asked = live.asked.length
    w.canvases[0] = checkout('drawn')
    await changed(host, 'checkout')
    while (live.asked.length === asked) await live.pass(20)
    expect(live.asked.at(-1)).not.toEqual({ all: true })
    await live.pass(160)
    const by = await smaller()
    live.turn(PHONE)
    await settle()
    expect(off(by, live.region)).toBe('')
  })
})
