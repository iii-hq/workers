/**
 * A fold is closed and opened, a window gets narrower and wider: the canvas has another surface then, or the same one
 * with another size. What one sees is still what one saw. What was gone to is seen as a whole for the new size, and
 * where the person went on from there the middle stays the middle, and as large.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, DESKTOP, FOLD, PHONE } from './fake'
import { ORDERS, type Order, type Region, Sight, type Window } from './sight'
import { checkout, only, repair, type Stage } from './world'

let host: TestHost
let sight: Sight
afterEach(() => {
  calm(host)
  host.dispose()
})
type Env = Window & { platform?: string }
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const settle = async () => {
  await host.settle()
  await host.tick(600)
  await sight.rest()
}
const press = async (tag: string) => {
  await host.press(tag)
  await settle()
}
/** The canvas of the other tests at one of its stages, or one with a line for each moment, which no window has whole. */
type What = Stage | 'lines' | 'lines, done'
async function open(env: Env, what: What, storage: object): Promise<void> {
  const isLines = what === 'lines' || what === 'lines, done'
  const canvas = isLines ? repair(what === 'lines' ? 'draft' : 'done') : checkout(what)
  host = await app(only(canvas), { env: env as never, storage: storage as never })
  await host.mount('canvas', { id: canvas.id } as never)
  await host.tick(300)
  sight = new Sight(host, env.width, env.height)
  sight.takes = 450
  await sight.rest()
}
/** `less`: what the host keeps of the window's width for itself, and says nothing of. */
const become = async (env: Env, order: Order = 'the window', less = 0) => {
  sight.begins = 0
  await sight.window(env, order, less)
  await settle()
}
const middle = ({ x, y, w, h }: Region) => ({ x: x + w / 2, y: y + h / 2 })
const same = (what: string, a: Region, b: Region) => {
  const far = [middle(b).x - middle(a).x, middle(b).y - middle(a).y].map((by) => Math.round(Math.abs(by * b.zoom) / 3))
  expect([what, Math.round((b.zoom / a.zoom) * 100), ...far]).toEqual([what, 100, 0, 0])
}

/** Every screen is in sight. */
const isAll = ({ x, y, w, h }: Region) =>
  ((host.prop('surface', 'boards') ?? []) as unknown as Region[]).every(
    (b) => b.x >= x && b.y >= y && b.x + b.w <= x + w && b.y + b.h <= y + h,
  )

/** The panel goes, or comes back: a phone has other ways to it. */
const panel = async () => press(['put-away', 'close-panel', 'told'].find(has) as string)

const byHand = async () => {
  await sight.enlarge(1.4)
  await sight.drag(-150, -90)
}
const note =
  (then: () => Promise<unknown>, x = 0.5, y = 0.5) =>
  async () => {
    await byHand()
    await host.shortcut('n')
    await host.press('surface', ...sight.nearest(x, y))
    await host.type('words', 'Smaller')
    await settle()
    await then()
    await settle()
    await host.shortcut('escape').catch(() => undefined)
    if (has('stop')) await press('stop')
  }
/** Every way to somewhere. `whole`: it is gone to as a whole, for whatever size there is. */
const WAYS: [way: string, what: What, whole: boolean, go: () => Promise<unknown>][] = [
  ['as it opens', 'draft', true, async () => {}],
  ['as it opens on what is new', 'done', true, async () => {}],
  ['as it opens, larger than any window', 'lines', true, async () => {}],
  ['as it opens on what is new, larger than any window', 'lines, done', true, async () => {}],
  ['as it opens, once the panel is another way', 'lines', true, async () => panel()],
  ['as it opens on what is new, once the panel is another way', 'lines, done', true, async () => panel()],
  [
    'as it opens, with a screen chosen that is there',
    'lines, done',
    true,
    async () => {
      await host.press('surface', ...sight.nearest(0.5, 0.4))
    },
  ],
  ['moved with a finger', 'draft', false, async () => sight.drag(-150, -90)],
  ['made larger with two', 'draft', false, byHand],
  ['a screen that is chosen', 'draft', true, async () => host.select('surface', 'pay')],
  [
    'a screen that is chosen, once it was moved',
    'draft',
    false,
    async () => {
      await byHand()
      await host.select('surface', 'pay')
    },
  ],
  ['a section', 'draft', true, async () => host.select('surface', sectionOf())],
  [
    'a section, and then moved',
    'draft',
    false,
    async () => {
      await host.select('surface', sectionOf())
      await settle()
      await byHand()
    },
  ],
  [
    'all of it, with the key',
    'draft',
    false,
    async () => {
      await host.shortcut('0')
      await settle()
      await byHand()
    },
  ],
  ['the next answer', 'done', true, async () => has('next') && press('next')],
  ['an earlier round', 'calm', true, async () => has('round-1') && press('round-1')],
  ['a note that was left', 'draft', false, note(() => host.press('cancel'))],
  ['a note that was added', 'draft', false, note(() => host.press('add'))],
  ['a note at the edge that was left', 'draft', false, note(() => host.press('cancel'), 0.98, 0.97)],
  [
    'a note that isn’t sent, changed and left',
    'draft',
    false,
    async () => {
      await byHand()
      await host.open('surface', checkout('draft').drafts[1].id)
      await settle()
      await host.press('cancel')
    },
  ],
  ['Larger', 'draft', false, async () => has('zoom-in') && press('zoom-in')],
  [
    'Larger, once it was moved',
    'draft',
    false,
    async () => {
      await byHand()
      if (has('zoom-in')) await press('zoom-in')
    },
  ],
  [
    'Smaller, twice',
    'draft',
    false,
    async () => {
      if (has('zoom-out')) await press('zoom-out')
      if (has('zoom-out')) await press('zoom-out')
    },
  ],
  ['Fit', 'draft', true, async () => has('zoom-all') && press('zoom-all')],
  [
    'Fit, and then Larger',
    'draft',
    false,
    async () => {
      if (has('zoom-all')) await press('zoom-all')
      if (has('zoom-in')) await press('zoom-in')
    },
  ],
]
const sectionOf = () =>
  ((host.prop('surface', 'labels') ?? []) as { id?: string }[]).find((one) => one.id?.startsWith('section '))
    ?.id as string

const OPEN: Env = { ...FOLD, height: 826 } as Env
const TABLET: Env = { windowClass: 'wide', width: 1280, height: 776, platform: 'android' }
const IPAD: Env = { windowClass: 'wide', width: 1194, height: 810, platform: 'ipados' }
const WINDOW: Env = { ...DESKTOP } as Env
const TURNS: [turn: string, from: Env, to: Env][] = [
  ['a fold that is closed and opened', OPEN, PHONE],
  ['a phone that is opened and closed', PHONE, OPEN],
  ['a tablet turned', TABLET, { ...TABLET, width: 800, height: 1256 }],
  ['a tablet with another app beside it', IPAD, { ...IPAD, windowClass: 'compact', width: 507 }],
  ['a window made narrow', WINDOW, { ...WINDOW, windowClass: 'compact', width: 600 }],
  ['a window made smaller', WINDOW, { ...WINDOW, width: 1100, height: 700 }],
]
export function folded(storage: object): void {
  describe.each(TURNS)('%s', (turn, from, to) => {
    // The other windows change as these do: the two that differ most are enough.
    const orders = turn.includes('fold') || turn.includes('phone') ? ORDERS : (['the window', 'surface, late'] as const)
    describe.each(orders)('heard in this order: %s', (order) => {
      it.each(WAYS)('has what was seen: %s', async (way, what, whole, go) => {
        await open(from, what, storage)
        const first = sight.region
        await go()
        await settle()
        const before = sight.region
        await become(to, order)
        // A phone has no Larger and no Fit: where nobody went anywhere it is the first look, for the size there is.
        if (!whole && `${Object.values(first)}` !== `${Object.values(before)}`) same('there', before, sight.region)
        // Seen from far only where it was.
        else if (!isAll(before)) expect(isAll(sight.region)).toBe(false)
        const there = sight.region
        await become(from, order)
        same('and back', before, sight.region)
        // It begins there: nothing is seen to move.
        if (sight.begins && order === 'the window') expect(Math.abs(sight.begins / before.zoom - 1)).toBeLessThan(0.03)
        // Twice is as once.
        await become(to, order)
        same('there again', there, sight.region)
        await become(from, order)
        same('and again', before, sight.region)
        if (!way.startsWith('as it opens') || way.endsWith('chosen that is there')) return
        // What it opened with is what it opens with there.
        const storageThen = Object.fromEntries(host.storage)
        calm(host)
        host.dispose()
        await open(to, what, storageThen)
        same('as it opens there', sight.region, there)
      })
    })
  })
  it('is as large on a window that has less room than it says', async () => {
    await open(OPEN, 'draft', storage)
    await byHand()
    const before = sight.region
    await become(PHONE, 'the window', 40)
    same('there', before, sight.region)
    await become(OPEN)
    same('and back', before, sight.region)
  })
  it.each(
    WAYS.filter(([, , whole]) => !whole),
  )('the panel comes and goes, and it is as large: %s', async (_, stage, __, go) => {
    for (const env of [OPEN, TABLET, WINDOW]) {
      await open(env, stage, storage)
      await go()
      await settle()
      const before = sight.region
      const isWhole = isAll(before)
      for (const turn of ['once', 'twice']) {
        await press('put-away')
        // All of it stays all of it, as large as there is room for.
        if (isWhole) expect([turn, isAll(sight.region)]).toEqual([turn, true])
        else same(turn, before, sight.region)
      }
      calm(host)
      host.dispose()
    }
    await open(OPEN, stage, storage)
  })
  // What is told late, and what the person does meanwhile.
  it.each([
    0, 200,
  ])('hears %i ms late where the surface was before it was asked, and goes with the window', async (late) => {
    const seen: Region[] = []
    for (const isLate of [false, true]) {
      host = await app(only(repair('done')), { env: OPEN as never, storage: storage as never })
      await host.mount('canvas', { id: 'repair' } as never)
      sight = new Sight(host, OPEN.width, OPEN.height)
      sight.takes = 450
      if (isLate) {
        await host.tick(late)
        await sight.before()
      }
      await settle()
      await panel()
      seen.push(sight.region)
      calm(host)
      if (!isLate) host.dispose()
    }
    same('hidden', seen[0], seen[1])
  })
  it('stays where the person took it on its way to somewhere', async () => {
    await open(OPEN, 'draft', storage)
    await byHand()
    await host.shortcut('0')
    sight.hear()
    await host.tick(200)
    await sight.drag(-150, -90)
    const before = sight.region
    await become(PHONE)
    same('there', before, sight.region)
    await become(OPEN)
    same('and back', before, sight.region)
  })
  it.each([
    ['Larger', async () => host.press('zoom-in')],
    [
      'Larger, twice',
      async () => {
        await host.press('zoom-in')
        await host.press('zoom-in')
      },
    ],
    ['Smaller', async () => host.press('zoom-out')],
    ['Fit', async () => host.press('zoom-all')],
    ['a section', async () => host.select('surface', sectionOf())],
    ['a round that is read', async () => has('round-1') && host.press('round-1')],
    [
      'a note at the edge',
      async () => {
        await host.shortcut('n')
        await host.press('surface', ...sight.nearest(0.98, 0.97))
      },
    ],
    [
      'a note at the edge that was left',
      async () => {
        await host.shortcut('n')
        await host.press('surface', ...sight.nearest(0.98, 0.97))
        await host.press('cancel')
        if (has('stop')) await host.press('stop')
      },
    ],
  ])('is folded before it says that it is there: %s', async (_, go) => {
    const [there, back]: Region[][] = [[], []]
    for (const how of ['there', 'not yet', 'says where it was']) {
      await open(OPEN, 'draft', storage)
      await byHand()
      await go()
      if (how === 'there') await settle()
      if (how === 'says where it was') await sight.still()
      await become(PHONE)
      there.push(sight.region)
      same(`folded, ${how}`, there[0], sight.region)
      await become(OPEN)
      back.push(sight.region)
      same(`opened, ${how}`, back[0], sight.region)
      if (how === 'says where it was') continue
      calm(host)
      host.dispose()
    }
  })
  it('is opened on its way to a place of a screen, which a phone has as wide as it is', async () => {
    const there: Region[] = []
    for (const isThere of [true, false]) {
      await open(PHONE, 'draft', storage)
      if (has('note')) await host.press('note')
      else await host.shortcut('n')
      await host.press('surface', 'pay', 0.5, 0.5)
      await host.press('cancel')
      if (isThere) await settle()
      await become(OPEN)
      there.push(sight.region)
      if (!isThere) continue
      calm(host)
      host.dispose()
    }
    same('opened', there[0], there[1])
  })
  it('is folded and opened before any surface says where it is', async () => {
    await open(OPEN, 'draft', storage)
    await byHand()
    const before = sight.region
    for (let turn = 0; turn < 2; turn++) {
      await host.env(PHONE as never)
      await host.env(OPEN as never)
    }
    await settle()
    same('opened', before, sight.region)
  })
}
