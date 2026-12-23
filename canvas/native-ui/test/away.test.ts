/**
 * What stands beside the canvas can be put away: the canvas has all of the page then, what waits for the person is said
 * in one line over it, and one writes over it.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, changed, DESKTOP, FOLD, words } from './fake'
import { boxes, type Node, width } from './letters'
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

type Env = { width: number; height: number; windowClass: 'wide'; platform?: string }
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
    expect(host.prop('told', 'a11yLabel')).toBe(`${says}. Show it`)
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
        const all = boxes(host.tree() as Node, env.width, env.height - 56, times)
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
    expect(boxes(host.tree() as Node, env.width, env.height - 56, times).get('surface')?.[0]).toBe(env.width)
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
    // A tap that a host lets through what one writes with moves nothing.
    const spot = () => sight.pin()?.at
    const was = spot()
    await host.press('surface', ...sight.nearest(0.95, 0.5))
    expect(spot()).toEqual(was)
    // One beside it does, and what one writes with stays where it is.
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
  it('scrolls on a phone that lies down', async () => {
    const lying: Env = { windowClass: 'wide', width: 851, height: 393 }
    await open(lying, at('draft'), { storage: AWAY })
    await host.shortcut('n')
    await host.press('surface', ...sight.nearest(0.2, 0.5))
    await settle()
    expect(has('writing-low')).toBe(false)
    expect(['words', 'add', 'cancel'].map(has)).toEqual([true, true, true])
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
