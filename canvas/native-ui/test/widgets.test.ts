/** What canvas puts on Home, at each size the gallery offers. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, words } from './fake'
import { cut, heights, type Node } from './letters'
import { acme, begins, checkout, ends, loans, NOW, only, repair, type Stage, type World, world } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

/** The body's box in a cell, as the app gives it. */
const CELLS = {
  S: { size: 'S', w: 138, h: 112 },
  M: { size: 'M', w: 320, h: 112 },
  L: { size: 'L', w: 320, h: 294 },
  XL: { size: 'XL', w: 684, h: 294 },
} as const
type Size = keyof typeof CELLS
const NEVER = { code: 'timeout', message: 'x' }

async function home(id: string, size: Size, w: World = world(), params: object = {}, storage: object = {}) {
  host = await app(w, { storage: storage as never })
  const inst = await host.mountWidget(id, params as never, CELLS[size])
  await host.tick(300)
  return inst
}
const at = (stage: Stage) => only(checkout(stage))
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const text = (tag: string) => host.prop(tag, 'text')
const frame = (id: string) => {
  const { title, subtitle, badge, open, openParams } = host.find(id).props as Record<string, unknown>
  return { title, subtitle, badge, open, openParams }
}
const top = () => host.deck[host.deck.length - 1]

describe('every widget', () => {
  const all: [string, Size[]][] = [
    ['current', ['S', 'M']],
    ['canvases', ['M', 'L']],
    ['look', ['M', 'L', 'XL']],
    ['kept', ['S', 'M', 'L', 'XL']],
  ]
  const storage = { home: { canvas: 'checkout', board: 'cart', title: 'Cart' } }
  for (const [id, sizes] of all) {
    it(`${id} takes its sizes in place, and reads nothing again`, async () => {
      const inst = await home(id, sizes[0], world(), {}, storage)
      const asked = called(host, 'canvas::list').length + called(host, 'canvas::get').length
      for (const size of sizes) {
        await host.resizeWidget(inst, CELLS[size])
        expect(host.find(id).type).toBe('Widget')
        expect([has('widget-error'), has('widget-empty')]).toEqual([false, false])
      }
      expect(called(host, 'canvas::list').length + called(host, 'canvas::get').length).toBe(asked)
    })
    it(`${id} says why when the worker doesn’t answer, and recovers`, async () => {
      const w = world({ broken: { 'canvas::list': NEVER, 'canvas::get': NEVER } })
      await home(id, sizes[0], w, {}, storage)
      expect(text('widget-error')).toBe('No answer came in time. Try again')
      w.broken = {}
      await changed(host, 'checkout')
      expect(has('widget-error')).toBe(false)
    })
  }
  for (const [id, sizes] of all.slice(0, 3)) {
    it(`${id} says how the first canvas comes`, async () => {
      await home(id, sizes[sizes.length - 1], world({ canvases: [] }))
      expect(text('widget-empty')).toBe('No canvas yet')
      await host.press('widget-ask')
      expect(host.chats).toHaveLength(1)
    })
  }
  it('several on one Home read the library once', async () => {
    host = await app(world())
    for (const id of ['current', 'canvases', 'look', 'current']) await host.mountWidget(id, {}, CELLS.M)
    await host.tick(300)
    expect(called(host, 'canvas::list')).toHaveLength(1)
  })
})

describe('what is going on', () => {
  const asks = (n: number) => {
    const canvas = loans(1)
    const [note] = canvas.rounds[1].notes
    canvas.rounds[1].notes = Array.from({ length: n }, (_, i) => ({ ...note, id: `q${i}`, n: i + 1 }))
    return world({ canvases: [canvas] })
  }
  it('has the question alone, and how many there are in its header', async () => {
    for (const [size, n, badge] of [
      ['S', 1, null],
      ['S', 3, '1 of 3'],
      ['M', 1, null],
      ['M', 3, '1 of 3 questions'],
    ] as const) {
      await home('current', size, asks(n))
      expect([size, frame('current').badge ?? null]).toEqual([size, badge])
      expect(has('current-line')).toBe(false)
      expect(host.prop('current-title', 'maxLines')).toBe(4)
      calm(host)
      host.dispose()
    }
    // Which one it is can’t be said while it can’t be read.
    await home('current', 'M', Object.assign(asks(3), { broken: { 'canvas::rounds::get': NEVER } }))
    expect([text('current-title'), frame('current').badge ?? null]).toEqual(['3 questions for you', null])
  })
  it('has the news alone too where the header has room for what changed', async () => {
    await home('current', 'M', at('done'))
    expect([text('current-title'), frame('current').badge]).toEqual(['Your 3 notes are done', '2 screens changed'])
    expect(has('current-line')).toBe(false)
  })
  it('never shows a line in half, however large the letters are', async () => {
    const stuck = at('waiting')
    Object.assign(stuck.canvases[0].rounds[3], { stuck: true })
    const ALL: [string, World, object][] = [
      ['asks', asks(1), {}],
      ['asks more', asks(3), {}],
      ['new', at('done'), {}],
      ['never opened', world({ canvases: [repair('done', 0)] }), {}],
      ['drawing', at('sent'), {}],
      ['waiting', at('waiting'), {}],
      ['stuck', stuck, {}],
      ['notes', at('draft'), { show: 'notes' }],
      ['calm', at('calm'), {}],
    ]
    for (const [what, w, params] of ALL)
      for (const size of ['S', 'M'] as const) {
        const inst = await home('current', size, w, params)
        const tree = host.tree(inst) as unknown as Node
        for (const times of [1, 1.3, 1.6, 2]) {
          const name = `${what} ${size} ${times}`
          const low = cut(tree, CELLS[size].w, CELLS[size].h, times).filter((one) => one.includes(' is left '))
          expect([name, ...low]).toEqual([name])
          // The second line is whole or isn’t there; the title has one whole line at least.
          const all = heights(tree, CELLS[size].w, CELLS[size].h, times)
          const [title, line] = [all.get('current-title') as number, all.get('current-line')]
          const high = (host.prop('current-title', 'size') ? 26.6 : 22) * times
          expect([name, title >= Math.floor(high)]).toEqual([name, true])
          if (has('current-line')) expect([name, line]).toEqual([name, Math.round(16 * times)])
          // The blocks have their own room under it.
          if (has('current-blocks')) {
            const blocks = host.prop('current-blocks', 'height') as number
            expect(blocks).toBeGreaterThanOrEqual(28)
            expect([name, title + 4 + blocks <= CELLS[size].h]).toEqual([name, true])
          }
        }
        calm(host)
        host.dispose()
      }
    await home('current', 'S')
  })
  it('tells of the notes that are done, with what changed', async () => {
    await home('current', 'S', at('done'))
    expect(frame('current')).toMatchObject({
      title: 'Checkout, one page',
      open: 'canvas',
      openParams: { id: 'checkout' },
    })
    expect([text('current-title'), text('current-line')]).toEqual(['Your 3 notes are done', '2 screens changed'])
    expect(has('current-shot')).toBe(false)
  })
  it('shows a screen that changed where there is room', async () => {
    await home('current', 'M', at('done'))
    expect(JSON.stringify(host.prop('current-shot', 'file'))).toContain('addr')
  })
  it('says which screen is being drawn, with a block for each', async () => {
    await home('current', 'M', world({ canvases: acme('calm') }), { show: 'drawing' })
    expect(text('current-title')).toBe('Drawing the 4th of 6')
    expect(frame('current').badge).toBe('3 drawn')
    expect((host.prop('current-blocks', 'items') as { state: string }[]).map((b) => b.state)).toEqual([
      'done',
      'done',
      'done',
      'doing',
      'todo',
      'todo',
    ])
  })
  it('sends the notes at a press, and tells of them until they are done', async () => {
    const w = at('draft')
    await home('current', 'M', w, { show: 'notes' })
    expect([text('current-title'), frame('current').badge]).toEqual(['2 notes, not sent', 'round 4'])
    await host.press('current-send')
    expect(called(host, 'canvas::notes::send')).toEqual([{ canvas_id: 'checkout' }])
    expect([text('current-title'), text('current-line')]).toEqual(['Sent', 'You will see it here when it is done'])
    await changed(host, 'checkout', 'round')
    expect(text('current-title')).toBe('Sent')
    begins(w, 'checkout')
    await changed(host, 'checkout', 'round')
    expect(text('current-title')).toMatch(/^Drawing/)
    ends(w, 'checkout', {})
    await changed(host, 'checkout', 'round')
    expect(text('current-title')).toMatch(/^Your 2 notes are done$/)
    // Seen in the app: this one is over.
    w.canvases[0].seen = 99
    await changed(host, 'checkout', 'canvas')
    expect(text('widget-empty')).toBe('No notes to send')
  })
  it('keeps the notes to send when they can’t be sent', async () => {
    await home('current', 'M', only(checkout('draft'), { broken: { 'canvas::notes::send': NEVER } }), { show: 'notes' })
    await host.press('current-send')
    expect(text('current-title')).toBe('2 notes, not sent')
    expect(host.toasts[0]?.text).toMatch(/^Couldn’t send the notes. No answer/)
  })
  it('has nobody to send them to: then somebody is chosen first', async () => {
    const w = only({ ...checkout('draft'), agent: undefined })
    await home('current', 'M', w, { show: 'notes' })
    expect(has('current-send')).toBe(false)
    await host.press('current-choose')
    expect(top()).toMatchObject({ name: 'agent', params: { id: 'checkout' } })
  })
  it('says that nothing is, of what it was set to show', async () => {
    const inst = await home('current', 'S', at('calm'), { show: 'new' })
    for (const [show, said] of [
      ['new', 'Nothing new since you looked'],
      ['drawing', 'Nothing is being drawn'],
      ['notes', 'No notes to send'],
    ]) {
      await host.setWidgetParams(inst, { show })
      expect(text('widget-empty')).toBe(said)
    }
    await host.setWidgetParams(inst, { show: 'any' })
    expect(text('current-title')).toBe('Nothing waits for you')
  })
  it('is about the last one that changed when several are at the same', async () => {
    const calm = (id: string, updated: number) => ({ ...checkout('calm'), id, title: id, updated })
    await home(
      'current',
      'S',
      world({ canvases: [calm('Older', NOW - 9000), calm('Last', NOW), calm('Old', NOW - 5000)] }),
    )
    expect(frame('current').title).toBe('Last')
  })
  it('lets what is new speak before what is drawn, and that before the notes', async () => {
    const w = world({ canvases: acme('draft') })
    await home('current', 'M', w)
    expect(frame('current').title).toBe('Courier map')
    const done = checkout('done')
    w.canvases = w.canvases.map((c) => (c.id === 'checkout' ? done : c))
    await changed(host, 'checkout', 'round')
    expect(frame('current').title).toBe('Checkout, one page')
  })
})

describe('the canvases', () => {
  it('as many as there is room for, first the ones with something for the person', async () => {
    const inst = await home('canvases', 'L')
    const rows = () => host.findAll({ type: 'ListRow' }).map((r) => [r.props?.title, r.props?.subtitle])
    expect(rows()).toHaveLength(5)
    expect(
      rows()
        .slice(0, 2)
        .map(([title]) => title),
    ).toEqual(expect.arrayContaining(['Checkout, one page', 'Courier map']))
    expect(rows()[2]?.[1]).toMatch(/^Today, /)
    expect(frame('canvases').badge).toBe('48')
    await host.resizeWidget(inst, CELLS.M)
    expect(rows()).toHaveLength(2)
  })
  it('opens the one that is tapped', async () => {
    await home('canvases', 'L')
    await host.press('home-courier')
    expect(top()).toMatchObject({ name: 'canvas', params: { id: 'courier' } })
  })
})

describe('one canvas', () => {
  it('goes to the next one, and stays there when another changes', async () => {
    const w = world()
    await home('look', 'L', w)
    const first = frame('look').title
    await host.press('look-next')
    const second = frame('look')
    expect(second.title).not.toBe(first)
    w.canvases = w.canvases.map((c) => (c.title === first ? { ...c, updated: NOW } : c))
    await changed(host, 'checkout')
    expect(frame('look').title).toBe(second.title)
  })
  it('shows its screens whole, over the buttons', async () => {
    await home('look', 'L', at('calm'))
    const shots = host.findAll({ type: 'Image' }).map((s) => [s.props?.width, s.props?.height] as [number, number])
    expect(shots.length).toBeGreaterThan(1)
    expect(shots.reduce((n, [w]) => n + w, 0) + (shots.length - 1) * 10).toBeLessThanOrEqual(CELLS.L.w)
    expect(Math.max(...shots.map(([, h]) => h))).toBeLessThanOrEqual(CELLS.L.h - 44)
  })
  it('plays, or opens at the screen that is tapped', async () => {
    await home('look', 'L', at('calm'))
    await host.press('look-cart')
    expect(top()).toMatchObject({ name: 'canvas', params: { id: 'checkout', board: 'cart' } })
    await host.back()
    await host.press('look-play')
    expect(top()).toMatchObject({ name: 'play', params: { id: 'checkout', board: 'cart' } })
  })
  it('has no way to a next one when it is the only one', async () => {
    await home('look', 'L', at('calm'))
    expect(has('look-next')).toBe(false)
  })
})

describe('a screen kept on Home', () => {
  const kept = { home: { canvas: 'checkout', board: 'addr', title: 'Address' } }
  it('says how one is kept', async () => {
    await home('kept', 'S')
    expect(text('widget-empty')).toBe('Hold a screen of a canvas, and keep it on Home')
  })
  it('fills it from side to side, and opens the canvas there', async () => {
    await home('kept', 'L', at('calm'), {}, kept)
    expect(frame('kept')).toMatchObject({
      title: 'Address',
      subtitle: 'Checkout, one page',
      open: 'canvas',
      openParams: { id: 'checkout', board: 'addr' },
    })
    expect(host.prop('kept-shot', 'width')).toBe(CELLS.L.w)
  })
  it('is always as it is now', async () => {
    const w = at('sent')
    await home('kept', 'L', w, {}, kept)
    const before = JSON.stringify(host.prop('kept-shot', 'file'))
    ends(w, 'checkout', { addr: 'co-addr1' })
    await changed(host, 'checkout', 'round')
    expect(JSON.stringify(host.prop('kept-shot', 'file'))).not.toBe(before)
  })
  it('says that the screen, or its canvas, is gone', async () => {
    const w = at('calm')
    await home('kept', 'L', w, {}, kept)
    w.canvases[0].scene = w.canvases[0].scene.filter((b) => b.id !== 'addr')
    await changed(host, 'checkout')
    expect(text('widget-empty')).toBe('It isn’t on Checkout, one page any more')
    w.canvases = []
    await changed(host, 'checkout', 'canvas')
    expect(text('widget-empty')).toBe('This canvas was deleted')
    expect(frame('kept').open).toBe('root')
  })
  it('shows the one that is kept in the app, at once', async () => {
    let actions: { label: string }[] = []
    let pick = 'Keep it on Home'
    host = await app(at('calm'), {
      ui: {
        actionMenu: (args) => {
          actions = (args as { actions: { label: string }[] }).actions
          return actions.findIndex((a) => a.label === pick)
        },
      },
    })
    await host.mountWidget('kept', {}, CELLS.L)
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.longPress('surface', 'cart')
    await host.tick(300)
    expect(frame('kept').title).toBe('Cart')
    expect(host.storage.get('home')).toEqual({ canvas: 'checkout', board: 'cart', title: 'Cart' })
    pick = 'Take it off Home'
    await host.longPress('surface', 'cart')
    await host.tick(300)
    expect(words(host)).toContain('Hold a screen of a canvas, and keep it on Home')
    expect(host.storage.has('home')).toBe(false)
  })
})
