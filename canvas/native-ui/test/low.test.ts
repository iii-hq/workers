/**
 * Writing on a touch screen where the notes stand beside the canvas: the keyboard takes about half of the page, and what
 * one writes with is whole on what is left, however large the letters are.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, DESKTOP, FOLD, PHONE, words } from './fake'
import { heights, type Node } from './letters'
import { checkout, only, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const text = (tag: string) => host.prop(tag, 'text')
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)

/** A page, and how much of it is seen while the keyboard is open: a tablet's takes half of the screen. */
type Place = [where: string, env: { width: number; height: number }, seen: number]
const tablet = (width: number, height: number, platform = 'ipados'): Place => [
  `a tablet of ${width} × ${height}`,
  { windowClass: 'wide', width, height: height - 24, platform } as never,
  height / 2 - 24,
]
const TOUCH: Place[] = [
  ['a fold', { ...FOLD, height: 826 }, 506],
  tablet(1024, 1366),
  tablet(1366, 1024),
  tablet(834, 1194),
  tablet(1194, 834),
  tablet(1280, 800, 'android'),
]
const LONG = 'Should the address be asked before the payment, or only once one knows what the delivery costs? '.repeat(
  9,
)

function noted(n: number, asks?: string): World {
  const w = only({ ...checkout('done'), seen: 4 })
  const [first] = checkout('draft').drafts
  w.canvases[0].drafts = Array.from({ length: n }, (_, i) => ({ ...first, id: `d${i}`, n: i + 1 }))
  if (asks) Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'asked', question: asks })
  return w
}
async function open(w: World, env: object, page = 'canvas', params: object = {}): Promise<void> {
  host = await app(w, { env })
  await host.mount(page, { id: 'checkout', ...params } as never)
  await host.tick(300)
}
const write = async (said: string) => {
  if (has('add-note')) await host.press('add-note')
  await host.press('surface', 'pay', 0.6, 0.6)
  await host.type('words', said)
}

/** What one writes with is whole in what is seen, and the panel has room for all of it. */
function isWhole(env: { width: number }, seen: number, asked: string): void {
  for (const times of [1, 1.6, 2]) {
    const all = heights(host.tree() as Node, env.width, seen, times)
    expect([times, ...[...all.keys()].filter((tag) => tag.startsWith('cut '))]).toEqual([times])
    expect([times, all.get('cancel'), all.get('add')]).toEqual([times, 44, 44])
    const field = Number(host.prop('words', 'lines')) * 20 * times + 24
    expect(all.get('words')).toBeGreaterThanOrEqual(Math.round(field))
    expect(text('asked')).toBe(asked)
    // Of a long question there are two lines at least, and the rest scrolls.
    const lines = asked.length > 60 ? 2 : 1
    expect(all.get('low-asked') ?? all.get('asked') ?? 0).toBeGreaterThanOrEqual(lines * 20 * times)
    const [low, side] = [all.get('writing-low') ?? 0, all.get('side') ?? 0]
    const bar = Math.max(56, 33.5 * times)
    expect(low + side + 1 + bar).toBeLessThanOrEqual(seen + 1)
  }
}

describe.each(TOUCH)('beside a canvas on %s', (_, env, seen) => {
  it.each([0, 1, 12])('a note is written over the keyboard, after %i others', async (n) => {
    await open(noted(n), env)
    expect(has('side-end')).toBe(true)
    await write('Closed days should look closed')
    // In place of the agent and of what sends the others.
    expect([has('side-end'), has('send'), has('writing-low')]).toEqual([false, false, true])
    isWhole(env, seen, 'What should change here?')
    // The others are still there, over it.
    expect(host.findAll('side')[0] && words(host)).toContain('Notes for round 5')

    // A host may say that the page is shorter now: it is the same field.
    const [field, begins] = [host.find('words')?.id, has('beginnings')]
    await host.env({ height: seen } as never)
    await host.tick(300)
    expect([host.find('words')?.id, has('beginnings')]).toEqual([field, begins])
    isWhole(env, seen, 'What should change here?')
    await host.env({ height: env.height } as never)

    await host.press('add')
    await host.settle()
    await host.tick(300)
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Closed days should look closed' })
    expect([has('side-end'), has('writing-low'), text('send')]).toEqual([
      true,
      false,
      n === 0 ? 'Send 1 note' : expect.stringMatching(/^Send/),
    ])
  })
  it.skipIf((env as { platform?: string }).platform === 'ipados').each([500, 3000])(
    'and %i letters scroll in the field: its buttons stay where they were',
    async (n) => {
      await open(noted(1), env)
      await write('Closed')
      const lines = host.prop('words', 'lines')
      await host.type('words', 'Closed days should look closed, and say when they open. '.repeat(60).slice(0, n))
      isWhole(env, seen, 'What should change here?')
      // It takes what is left, however large the letters are, and no more.
      expect(host.prop('words', 'lines')).toBe(lines)
      for (const times of [1, 1.6, 2]) {
        const all = heights(host.tree() as Node, env.width, seen, times)
        const left = seen - Math.max(56, 33.5 * times) - (all.get('side') ?? 0) - 1 - (all.get('writing-low') ?? 0)
        const isAll = (all.get('words') ?? 0) >= 2 * 20 * times + 24
        expect([times, isAll, n < 3000 || Math.abs(left) <= 1]).toEqual([times, true, true])
      }
    },
  )
  it('it comes back with Cancel', async () => {
    await open(noted(2), env)
    await write('Never mind')
    await host.press('cancel')
    expect([has('side-end'), has('send'), has('writing-low')]).toEqual([true, true, false])
  })
  it.each([
    ['short', 'Keep them last?'],
    ['two sentences', LONG.slice(0, 190).trim()],
    ['900 letters', LONG.trim()],
  ])('so is the answer to a question of %s', async (_, asks) => {
    await open(noted(1, asks), env)
    await host.press('answer-it')
    await host.type('words', 'Yes')
    expect(has('beginnings')).toBe(false)
    isWhole(env, seen, asks)
    // Where it scrolls no line of the usual size is seen in half.
    if (asks.length > 800) {
      const shown = Number(host.prop('low-asked', 'height')) - 10
      expect([shown % 20, shown >= 40]).toEqual([0, true])
    }
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Yes', reply_to: 'n2' })
  })
})

/** Lower pages, and what their keyboards leave of them: the iPads' as they were measured, with the row over the keys. */
const LOWER: Place[] = [
  ['an iPad mini that lies down', { windowClass: 'wide', width: 1049, height: 712, platform: 'ipados' } as never, 284],
  [
    'an 11-inch iPad that lies down',
    { windowClass: 'wide', width: 1126, height: 802, platform: 'ipados' } as never,
    373,
  ],
  [
    'a narrower window on an iPad mini',
    { windowClass: 'wide', width: 900, height: 712, platform: 'ipados' } as never,
    284,
  ],
  ['a low window on an iPad', { windowClass: 'wide', width: 1049, height: 520, platform: 'ipados' } as never, 240],
  ['a fold that lies down', { ...FOLD, width: 832, height: 700, platform: 'android' } as never, 390],
  ['a fold', { ...FOLD, height: 826, platform: 'android' } as never, 506],
  ['a tablet of 7 inches', { windowClass: 'wide', width: 1024, height: 576, platform: 'android' } as never, 290],
  ['a lower window on a tablet', { windowClass: 'wide', width: 1280, height: 520, platform: 'android' } as never, 250],
]
describe.each(LOWER)('on %s Cancel and Add are in sight, and the field gives way first', (_, env, seen) => {
  const isApple = (env as { platform?: string }).platform === 'ipados'
  const looks = [
    ['the panel put away', { side: 'away' }],
    ['the panel beside it', {}],
  ] as const
  describe.each(looks)('with %s', (look, storage) => {
    it.each([
      ['a note', undefined],
      ['an answer', 'Keep them last?'],
      ['an answer to a long question', LONG.trim()],
    ])('for %s', async (_, asks) => {
      host = await app(noted(1, asks), { env, storage } as never)
      await host.mount('canvas', { id: 'checkout' } as never)
      await host.tick(300)
      if (asks) {
        if (has('told')) await host.press('told')
        await host.press('answer-it')
        if (look === 'the panel put away' && !has('over')) await host.press('put-away')
      } else await host.shortcut('n')
      if (!asks) await host.press('surface', 'pay', 0.6, 0.6)
      await host.tick(300)
      expect(has('over')).toBe(look === 'the panel put away')
      for (const said of ['', 'Closed', 'Closed days should look closed, and say when they open. '.repeat(20)]) {
        await host.type('words', said)
        // An iPad's page is as tall as what is seen of it, a moment after the keyboard came.
        for (const height of isApple ? [env.height, seen] : [env.height]) {
          await host.env({ height } as never)
          await host.tick(300)
          for (const times of isApple ? [1] : [1, 1.3, 1.6, 2]) {
            const all = heights(host.tree() as Node, env.width, seen, times)
            const at = [said.length, height, times]
            expect([...at, ...[...all.keys()].filter((tag) => tag.startsWith('cut '))]).toEqual(at)
            expect([...at, all.get('cancel'), all.get('add')]).toEqual([...at, 44, 44])
            // A line of the field, whole: alone beside the buttons it has no edge over it and under it.
            const line = has('writing-low') ? 20 * times + 24 : 44
            if (!isApple || height === seen)
              expect([...at, (all.get('words') ?? 0) >= Math.floor(line)]).toEqual([...at, true])
            // What is asked is over it, a line of it at least, or it is what the field says.
            const asked = asks ?? 'What should change here?'
            if (has('asked')) expect(text('asked')).toBe(asked)
            else expect(host.prop('words', 'placeholder')).toBe(asked)
            // Of a long question there are two before the field has more than its own line. How large Android's letters are
            // isn't known: in a low window they are taken for the largest, and the field may have more than it needs.
            const [over, field] = [(all.get('low-asked') ?? 99) - 10, ((all.get('words') ?? 0) - 24) / 20 / times]
            const isTwo =
              over >= Math.min(40 * times, 80) || field < 2 || (isApple ? height !== seen : env.height < 600)
            expect([...at, over >= 20 * times, asks !== LONG.trim() || isTwo]).toEqual([...at, true, true])
          }
        }
        await host.env({ height: env.height } as never)
      }
      await host.type('words', 'Closed')
      await host.press('add')
      await host.settle()
      expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Closed' })
    })
  })
})

it.each([
  ['alone', { side: 'away' }, ['a tablet of 7 inches', 'a lower window on a tablet']],
  ['beside the panel', {}, ['a lower window on a tablet']],
])('the buttons are beside the field only where a line of all may have no room over them, %s', async (_, storage, low) => {
  const beside: string[] = []
  for (const [where, env] of LOWER) {
    host = await app(noted(1), { env, storage } as never)
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.shortcut('n')
    await host.press('surface', 'pay', 0.6, 0.6)
    expect([has('words'), has('cancel'), has('add')]).toEqual([true, true, true])
    if (!has('writing-low')) beside.push(where)
    host.dispose()
  }
  expect(beside).toEqual(low)
  await open(noted(1), PHONE)
})

it.each([
  ['a phone', { ...PHONE, height: 788, platform: 'android' }, 480],
  ['a small phone', { ...PHONE, width: 360, height: 640, platform: 'android' }, 360],
])('under a canvas on %s the field takes what the screens had, and never its buttons’ place', async (_, env, seen) => {
  await open(noted(0), env)
  await host.press('surface', 'pay', 0.6, 0.6)
  for (const n of [500, 3000]) {
    if (has('note')) await host.press('note')
    await write('Closed days should look closed, and say when they open. '.repeat(60).slice(0, n))
    for (const times of [1, 1.6, 2]) {
      const all = heights(host.tree() as Node, env.width, seen, times)
      expect([n, times, all.get('cancel'), all.get('add')]).toEqual([n, times, 44, 44])
    }
    await host.press('cancel')
  }
})

it('the ready-made words are there where they have room, and go before anything one can’t do without', async () => {
  const there: Record<string, [boolean, unknown]> = {}
  for (const [where, env] of TOUCH) {
    await open(noted(1), env)
    await write('')
    there[where] = [has('beginnings'), host.prop('words', 'lines')]
    host.dispose()
  }
  expect(there).toEqual({
    'a fold': [true, 2],
    'a tablet of 1024 × 1366': [true, 3],
    'a tablet of 1366 × 1024': [true, 3],
    'a tablet of 834 × 1194': [true, 3],
    'a tablet of 1194 × 834': [false, 2],
    'a tablet of 1280 × 800': [false, 2],
  })
  await open(noted(1), PHONE)
})

it('stays among the notes on a computer, over the agent and what sends them', async () => {
  for (const env of [DESKTOP, { ...DESKTOP, width: 800, platform: 'web' }]) {
    await open(noted(1), env)
    await write('Smaller')
    expect([has('side-end'), has('send'), has('writing-low'), has('beginnings')]).toEqual([true, true, false, true])
    expect([text('asked'), host.prop('words', 'lines')]).toEqual(['What should change here?', 3])
    host.dispose()
  }
  await open(noted(1), DESKTOP)
})

it('is a line over the canvas on a phone that lies down, where the page has no room for more', async () => {
  await open(noted(1), { windowClass: 'wide', width: 844, height: 366 })
  await write('Smaller')
  expect([has('over'), has('words'), has('add'), has('cancel')]).toEqual([true, true, true, true])
  // Neither the notes nor the rounds are beside it, nor what else one may begin with.
  expect(['side', 'side-end', 'strip', 'writing-low', 'beginnings', 'asked'].some(has)).toBe(false)
  expect(host.prop('words', 'placeholder')).toBe('What should change here?')
  await host.press('cancel')
  expect([has('words'), has('side-end')]).toEqual([false, true])
})

it('has its panel on a tablet, also when the keyboard was open before the canvas was', async () => {
  await open(noted(1), { windowClass: 'wide', width: 1194, height: 393, platform: 'ipados' })
  await write('Smaller')
  expect([has('over'), has('side'), has('words'), has('add')]).toEqual([false, true, true, true])
})

describe('on a fold that stands on the table', () => {
  const TABLE = { ...FOLD, width: 882, height: 851, posture: 'tabletop', hinge: { at: 414, size: 24 } }
  it('nothing is seen in half over the keyboard', async () => {
    for (const w of [noted(0, LONG), noted(3, LONG), noted(2), noted(0)]) {
      await open(w, TABLE, 'play', { board: 'pay' })
      const said = words(host).length
      expect([has('table-notes'), has('screens')]).toEqual([true, true])
      await host.emit('words', 'focus', [true])
      expect([has('table-notes'), has('asks'), has('screens'), has('words'), has('add'), has('stop')]).toEqual([
        false,
        false,
        false,
        true,
        true,
        true,
      ])
      // A finger's width over the field, whatever was there.
      const table = host.find('tabletop') as unknown as Node
      for (const times of [1, 1.6, 2]) {
        const all = heights({ type: 'Column', slots: { a: [table] } }, 882, 106, times)
        expect([...all.keys()].filter((tag) => tag.startsWith('cut '))).toEqual([])
      }
      // What is answered has one line there.
      await host.emit('words', 'focus', [false])
      if (has('answer-it')) {
        await host.press('answer-it')
        await host.emit('words', 'focus', [true])
        const asks = host.find('tabletop') as unknown as Node
        for (const times of [1, 1.6, 2]) {
          const all = heights({ type: 'Column', slots: { a: [asks] } }, 882, 106, times)
          expect([times, ...[...all.keys()].filter((tag) => tag.startsWith('cut '))]).toEqual([times])
          expect([times, all.get('asked')]).toEqual([times, Math.round(16 * times)])
        }
      }
      await host.emit('words', 'focus', [false])
      expect([has('table-notes'), has('screens'), words(host).length]).toEqual([true, true, said])
      host.dispose()
    }
    await open(noted(0), TABLE, 'play', { board: 'pay' })
  })
})

it('one is told to tap with a finger, to click with a mouse, and to pick where nobody knows', async () => {
  const said: string[] = []
  for (const env of [
    PHONE,
    { ...PHONE, platform: 'ios' },
    FOLD,
    { ...FOLD, platform: 'ipados', width: 1200 },
    DESKTOP,
    { ...DESKTOP, windowClass: 'compact', width: 600 },
    { ...DESKTOP, platform: 'web' },
  ]) {
    await open(noted(0), env)
    if (has('copy-it')) await host.press('copy-it')
    const first = host.toasts[0]?.text.split(' ')[0]
    await host.press(has('note') ? 'note' : 'add-note')
    const line = words(host).find((one) => one.endsWith('the spot that should change'))
    said.push([line?.split(' ')[0], first].filter(Boolean).join(' '))
    host.dispose()
  }
  expect(said).toEqual(['Tap Tap', 'Tap Tap', 'Tap', 'Tap', 'Click', 'Click Click', 'Pick'])
  await open(noted(0), PHONE)
})
