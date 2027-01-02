/**
 * What stands beside the canvas can be put away: the canvas has all of the page then, what waits for the person is said
 * in one line over it, and one writes over it.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, changed, DESKTOP, FOLD, PHONE, words } from './fake'
import { boxes, endless, heights, type Node, width } from './letters'
import { type Region, Sight } from './sight'
import { checkout, only, type Stage, type World } from './world'

let host: TestHost
let sight: Sight
afterEach(() => {
  calm(host)
  host.dispose()
})
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const told = () => (has('told') ? (host.find('told-words')?.props?.text as string) : null)
const AWAY = { side: 'away' }

type Env = { width: number; height: number; windowClass: 'wide' | 'compact'; platform?: string }
const WIDE: [string, Env][] = [
  ['a fold', FOLD],
  ['a tablet', { windowClass: 'wide', width: 1280, height: 776, platform: 'android' }],
  ['a computer', DESKTOP],
]
/** Only touch screens have larger letters. */
const LETTERS = WIDE.flatMap(([on, env]) =>
  (env.platform === 'macos' ? [1] : [1, 2]).map((times) => [on, times, env] as const),
)

async function open(env: Env, w: World, { letters = 1, storage = {}, page = 'canvas', params = {} } = {}) {
  host = await app(w, { env: env as never, storage })
  await host.mount(page, { id: w.canvases[0].id, ...params } as never)
  await host.tick(300)
  if (page !== 'canvas') return
  sight = new Sight(host, env.width, env.height, letters)
  await sight.rest()
}
const at = (stage: Stage) => only(checkout(stage))
const asking = (drafts = 0) => {
  const w = only({ ...checkout('done'), seen: 4 })
  Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'asked', question: 'Before the total, or after it?' })
  w.canvases[0].drafts = checkout('draft').drafts.slice(0, drafts)
  return w
}
const settle = async () => {
  await host.settle()
  await host.tick(600)
  await sight.rest()
}
const press = async (tag: string) => {
  await host.press(tag)
  await settle()
}
const middle = ({ x, y, w, h }: Region) => ({ x: x + w / 2, y: y + h / 2 })
const same = (a: Region, b: Region) => {
  expect(b.zoom).toBeCloseTo(a.zoom, 4)
  expect(Math.abs(middle(b).x - middle(a).x) * b.zoom).toBeLessThan(1.5)
  expect(Math.abs(middle(b).y - middle(a).y) * b.zoom).toBeLessThan(1.5)
}

describe('the button', () => {
  it.each(WIDE)('puts away the panel and the rounds, and brings them back, on %s', async (_, env) => {
    await open(env, at('draft'))
    const surface = host.find('surface')?.id
    expect(['side', 'strip'].map(has)).toEqual([true, true])
    expect(host.prop('put-away', 'icon')).toBe('panel-right-close')
    expect(host.prop('put-away', 'label')).toBe('Hide the notes and the rounds')
    await press('put-away')
    expect(['side', 'strip'].map(has)).toEqual([false, false])
    expect(host.prop('put-away', 'icon')).toBe('panel-right')
    expect(host.prop('put-away', 'label')).toBe('Show the notes and the rounds')
    await press('put-away')
    expect(['side', 'strip'].map(has)).toEqual([true, true])
    // The canvas is the same one all the while.
    expect(host.find('surface')?.id).toBe(surface)
  })
  it('is remembered on the device, for every canvas', async () => {
    await open(FOLD, at('draft'))
    await press('put-away')
    expect(host.storage.get('side')).toBe('away')
    calm(host)
    host.dispose()
    await open(FOLD, at('done'), { storage: AWAY })
    expect(['side', 'strip'].map(has)).toEqual([false, false])
    await press('put-away')
    expect(has('side')).toBe(true)
    expect(host.storage.has('side')).toBe(false)
  })
  it('isn’t there while a first drawing is born: nothing is beside it', async () => {
    await open(FOLD, at('born'), { storage: AWAY })
    expect(['put-away', 'side', 'strip', 'told'].some(has)).toBe(false)
  })
})

describe('put away, the line over the canvas', () => {
  const SAYS: [string, () => World, string | null, boolean][] = [
    ['notes that aren’t sent', () => at('draft'), '2 notes, not sent', false],
    ['notes on their way', () => at('waiting'), 'Your notes are with Checkout redesign', false],
    ['the agent draws', () => at('sent'), 'Drawing round 4', false],
    ['a round is done', () => at('done'), '2 screens changed', false],
    ['the agent asks', () => asking(), 'Before the total, or after it?', true],
    ['nothing waits', () => at('calm'), null, false],
  ]
  it.each(SAYS)('when %s', async (_, w, says, asks) => {
    await open(DESKTOP, w(), { storage: AWAY })
    expect(told()).toBe(says)
    if (!says) return
    expect(host.prop('told', 'tone') === 'attention').toBe(asks)
    // It is a button, and says so.
    expect(host.prop('told', 'a11yLabel')).toBe(`${says}${/[?.!…]$/.test(says) ? '' : '.'} Show it`)
    await press('told')
    expect(['side', 'strip', 'told'].map(has)).toEqual([true, true, false])
    expect(host.storage.has('side')).toBe(false)
  })
  it('says that nobody answers, what is old, and words that wait', async () => {
    const stuck = at('waiting')
    Object.assign(stuck.canvases[0].rounds[3], { stuck: true })
    await open(DESKTOP, stuck, { storage: AWAY })
    expect(told()).toMatch(/^No answer yet to your \d notes$/)
    expect(host.prop('told', 'tone')).toBe('attention')
    calm(host)
    host.dispose()

    await open(DESKTOP, at('calm'))
    await press('round-1')
    await press('put-away')
    expect(told()).toBe('As it was after round 1')
    await press('told')
    await press('now')
    await press('add-note')
    await host.press('surface', 'pay', 0.4, 0.4)
    await host.type('words', 'Smaller')
    await host.press('surface', 'cart', 0.5, 0.5)
    await press('cancel')
    await press('stop')
    await press('put-away')
    expect(told()).toBe('Not finished, Payment')
  })
  it('has room for what waits with what is new, and the notes go first', async () => {
    const w = at('done')
    w.canvases[0].drafts = checkout('draft').drafts.slice(0, 1)
    await open(DESKTOP, w, { storage: AWAY })
    expect(told()).toBe('1 note, not sent · 2 screens changed')
  })
  it('changes with what happens, and nothing opens by itself', async () => {
    const w = at('sent')
    await open(FOLD, w, { storage: AWAY })
    expect(told()).toBe('Drawing round 4')
    w.canvases[0] = checkout('done')
    await changed(host, 'checkout')
    await settle()
    expect(told()).toBe('2 screens changed')
    expect(has('side')).toBe(false)
  })
  it.each(
    LETTERS,
  )('stays off the map and off the zoom on %s, with letters %i times the usual', async (_, times, env) => {
    const LONG =
      'Should the address be asked before the payment, or only once the person knows what it costs to deliver?'
    const long = asking(1)
    Object.assign(long.canvases[0].rounds[3].notes[1], { question: LONG })
    for (const w of [at('draft'), at('done'), long]) {
      await open(env, w, { storage: AWAY, letters: times })
      for (const isAiming of [false, true]) {
        if (isAiming) await host.shortcut('n')
        const all = boxes(host.tree() as Node, env.width, env.height, times)
        const wide = ['told', 'zoom'].map((tag) => width(host.find(tag) as unknown as Node, times))
        // The map ends 68 dp over the end of the surface: 12 over the room of the zoom.
        expect(12 + (all.get('told')?.[1] ?? 99)).toBeLessThanOrEqual(68)
        expect(12 + wide[0] + 12 + wide[1] + 12).toBeLessThanOrEqual(env.width)
      }
      calm(host)
      host.dispose()
    }
    await open(env, at('draft'))
  })
  it('gives the answer that is tapped on the canvas: the panel comes with it', async () => {
    await open(FOLD, at('done'), { storage: AWAY })
    const note = checkout('done').rounds[3].notes[1].id
    await host.open('surface', note)
    await settle()
    expect(has('side')).toBe(true)
    expect(
      (host.prop('surface', 'pins') as unknown as { id: string; active?: boolean }[]).find((p) => p.active)?.id,
    ).toBe(note)
  })
})

describe('put away, one writes over the canvas', () => {
  it.each(LETTERS)('which doesn’t move for it, on %s, with letters %i times the usual', async (_, times, env) => {
    await open(env, at('draft'), { storage: AWAY, letters: times })
    await press('zoom-all')
    await sight.enlarge(1.2)
    const before = sight.region
    await host.shortcut('n')
    expect(told()).toMatch(/2 notes, not sent · (Tap|Click) the spot/)
    await host.press('surface', ...sight.nearest(0.1, 0.5))
    await settle()
    // Where the panel would be, and at the other end for a place that is there.
    expect(['over', 'side', 'strip', 'told', 'zoom'].map(has)).toEqual([true, false, false, false, false])
    expect(boxes(host.tree() as Node, env.width, env.height, times).get('surface')?.[0]).toBe(env.width)
    if (env.platform === 'macos') same(before, sight.region)
    await host.type('words', 'Closer together')
    await press('add')
    expect(['over', 'side', 'strip'].map(has)).toEqual([false, false, false])
    // The next one is a tap away, and what waits is said.
    expect(told()).toMatch(/3 notes, not sent · (Tap|Click) the spot/)
    await host.press('surface', ...sight.nearest(0.95, 0.5))
    await settle()
    expect(['over', 'zoom'].map(has)).toEqual([true, true])
    await press('cancel')
    await press('stop')
    expect(told()).toBe('3 notes, not sent')
    expect(host.storage.get('side')).toBe('away')
  })
  it('at the end where the place isn’t, and off the map', async () => {
    await open(FOLD, at('draft'), { storage: AWAY })
    await press('zoom-all')
    const align = () => {
      const node = host
        .findAll({ type: 'Box' })
        .find((n) => (n as { props?: object }).props && 'contentAlign' in (n.props ?? {}))
      return node?.props?.contentAlign
    }
    await host.shortcut('n')
    await host.press('surface', ...sight.nearest(0.1, 0.5))
    await settle()
    expect(align()).toBe('bottomEnd')
    const spot = () => sight.pin()?.at
    const was = spot()
    // The note goes to a place beside it, and what one writes with stays where it is.
    await host.press('surface', ...sight.nearest(0.45, 0.4))
    expect(spot()).not.toEqual(was)
    expect(align()).toBe('bottomEnd')
    await press('cancel')
    await host.press('surface', ...sight.nearest(0.95, 0.5))
    await settle()
    expect(align()).toBe('bottomStart')
    expect(host.prop('surface', 'map')).toBe(false)
    // The person moves the canvas until the place is under it.
    await sight.drag(-520, 0)
    await host.settle()
    expect(sight.isSeen()).toBe(true)
    expect(align()).toBe('bottomEnd')
  })
  it('keeps what is being written when the panel comes and goes', async () => {
    await open(FOLD, at('draft'))
    await press('add-note')
    await host.press('surface', ...sight.nearest(0.5, 0.5))
    await host.type('words', 'Closer together')
    await press('put-away')
    expect(['over', 'side'].map(has)).toEqual([true, false])
    expect(host.prop('words', 'value')).toBe('Closer together')
    await press('put-away')
    expect(['over', 'side'].map(has)).toEqual([false, true])
    expect(host.prop('words', 'value')).toBe('Closer together')
  })
  it.each([
    ['a fold', { ...FOLD, height: 826 }, 506],
    ['a tablet', { windowClass: 'wide', width: 1280, height: 776, platform: 'android' }, 376],
    ['a tablet upright', { windowClass: 'wide', width: 834, height: 1170, platform: 'ipados' }, 573],
  ] as [string, Env, number][])('which is whole over the keyboard on %s, whatever is asked', async (_, env, seen) => {
    for (const question of [
      'Before the total?',
      'Before the total, or only once one knows what it costs? '.repeat(12),
    ]) {
      const w = asking()
      Object.assign(w.canvases[0].rounds[3].notes[1], { question })
      await open(env, w)
      await press('answer-it')
      await press('put-away')
      // An iPad's field stops at eight lines, whatever is left for it: the script can't hold it to less.
      const long = env.platform === 'ipados' ? [] : ['Only once the delivery is known. '.repeat(16)]
      for (const said of ['Yes', ...long]) {
        await host.type('words', said)
        for (const times of [1, 1.6, 2]) {
          const all = heights(host.tree() as Node, env.width, seen, times)
          expect([times, all.get('cancel'), all.get('add')]).toEqual([times, 44, 44])
          expect(all.get('words')).toBeGreaterThanOrEqual(2 * 20 * times + 24)
          expect(all.get('words')).toBeLessThan((all.get('over') ?? 0) - 44)
          expect(all.get('over')).toBeLessThanOrEqual(seen - Math.max(56, 33.5 * times))
        }
      }
      calm(host)
      host.dispose()
    }
    await open(env, at('draft'))
  })
  const LYING: Env = { windowClass: 'wide', width: 796, height: 350, platform: 'android' }
  const LONG = 'Before the total, or only once one knows what it costs? '.repeat(12)
  /** What of it a finger goes through on a phone and a tablet: all that isn't in something that listens. */
  const holes = (node: Node, wide: number): string[] => {
    const { testTag, visible, padding, gap, height } = node.props ?? {}
    // It has some, or as much as what is in it.
    if (height === 0) return [`${node.type} ${testTag ?? ''}, 0 dp tall`]
    if (visible === false || ['Button', 'TextField'].includes(node.type)) return []
    // One that scrolls sideways is as wide as what is in it.
    if (node.type === 'Scroll' && node.props?.axis !== 'horizontal') return []
    if (node.type === 'Scroll') {
      const [only] = node.slots?.children ?? []
      return only?.props?.width === wide ? [] : [`${only?.props?.width} of ${wide} dp`]
    }
    const all = Object.values(node.slots ?? {}).flat()
    // What is over one that listens, and no taller, lets nothing through to the surface.
    const under = node.type === 'Box' && all.find((n) => n.type === 'Scroll')
    if (under) {
      const page = (n: Node) => ({
        type: 'Column',
        slots: { children: [{ type: 'Column', props: { testTag: 'it' }, slots: { children: [n] } }] },
      })
      const over = [1, 1.6, 2].flatMap((times) => {
        const [first, ...more] = [under, ...all.filter((n) => n !== under)].map((n) =>
          heights(page(n), wide, 9_000, times),
        )
        const [tall, ends] = [first.get('it') ?? 0, more[0].get('it') ?? 0]
        const top = (under.slots?.children[0].props?.padding as number[])[0]
        // What is under the field is 10 dp under it, however many words there are.
        const apart = tall - top - (first.get('words') ?? 0) - ends
        return [
          ...(ends > tall ? [`${ends - tall} dp over what listens, with letters ${times}`] : []),
          ...(Math.abs(apart - 10) > 1 ? [`${apart} dp under the field, with letters ${times}`] : []),
        ]
      })
      return [...over, ...holes(under, wide)]
    }
    const around = [padding ?? (node.type === 'Card' ? 14 : 0)].flat().map(Number)
    const between = all.length > 1 ? Number(gap ?? (node.type === 'Card' ? 8 : 0)) : 0
    const own = !all.length || Math.max(...around, between) > 1 ? [`${node.type} ${testTag ?? ''}`] : []
    return [...own, ...all.flatMap((n) => holes(n, wide))]
  }
  const ASKED: [string, string | null][] = [
    ['a note', null],
    ['an answer', 'Before the total?'],
    ['an answer to a long question', LONG],
  ]
  const TOUCH = [...WIDE.slice(0, 2), ['a phone that lies down', LYING]] as [string, Env][]
  const write = async (question: string | null, env: Env) => {
    const w = question ? asking() : at('draft')
    if (question) Object.assign(w.canvases[0].rounds[3].notes[1], { question })
    await open(env, w, { storage: AWAY })
    if (question) {
      await press('told')
      await press('answer-it')
      if (!has('over')) await press('put-away')
    } else {
      await host.shortcut('n')
      await host.press('surface', ...sight.nearest(0.05, 0.5))
    }
    await settle()
  }
  describe.each(TOUCH)('and a drag on it moves nothing under it, on %s', (_, env) => {
    describe.each(['android', env.width === LYING.width ? 'ios' : 'ipados'])('with %s', (platform) => {
      it.each(ASKED)('%s', async (_, question) => {
        await write(question, { ...env, platform })
        for (const said of ['', 'Before the total. '.repeat(30)]) {
          await host.type('words', said)
          const over = host.find('over') as unknown as Node
          const [card] = Object.values(over.slots ?? {}).flat() as Node[]
          expect([card.type, ...holes(card, Number(over.props?.width) - 2 * 12)]).toEqual(['Card'])
          // One that scrolls down with no height would take all there is on an iPad.
          expect(endless(over)).toEqual([])
        }
      })
    })
  })
  it('a computer keeps what is on a card to the card: nothing in it scrolls but its ready-made words', async () => {
    await write(null, DESKTOP as never)
    const scrolls = (node: Node): string[] => [
      ...(node.type === 'Scroll' ? [String(node.props?.testTag)] : []),
      ...Object.values(node.slots ?? {})
        .flat()
        .flatMap(scrolls),
    ]
    expect(scrolls(host.find('over') as unknown as Node)).toEqual(['beginnings'])
  })
  it.each(
    LETTERS,
  )('and the next place may be right over it, on %s, with letters %i times the usual', async (_, times, env) => {
    await open(env, at('draft'), { storage: AWAY, letters: times })
    await sight.fill()
    await host.shortcut('n')
    await host.press('surface', ...sight.spot(20, 200))
    await settle()
    await sight.fill()
    const was = sight.pin()?.at
    const tall = heights(host.tree() as Node, env.width, env.height, times).get('over') ?? 0
    expect(host.prop('stage', 'contentAlign')).toBe('bottomEnd')
    await host.press('surface', ...sight.spot(env.width - 100, tall + 14))
    expect(sight.pin()?.at).not.toEqual(was)
    await settle()
    expect(host.prop('stage', 'contentAlign')).toBe('bottomStart')
  })
  it.each([
    ['beside the panel', {}],
    ['alone', AWAY],
  ])('and words begun wait at their place when another one is tapped, %s', async (_, storage) => {
    await open(FOLD, at('draft'), { storage })
    await press('zoom-all')
    await host.shortcut('n')
    await host.press('surface', 'pay', 0.5, 0.5)
    await host.type('words', 'Smaller')
    await host.press('surface', 'addr', 0.5, 0.5)
    await settle()
    expect([host.prop('words', 'value'), host.prop('surface', 'selected')]).toEqual(['', 'addr'])
    await host.press('surface', 'pay', 0.5, 0.5)
    await settle()
    expect([host.prop('words', 'value'), host.prop('surface', 'selected')]).toEqual(['Smaller', 'pay'])
  })
  it('in a line on a phone that lies down, and the panel stays away after it', async () => {
    const lying: Env = { windowClass: 'wide', width: 851, height: 393 }
    await open(lying, at('draft'), { storage: AWAY })
    await host.shortcut('n')
    await host.press('surface', ...sight.nearest(0.2, 0.5))
    await settle()
    expect(['words', 'add', 'cancel'].map(has)).toEqual([true, true, true])
    expect(['writing-low', 'beginnings', 'zoom'].some(has)).toBe(false)
    expect(host.prop('surface', 'inset')).toBeFalsy()
    await press('cancel')
    await press('stop')
    expect([has('told'), has('side'), has('zoom')]).toEqual([true, false, true])
  })
})

describe('while a place is chosen', () => {
  const EVERY: [string, Env, object][] = [
    ...WIDE.flatMap(([on, env]): [string, Env, object][] => [
      [on, env, {}],
      [`${on}, alone`, env, AWAY],
    ]),
    ['a phone, alone', PHONE, AWAY],
  ]
  it.each(EVERY)('nothing of the bar stands over the screens, on %s', async (_, env, storage) => {
    const bar = () => ['bar-play', 'bar-note', 'bar-copy', 'bar-png', 'bar-html', 'bar-stop'].filter(has)
    await open(env, at('draft'), { storage })
    await host.select('surface', 'pay')
    await settle()
    expect(bar()).toContain('bar-play')
    await press('bar-note')
    expect(bar()).toEqual([])
    // Nor once there is one, and the next may be placed.
    await host.press('surface', 'pay', 0.5, 0.9)
    await host.type('words', 'Smaller')
    expect(bar()).toEqual([])
    await press('add')
    expect(bar()).toEqual([])
    await press('stop')
    expect(bar()).toContain('bar-play')
  })
})

describe('the room goes to the canvas', () => {
  const VIEWS: [string, Stage, () => Promise<unknown>, boolean][] = [
    ['all of it', 'draft', () => press('zoom-all'), true],
    ['as it opens', 'draft', async () => {}, true],
    ['what a round did', 'done', async () => {}, true],
    [
      'a section',
      'draft',
      async () => {
        await host.select('surface', 'section way')
        await settle()
      },
      true,
    ],
    [
      'where the person left it',
      'draft',
      async () => {
        await sight.enlarge(1.7)
        await sight.drag(-60, -40)
      },
      false,
    ],
  ]
  for (const [on, times, env] of LETTERS)
    it.each(VIEWS)(`on ${on}, letters ${times}: %s`, async (_, stage, look, fits) => {
      await open(env, at(stage), { letters: times })
      await look()
      const before = sight.region
      await press('put-away')
      const after = sight.region
      if (fits) expect(after.zoom).toBeGreaterThan(before.zoom * 1.02)
      else same(before, after)
      // The page without its bar.
      expect(after.w * after.zoom).toBeCloseTo(env.width, 0)
      await press('put-away')
      if (fits) expect(sight.region.zoom).toBeCloseTo(before.zoom, 3)
      same(fits ? before : after, sight.region)
    })
  it('goes on from what is looked at when it comes back', async () => {
    await open(FOLD, at('draft'), { storage: AWAY })
    await sight.enlarge(2)
    await sight.drag(-300, -200)
    const before = sight.region
    await press('told')
    same(before, sight.region)
  })
})

describe('the page of a round', () => {
  const ROUND = { page: 'round', params: { round: 4 } }
  it.each(WIDE)('gives its room to the two screens, on %s', async (on, env) => {
    await open(env, asking(), ROUND)
    const across = () => host.prop('compare', 'width') as number
    const was = across()
    expect(host.prop('put-away', 'label')).toBe('Hide the screens and the answers')
    await host.press('put-away')
    // As large where the height is what limits them, but for the line's own few dp.
    expect(across()).toBeGreaterThan(on === 'a fold' ? was * 1.5 : was * 0.98)
    expect(host.storage.get('side')).toBe('away')
    expect(has('boards')).toBe(false)
    // The question and the other screens stay at hand.
    expect(told()).toBe('Before the total, or after it?')
    await host.press('which-addr')
    expect(host.prop('compare', 'label')).toContain('Address')
    await host.press('told')
    expect(across()).toBe(was)
    // The one that is asked about.
    expect(host.prop('compare', 'label')).toContain('Payment')
    expect(words(host)).toContain('Before the total, or after it?')
  })
  it('is the same choice as beside the canvas', async () => {
    await open(DESKTOP, at('done'), { ...ROUND, storage: AWAY })
    expect(host.prop('put-away', 'icon')).toBe('panel-right')
    expect(told()).toBe(null)
  })
})

describe('half open', () => {
  it('as a table, the canvas has the same button', async () => {
    await open({ ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } } as never, at('draft'))
    await press('put-away')
    expect(['side', 'strip'].map(has)).toEqual([false, false])
    expect(told()).toBe('2 notes, not sent')
  })
  it('as a book, the two pages of a round have nothing beside them, and no button', async () => {
    const book = { ...FOLD, posture: 'book', hinge: { at: 389.5, size: 0 } } as never
    for (const storage of [{}, AWAY]) {
      await open(book, asking(), { page: 'round', params: { round: 4 }, storage })
      expect(['put-away', 'told', 'boards'].some(has)).toBe(false)
      expect(host.prop('compare', 'fold')).toBe(true)
      calm(host)
      host.dispose()
    }
    await open(FOLD, at('draft'))
  })
})

describe('under the screens of a phone', () => {
  const PHONES: [string, number, Env][] = [
    ['a phone', 1, PHONE],
    ['a phone', 2, PHONE],
    ['a narrow phone', 2, { ...PHONE, width: 360 }],
    ['a phone that lies down in a window', 1, { ...PHONE, width: 580, height: 360 }],
    ['a phone that lies down in a window', 2, { ...PHONE, width: 580, height: 360 }],
  ]
  const STAGES: [string, () => World, string][] = [
    ['with answers to read', () => at('done'), '2 screens changed'],
    ['with notes on their way', () => at('waiting'), 'Your notes are with Checkout redesign'],
    ['while the agent draws', () => at('sent'), 'Drawing round 4'],
    ['with notes to send', () => at('draft'), '2 notes, not sent'],
    ['with a question', () => asking(), 'Before the total, or after it?'],
    ['with nothing that waits', () => at('calm'), 'All screens'],
    ['while it is born', () => at('born'), 'Drawing round 1'],
  ]
  for (const [on, times, env] of PHONES)
    it.each(STAGES)(`on ${on}, letters ${times}, the panel closes and comes back %s`, async (_, w, says) => {
      await open(env, w(), { letters: times })
      const title = () => host.find('panel-title').props?.text
      const was = title()
      expect(host.prop('close-panel', 'label')).toBe('Close this panel')
      expect(host.prop('close-panel', 'icon')).toBe('chevron-down')
      expect(host.prop('close-panel', 'size')).toBeGreaterThanOrEqual(44)
      // It has its place whatever stands beside it: the title shares what is left of the line.
      const [line] = host.findAll({ type: 'Row' }).filter((n) => {
        const kids = (n as unknown as Node).slots?.[''] ?? Object.values((n as unknown as Node).slots ?? {}).flat()
        return kids.some((kid) => kid.props?.testTag === 'close-panel')
      }) as unknown as Node[]
      expect(
        Object.values(line.slots ?? {})
          .flat()
          .map((kid) => [kid.type, kid.props?.weight ?? 0]),
      ).toEqual([
        ['Column', 1],
        ['IconButton', 0],
      ])
      const before = sight.region
      await press('close-panel')
      expect(host.storage.get('side')).toBe('away')
      expect(['panel', 'panel-title', 'close-panel'].some(has)).toBe(false)
      expect(told()).toBe(says)
      // All of the page is the canvas's, but for the line under what is fitted.
      expect(boxes(host.tree() as Node, env.width, env.height, times).get('surface')).toEqual([
        env.width,
        env.height - Math.max(56, 33.5 * times),
      ])
      expect(sight.region.h * sight.region.zoom).toBeGreaterThan(before.h * before.zoom)
      expect(sight.region.zoom).toBeGreaterThanOrEqual(before.zoom - 0.0001)
      expect(host.prop('surface', 'inset')).toEqual({ bottom: 56 })
      // The map is over the line, whatever this says.
      const line2 = boxes(host.tree() as Node, env.width, env.height, times).get('told')
      expect(12 + (line2?.[1] ?? 99)).toBeLessThanOrEqual(68)
      expect(width(host.find('told') as unknown as Node, times)).toBeLessThanOrEqual(env.width - 24)
      await press('told')
      expect(title()).toBe(was)
      expect(has('told')).toBe(false)
      // Of a strip so low nothing is seen: there it only comes to rest.
      if (before.h * before.zoom > 80) same(before, sight.region)
    })
  it('a round that is done has its screen larger', async () => {
    await open(PHONE, at('done'))
    const before = sight.region.zoom
    await press('close-panel')
    expect(sight.region.zoom).toBeGreaterThan(before * 1.3)
  })
  it('where the person left it, nothing moves', async () => {
    await open(PHONE, at('draft'))
    await sight.enlarge(1.5)
    await sight.drag(-80, -60)
    const before = sight.region
    await press('close-panel')
    same(before, sight.region)
    await press('told')
    same(before, sight.region)
  })
  it('where one stops to point, though there are answers', async () => {
    await open(PHONE, at('done'), { storage: AWAY })
    await sight.drag(-200, -100)
    const before = sight.region
    await host.shortcut('n')
    await settle()
    await press('stop')
    expect(told()).toBe('2 screens changed')
    same(before, sight.region)
  })
  it('a round that is done changes the words, and opens nothing', async () => {
    const w = at('sent')
    await open(PHONE, w, { storage: AWAY })
    expect(told()).toBe('Drawing round 4')
    w.canvases[0] = checkout('done')
    await changed(host, 'checkout')
    await settle()
    expect([told(), has('panel')]).toEqual(['2 screens changed', false])
  })
  it('a screen that is chosen has what can be done with it beside it', async () => {
    await open(PHONE, at('done'), { storage: AWAY })
    expect(has('bar-play')).toBe(false)
    await host.select('surface', 'pay')
    await settle()
    expect(['bar-play', 'bar-note', 'bar-copy', 'bar-png', 'bar-html'].map(has)).toEqual([
      true,
      true,
      true,
      false,
      false,
    ])
    await host.press('bar-copy')
    expect(host.prop('copy', 'open')).toBe(true)
    expect(['copy-png', 'copy-html', 'share'].map(has)).toEqual([true, true, true])
    calm(host)
    host.dispose()
    // The open panel has them: no bar comes over the screens then.
    await open(PHONE, at('draft'))
    await host.select('surface', 'pay')
    expect(['bar-play', 'play', 'note', 'copy-it'].map(has)).toEqual([false, true, true, true])
  })
  it('a note is written as ever, and what one writes with goes with it', async () => {
    await open(PHONE, at('draft'), { storage: AWAY })
    await host.select('surface', 'pay')
    await settle()
    await press('bar-note')
    expect([told(), has('stop'), has('bar-note')]).toEqual(['Tap the spot', true, false])
    await host.press('surface', 'pay', 0.5, 0.4)
    await settle()
    expect(['words', 'told'].map(has)).toEqual([true, false])
    expect(sight.isSeen()).toBe(true)
    await host.type('words', 'Smaller')
    await press('add')
    expect(['words', 'panel'].map(has)).toEqual([false, false])
    await press('stop')
    expect(told()).toBe('3 notes, not sent')
    // Or left: from the pin of one, too.
    await host.open('surface', checkout('draft').drafts[0].id)
    await settle()
    expect(has('words')).toBe(true)
    await press('cancel')
    expect(['words', 'panel'].map(has)).toEqual([false, false])
    expect(host.storage.get('side')).toBe('away')
  })
  it('the pin of an answer brings the panel, at that answer', async () => {
    await open(PHONE, at('done'), { storage: AWAY })
    await host.open('surface', checkout('done').rounds[3].notes[1].id)
    await settle()
    expect(host.prop('which-round', 'text')).toBe('Round 4 · 2 of 3')
  })
  it('an older round closes too, and comes back to now', async () => {
    await open(FOLD, at('calm'))
    await press('round-1')
    await host.env(PHONE as never)
    await host.tick(300)
    expect(['now', 'close-panel'].map(has)).toEqual([true, true])
    await host.press('close-panel')
    expect(told()).toBe('As it was after round 1')
    await host.press('told')
    await host.press('now')
    expect(host.prop('panel-title', 'text')).toBe('All screens')
  })
  it('it is one choice with the panel of the wide window: a fold that opens or closes keeps it', async () => {
    await open(PHONE, at('draft'))
    await press('close-panel')
    for (const env of [FOLD, PHONE, FOLD]) {
      await host.env(env as never)
      await host.tick(300)
      expect(['side', 'strip', 'panel'].some(has)).toBe(false)
      expect(told()).toBe('2 notes, not sent')
    }
    await host.press('put-away')
    expect(has('side')).toBe(true)
    await host.env(PHONE as never)
    await host.tick(300)
    expect(['panel', 'told'].map(has)).toEqual([true, false])
  })
  it('stays open while there is no screen to give the room to', async () => {
    const w = at('draft')
    w.canvases[0].scene = []
    w.canvases[0].drafts = []
    host = await app(w, { env: PHONE as never, storage: AWAY })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    expect(['no-screens', 'panel', 'close-panel'].map(has)).toEqual([true, true, false])
  })
})
