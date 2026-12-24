/** A keyboard takes a part of the page and changes nothing of how it is laid out: the field that called for it stays. */
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Box, laidOut } from '../src/model/box'
import { app, DESK, FOLD, tagged, type Worker, worker } from './fake'
import { asked, asking, feed, mended, withHands } from './hands'
import { giveInside, inside, SECRET } from './inside'
import { answerSaid, LOGS, show } from './logs'
import { type Json, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const IPHONE = { platform: 'ios', windowClass: 'compact', width: 390, height: 763 } as const
const IPAD = { platform: 'ipados', windowClass: 'wide', width: 1194, height: 834 } as const
const there = (tag: string) => tagged(host, tag).length > 0
const field = (tag: string) => host.find(tag).id

/** Apple's keyboard: there while the field that has the focus is, over so much of the page, which gets lower for it. */
function apple(high: number, first: 'field' | 'page' = 'field') {
  let at: { id: number; high: number } | null = null
  const seen = new Set<number>()
  let ups = 0
  const up = async (id: number) => {
    const full = Number(host.envState.height)
    at = { id, high: full }
    ups++
    const says = () => host.emit(id, 'focus', [true])
    if (first === 'field') await says()
    await host.env({ height: full - high })
    // The other way round it may be the page that is told first, and by then the field is gone.
    if (first === 'page' && host.findAll({ type: 'TextField' }).some((n) => n.id === id)) await says()
  }
  return {
    ups: () => ups,
    /** The person taps a field. */
    tap: (tag: string) => up(field(tag)),
    /** What the device does by itself, for as long as something moves. */
    async goes() {
      for (let i = 0; i < 12; i++) {
        const fields = host.findAll({ type: 'TextField' })
        const now = at
        if (now && !fields.some((n) => n.id === now.id)) {
          at = null
          await host.env({ height: now.high })
          continue
        }
        const next = fields.find((n) => n.props?.autofocus && !seen.has(n.id))
        if (!next) return
        seen.add(next.id)
        await up(next.id)
      }
    },
  }
}
const open = async (w: Worker, page: string, params: Json, env: Record<string, unknown>) => {
  host = await app(w, { env })
  await host.mount(page, params as never)
  await host.tick(500)
}
const question = (env: Record<string, unknown>) => {
  const row = asking()
  const w = withHands(worker(mended(false)), () => [row], { feed: () => feed([asked()]) })
  return open(w, 'agent', { id: row.id as string }, env)
}
const NAME = 'CHAT_WEBHOOK_SECRET'
const waits = async (env: Record<string, unknown>) => {
  await open(giveInside(worker(world()), inside()), 'deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }, env)
  if (there(`type:${NAME}`)) await host.press(`type:${NAME}`)
  await host.tick(100)
}
/** What the app draws again as the page gets lower or higher. */
const redrawn = async (height: number) => {
  const was = host.messages.length
  await host.env({ height })
  return host.messages.length - was
}

describe('an answer in one’s own words, on an iPhone', () => {
  it.each(['field', 'page'] as const)('has its keyboard once, whether the %s says it first', async (first) => {
    await question(IPHONE)
    const keys = apple(336, first)
    await host.press('write:0')
    await keys.goes()
    expect([keys.ups(), there('own:0'), there('foot')]).toEqual([1, true, false])
    const id = field('own:0')
    await host.type('own:0', 'Keep the last hundred')
    await host.tick(5000)
    expect([field('own:0'), host.prop('own:0', 'value')]).toEqual([id, 'Keep the last hundred'])
    // Neither as it comes nor as it goes is the page drawn again.
    expect([await redrawn(763), await redrawn(427), await redrawn(763)]).toEqual([0, 0, 0])
  })
  it('gives the foot back to what stood there, also while the keyboard still goes', async () => {
    await question(IPHONE)
    const keys = apple(336)
    await host.press('write:0')
    await keys.goes()
    await host.type('own:0', 'Keep the last hundred')
    await host.press('own-done')
    expect([there('own:0'), there('foot')]).toEqual([false, true])
    const foot = field('foot')
    await host.tick(300)
    await keys.goes()
    expect([host.envState.height, field('foot'), keys.ups()]).toEqual([763, foot, 1])
    expect(host.prop('own-said:0', 'text')).toBe('Keep the last hundred')
  })
  it('stays as it was typed while the phone is turned and back, and opens no keyboard by itself', async () => {
    await question(IPHONE)
    const keys = apple(336)
    await host.press('write:0')
    await keys.goes()
    await host.type('own:0', 'Keep the last hundred')
    // On its side there is no foot to type in: the question’s own card has the field.
    await host.env({ width: 734, height: 160 })
    await host.env({ height: 372 })
    expect(host.prop('own:0', 'value')).toBe('Keep the last hundred')
    await host.env({ width: 390, height: 763 })
    await keys.goes()
    expect([host.prop('own:0', 'value'), keys.ups()]).toEqual(['Keep the last hundred', 1])
  })
  it('is upright again at once when it is turned with its keyboard', async () => {
    await question({ ...IPHONE, windowClass: 'wide', width: 734, height: 372 })
    const keys = apple(212)
    await keys.tap('own:0')
    await host.type('own:0', 'Keep the last hundred')
    // Upright, with a keyboard: higher than it was, and still not all of it.
    await host.env({ windowClass: 'compact', width: 390, height: 427 })
    expect([there('write:0'), host.prop('own-said:0', 'text')]).toEqual([true, 'Keep the last hundred'])
  })
})

/** An environment’s own pages, with all that a worker of now can. */
const whole = () => {
  const w = giveInside(worker(world(), { without: new Set() }), inside())
  Object.assign(w.more, LOGS, { 'iii-cloud::logs::said': (p: unknown) => answerSaid(p as Json) })
  return w
}
describe('each field of a desk, on an iPad on its side', () => {
  const FIELDS: [string, string, string, () => Promise<void>][] = [
    [
      'a value',
      'value-field',
      'made-up',
      async () => {
        await open(whole(), 'values', { id: 'supp-prod' }, IPAD)
        if (there('missing-one')) await host.press('missing-one')
      },
    ],
    [
      'a setting',
      'word',
      'pnpm build:all',
      async () => {
        await open(whole(), 'settings', { id: 'cour-prod' }, IPAD)
        await host.select('sentence:0', 'build' as never)
      },
    ],
    [
      'the words the log is searched for',
      'search-field',
      'parcels',
      async () => {
        await open(whole(), 'logs', { id: 'cour-prod' }, IPAD)
        await show(host, 'Every line')
        await host.tick(1500)
      },
    ],
  ]
  it.each(FIELDS)('is the same one all along: %s', async (_, tag, text, get) => {
    await get()
    const [id, tabs] = [field(tag), field('tabs')]
    const drawn = JSON.stringify(host.tree()).length
    await apple(414).tap(tag)
    // Only the hours over the lines of the log give way: `the lines of the log`, below.
    expect([host.envState.height, JSON.stringify(host.tree()).length === drawn]).toEqual([420, tag !== 'search-field'])
    await host.type(tag, text)
    await host.tick(2000)
    await host.env({ height: 834 })
    await host.tick(2000)
    expect([field(tag), field('tabs'), host.prop(tag, 'value')]).toEqual([id, tabs, text])
  })
})

describe('a value a version waits for, on an iPad on its side', () => {
  it('is typed where it began: the page is a desk’s all along', async () => {
    await waits(IPAD)
    const keys = apple(414)
    const id = field(`field:${NAME}`)
    await keys.tap(`field:${NAME}`)
    await host.type(`field:${NAME}`, SECRET)
    await host.tick(5000)
    expect([host.envState.height, field(`field:${NAME}`)]).toEqual([420, id])
    expect(host.prop(`field:${NAME}`, 'value')).toBe(SECRET)
    expect([await redrawn(834), await redrawn(420), await redrawn(834)]).toEqual([0, 0, 0])
    expect(field(`field:${NAME}`)).toBe(id)
  })
  it('stays as it was typed while the iPad is turned', async () => {
    await waits(IPAD)
    const keys = apple(414)
    await keys.tap(`field:${NAME}`)
    await host.type(`field:${NAME}`, SECRET)
    await host.env({ width: 834, height: 780 })
    await host.env({ width: 1194, height: 420 })
    expect(host.prop(`field:${NAME}`, 'value')).toBe(SECRET)
    const id = field(`field:${NAME}`)
    await host.env({ height: 834 })
    expect(field(`field:${NAME}`)).toBe(id)
  })
})

describe('a window that really is low', () => {
  const LOWER = { height: 420 }
  it('is laid out for that after a moment where a keyboard may come, and at once on a computer', async () => {
    await question({ ...FOLD, platform: 'android', windowClass: 'compact', width: 412 })
    expect(there('write:0')).toBe(true)
    await host.env(LOWER)
    await host.tick(900)
    expect(there('write:0')).toBe(true)
    await host.tick(200)
    expect([there('write:0'), there('own:0')]).toEqual([false, true])
    host.dispose()
    await question({ ...DESK, platform: 'macos', windowClass: 'compact', width: 412 })
    expect(there('write:0')).toBe(true)
    await host.env(LOWER)
    expect([there('write:0'), there('own:0')]).toEqual([false, true])
  })
})

describe('the box a page is laid out for', () => {
  const box = (width: number, height: number): Box => ({ width, height })
  it.each<[string, Box, Box, boolean, boolean, Box]>([
    ['the first there is', box(0, 0), box(390, 763), false, false, box(390, 763)],
    ['a keyboard', box(390, 763), box(390, 427), true, false, box(390, 763)],
    ['one whose field didn’t say so yet', box(390, 763), box(390, 427), false, false, box(390, 763)],
    ['a window that got lower and stands', box(390, 763), box(390, 427), false, true, box(390, 427)],
    ['the keyboard gone', box(390, 763), box(390, 763), false, false, box(390, 763)],
    ['a window that got higher', box(390, 427), box(390, 763), true, false, box(390, 763)],
    ['turned', box(390, 763), box(734, 372), false, false, box(734, 372)],
    ['a phone turned with its keyboard', box(390, 763), box(734, 160), true, false, box(734, 390)],
    ['and back', box(734, 390), box(390, 427), true, false, box(390, 734)],
    ['a tablet turned with its keyboard', box(834, 1130), box(1194, 420), true, false, box(1194, 834)],
    ['a tablet’s window made narrower with it', box(1194, 834), box(700, 420), true, false, box(700, 834)],
  ])('is %s', (_, was, is, typing, stands, then) => {
    expect(laidOut(was, is, typing, stands)).toEqual(then)
  })
})

it('no page asks the app itself how high it is, nor has a field that doesn’t say when it is typed in', () => {
  const src = join(import.meta.dirname, '../src')
  const own = readdirSync(src, { recursive: true, encoding: 'utf8' })
    .filter((name) => /\.tsx?$/.test(name))
    .filter((name) => /env\.height|<TextField/.test(readFileSync(join(src, name), 'utf8')))
  expect(own).toEqual(['ui/field.tsx'])
})

describe('the lines of the log', () => {
  const HOURS = ['hours-above', 'standing', 'voices']
  const stands = async (env: Json) => {
    await open(whole(), 'logs', { id: 'cour-prod' }, env)
    await show(host, 'Every line')
    await host.tick(1500)
  }
  // Only Apple's says that the page got lower: an Android tablet's stands over it, and nothing tells.
  it.each([
    ['a foldable', { ...FOLD, platform: 'android', height: 768 }],
    ['a tablet on its side', { ...IPAD, platform: 'android' }],
    ['an iPad on its side', IPAD],
  ] as const)('have what is left of %s while one searches them', async (_, env) => {
    await stands(env)
    expect(HOURS.map(there)).toEqual([true, true, true])
    const search = field('search-field')
    await host.emit(search, 'focus', [true])
    await host.tick(2000)
    expect([...HOURS.map(there), field('search-field') === search]).toEqual([false, false, false, true])
    await host.emit(search, 'focus', [false])
    await host.tick(2000)
    expect(HOURS.map(there)).toEqual([true, true, true])
  })
  it.each([
    ['a tablet held upright', { ...IPAD, width: 834, height: 1130 }],
    ['a computer, whose keyboard is on the desk', { ...DESK, platform: 'macos' }],
  ] as const)('leave the hours where they are on %s', async (_, env) => {
    await stands(env)
    await host.emit(field('search-field'), 'focus', [true])
    await host.tick(2000)
    expect(HOURS.map(there)).toEqual([true, true, true])
  })
})
