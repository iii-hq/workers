/**
 * With letters twice as large as usual no button is cut and no word broken: every page, at every width, and what comes
 * up when one uses it.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, DESKTOP, FOLD, Held, PHONE } from './fake'
import { cut, endless, heights, type Node } from './letters'
import { acme, checkout, only, type Stage, type World, world } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)

const NARROW = { ...PHONE, width: 360 }
const HINGE = { at: 414, size: 24 }
const ALL: [string, object & { width: number; windowClass: 'compact' | 'wide' }][] = [
  ['a phone', PHONE],
  ['a narrow phone', NARROW],
  ['a fold', FOLD],
  ['a fold as a book', { ...FOLD, posture: 'book', hinge: { at: 353.5, size: 0 } } as never],
  ['a fold on the table', { ...FOLD, posture: 'tabletop', hinge: HINGE } as never],
  ['a narrow phone half open', { ...NARROW, posture: 'tabletop', hinge: { at: 420, size: 0 } } as never],
  ['a tablet', { windowClass: 'wide', width: 1280, height: 800, platform: 'android' } as never],
  ['a tablet that is just wide enough', { windowClass: 'wide', width: 1000, height: 700, platform: 'ipados' } as never],
  ['a computer', DESKTOP],
  ['a small window of it', { ...DESKTOP, width: 1000 }],
  ['a smaller one', { ...DESKTOP, width: 720, platform: 'web' } as never],
]
const noneIsCut = (where: string, env: object & { width: number }, inst?: number, height?: number) => {
  const { platform = 'android' } = env as { platform?: string }
  const [times, isAndroid] = [['macos', 'web'].includes(platform) ? 1 : 2, platform === 'android']
  const tree = host.tree(inst) as Node
  // What stands under the screens on a phone is whole downwards too: less than the window is the app's.
  const { windowClass, height: high } = env as { windowClass?: string; height?: number }
  const under = windowClass === 'compact' && high ? [...heights(tree, env.width, high - 54, times)] : []
  const low = under.filter(([tag]) => tag.startsWith('cut ')).map(([tag, h]) => `${tag}: ${h} is left`)
  expect([where, ...cut(tree, env.width, height, times), ...endless(tree, isAndroid), ...low]).toEqual([where])
}
const drafts = (w: World, n: number) => {
  const c = w.canvases.find((one) => one.id === 'checkout') as World['canvases'][0]
  const [first] = checkout('draft').drafts
  c.drafts = Array.from({ length: n }, (_, i) => ({ ...first, id: `d${i}`, n: i + 1 }))
  return w
}

describe('no button is cut with the largest letters', () => {
  const PAGES: [page: string, params: object][] = [
    ['root', {}],
    ['search', {}],
    ['shelf', { project: 'acme/shop' }],
    ['canvas', { id: 'checkout' }],
    ['canvas', { id: 'gone' }],
    ['play', { id: 'checkout', board: 'pay' }],
    ['rounds', { id: 'checkout' }],
    ['round', { id: 'checkout', round: 4 }],
    ['agent', { id: 'checkout' }],
  ]
  for (const [where, env] of ALL)
    it.each([
      'born',
      'drawn',
      'calm',
      'draft',
      'waiting',
      'sent',
      'done',
    ] as Stage[])(`on ${where}, with a canvas that is: %s`, async (stage) => {
      for (const [page, params] of PAGES) {
        host = await app(world({ canvases: acme(stage) }), { env })
        await host.mount(page, params as never)
        await host.tick(300)
        noneIsCut(`${page} ${JSON.stringify(params)}`, env)
        calm(host)
        host.dispose()
      }
      host = await app(world())
    })

  /** What a page shows once it is used: each step is looked at. */
  type Step = [string, () => Promise<unknown>]
  const tap = (tag: string): Step => [tag, async () => has(tag) && host.press(tag)]
  const point: Step = ['point', async () => host.press('surface', 'pay', 0.4, 0.4)]
  const type: Step = ['type', async () => has('words') && host.type('words', 'Smaller')]
  const typing = async () => has('words') && host.emit('words', 'focus', [true])
  const USES: [string, Stage, number, string, object, Step[]][] = [
    [
      'writing a note',
      'draft',
      2,
      'canvas',
      {},
      [
        point,
        ['say where', () => host.shortcut('n')],
        tap('note'),
        tap('add-note'),
        point,
        type,
        tap('add'),
        tap('stop'),
      ],
    ],
    ['changing one', 'draft', 2, 'canvas', {}, [['open', async () => host.open('surface', 'd0')], type]],
    ['many notes', 'draft', 12, 'canvas', {}, [tap('add-note')]],
    ['more than a hundred', 'draft', 120, 'canvas', {}, [tap('add-note')]],
    ['notes while a round is drawn', 'sent', 12, 'canvas', {}, [tap('add-note')]],
    [
      'a round that is done',
      'done',
      0,
      'canvas',
      {},
      [
        ['hold', async () => has('hold') && host.hold('hold', 'start')],
        ['let go', async () => has('hold') && host.hold('hold', 'release')],
        tap('next'),
        tap('next'),
        tap('good'),
      ],
    ],
    [
      'a round that is done, with notes to send',
      'done',
      2,
      'canvas',
      {},
      [tap('see-unsent'), tap('stop'), tap('next'), tap('next'), tap('good'), tap('round-4')],
    ],
    ['the first drawing', 'drawn', 0, 'canvas', {}, [tap('watch-here')]],
    ['an earlier round', 'calm', 0, 'canvas', {}, [tap('round-1')]],
    ['the page of a round', 'done', 0, 'round', { round: 4 }, [tap('near'), tap('turn'), tap('next')]],
    ['giving it to somebody', 'draft', 2, 'agent', {}, [tap('hand')]],
    ['giving it with nothing to send', 'calm', 0, 'agent', {}, [tap('hand')]],
    ['a page that plays', 'draft', 12, 'play', { board: 'pay' }, [['typing', typing], type]],
    ['a page that plays in its place', 'calm', 0, 'canvas', {}, [point, tap('play'), tap('bar-play')]],
  ]
  type Kept = Record<string, string>
  const BOTH = ALL.flatMap(([where, env]): [string, typeof env, Kept][] => [
    [where, env, {}],
    [`${where}, alone`, env, { side: 'away' }],
  ])
  for (const [where, env, storage] of BOTH)
    it.each(USES)(`on ${where}, in use: %s`, async (_, stage, n, page, params, steps) => {
      host = await app(drafts(only(checkout(stage)), n), { env, storage })
      await host.mount(page, { id: 'checkout', ...params } as never)
      await host.tick(300)
      noneIsCut('at first', env)
      for (const [name, step] of steps) {
        await step()
        await host.tick(400)
        noneIsCut(`after ${name}`, env)
      }
    })

  it.each(ALL)('on %s, while a button waits for its answer', async (_, env) => {
    const SEND = 'canvas::notes::send'
    const WAITS: [page: string, fn: string, stage: Stage, n: number, params: Record<string, unknown>, steps: Step[]][] =
      [
        ...[2, 12, 120].map((n) => ['canvas', SEND, 'draft', n, {}, [tap('add-note'), tap('send')]] as never),
        ['canvas', SEND, 'sent', 12, {}, [tap('send')]],
        ['canvas', 'canvas::notes::add', 'draft', 2, {}, [tap('note'), tap('add-note'), point, type, tap('add')]],
        ['canvas', 'canvas::notes::add', 'done', 0, { asks: true }, [tap('answer-it'), type, tap('add')]],
        [
          'canvas',
          'canvas::notes::edit',
          'draft',
          2,
          {},
          [['open', () => host.open('surface', 'd0')], type, tap('add')],
        ],
        ['play', SEND, 'draft', 12, { board: 'pay' }, [tap('send')]],
        ['play', SEND, 'draft', 120, { board: 'pay' }, [['typing', typing], tap('send')]],
        ['agent', 'canvas::hand', 'draft', 2, {}, [tap('hand')]],
        ['round', 'canvas::rounds::bring-back', 'done', 0, { round: 4 }, [tap('turn')]],
      ]
    for (const [page, fn, stage, n, { asks, ...params }, steps] of WAITS) {
      const w = drafts(only(checkout(stage)), n)
      if (asks) {
        w.canvases[0].seen = 4
        Object.assign(w.canvases[0].rounds[3].notes[0], { state: 'asked', question: 'With VAT?' })
      }
      host = await app(w, { env, hold: new Held([fn]) })
      await host.mount(page, { id: 'checkout', ...params } as never)
      await host.tick(300)
      for (const [, step] of steps) await step()
      await host.tick(400)
      // A page that only plays has nothing to send.
      if (page !== 'play') expect([page, called(host, fn).length]).toEqual([page, 1])
      noneIsCut(`${page} ${fn} ${n}`, env)
      calm(host)
      host.dispose()
    }
    host = await app(world())
  })

  it.each(ALL)('on %s, with more than one round since one looked', async (_, env) => {
    const w = only({ ...checkout('done'), seen: 1 })
    host = await app(w, { env })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    expect(has('earlier')).toBe(env.windowClass === 'wide')
    noneIsCut('done', env)
  })

  it.each(ALL)('on %s, when the agent asked something', async (_, env) => {
    const LONG =
      'Should the address be asked before the payment, or only once the person knows what the delivery costs?'
    for (const n of [0, 2])
      for (const [page, params] of [
        ['canvas', {}],
        ['play', { board: 'pay' }],
        ['rounds', {}],
        ['round', { round: 4 }],
      ] as const) {
        const w = drafts(only({ ...checkout('done'), seen: 4 }), n)
        for (const note of w.canvases[0].rounds[3].notes) Object.assign(note, { state: 'asked', question: LONG })
        host = await app(w, { env })
        await host.mount(page, { id: 'checkout', ...params } as never)
        await host.tick(300)
        if (page === 'canvas') expect(has('asks')).toBe(true)
        noneIsCut(`${page}, asked`, env)
        if (page === 'canvas') {
          await host.press('answer-it')
          await host.type('words', 'Before it')
          noneIsCut('answering', env)
          await host.press('cancel')
          await host.press('asks-words')
          await host.tick(300)
          noneIsCut('opened again', env)
        }
        calm(host)
        host.dispose()
      }
    host = await app(world())
  })

  it.each(ALL)('on %s, when nobody answers the notes', async (_, env) => {
    for (const more of [{ stuck: true }, { stuck: true, busySince: 1 }]) {
      const w = only(checkout('waiting'))
      Object.assign(w.canvases[0].rounds[3], more)
      for (const agent of [w.canvases[0].agent, undefined]) {
        w.canvases[0].agent = agent as never
        host = await app(w, { env })
        await host.mount('canvas', { id: 'checkout' } as never)
        await host.tick(300)
        expect(has('stuck')).toBe(true)
        noneIsCut('stuck', env)
        host.dispose()
      }
    }
    host = await app(world())
  })

  it('on Home', async () => {
    const CELLS = { S: [138, 112], M: [320, 112], L: [320, 294], XL: [684, 294] } as const
    const of: [string, (keyof typeof CELLS)[]][] = [
      ['current', ['S', 'M']],
      ['canvases', ['M', 'L']],
      ['look', ['M', 'L', 'XL']],
      ['kept', ['S', 'M', 'L', 'XL']],
    ]
    const worlds = [
      () => world(),
      () => world({ canvases: [] }),
      ...[2, 12, 120].map((n) => () => drafts(only(checkout('draft')), n)),
    ]
    for (const w of [
      ...worlds,
      () => {
        const alone = drafts(only(checkout('draft')), 2)
        alone.canvases[0].agent = undefined
        return alone
      },
    ])
      for (const [id, sizes] of of)
        for (const size of sizes) {
          host = await app(w(), { hold: new Held(['canvas::notes::send']) })
          const [width, h] = CELLS[size]
          const inst = await host.mountWidget(id, {} as never, { size, w: width, h })
          await host.tick(300)
          noneIsCut(`${id} ${size}`, { width }, inst, h)
          if (has('current-send')) {
            // The small widget has none.
            await host.press('current-send')
            await host.tick(300)
            noneIsCut(`${id} ${size}, sending`, { width }, inst, h)
          }
          host.dispose()
        }
    host = await app(world())
  })
})
