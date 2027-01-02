/** The library: on a phone, on a fold and on a computer, and what it says when there is nothing or nobody. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP, FOLD, Held, PHONE, words } from './fake'
import { acme, at, checkout, type World, world } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

async function library(w: World = world(), options: Parameters<typeof app>[1] = {}): Promise<void> {
  host = await app(w, options)
  await host.mount('root')
  await host.tick(300)
}
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const pushed = () => {
  const top = host.deck[host.deck.length - 1] as unknown as { name: string; params: unknown }
  return [top.name, top.params]
}

describe('when there is nothing to show', () => {
  it('says how to have a canvas, and opens the Chat with the words ready', async () => {
    await library(world({ canvases: [] }))
    expect(words(host)).toContain('No canvas yet')
    await host.press('ask')
    expect(host.chats).toHaveLength(1)
    expect(JSON.stringify(host.chats[0])).toContain('Draw this on a canvas')
  })
  it('has the ones put away within reach when all of them are', async () => {
    const all = acme().slice(0, 2)
    await library(world({ canvases: all.map((c) => ({ ...c, archived: true })) }))
    expect(words(host)).toContain('No canvas yet')
    await host.press('away')
    expect(pushed()).toEqual(['shelf', { away: true }])
    await host.tick(300)
    expect(host.keys('canvases')).toEqual(['courier', 'checkout'])
  })
  it('says why it can’t be read, and reads again', async () => {
    const w = world({ broken: { 'canvas::list': { code: 'timeout', message: 'x' } } })
    await library(w)
    expect(words(host)).toContain('Couldn’t read the canvases')
    w.broken = {}
    await host.press('retry')
    expect(words(host)).toContain('48 canvases in 6 projects')
  })
  it('waits for the engine and reads once it is back', async () => {
    const w = world({ broken: { 'canvas::list': { code: 'not_connected', message: 'x' } } })
    await library(w, { env: { online: false } })
    expect(host.prop('retry', 'enabled')).toBe(false)
    w.broken = {}
    await host.env({ online: true })
    await host.tick(300)
    expect(words(host)).toContain('48 canvases in 6 projects')
  })
  it('keeps what it shows when a later read fails', async () => {
    const w = world()
    await library(w)
    w.broken = { 'canvas::list': { code: 'timeout', message: 'x' } }
    await changed(host, 'checkout')
    expect(words(host)).toContain('48 canvases in 6 projects')
  })
})

describe('on a phone', () => {
  it('begins with what is new, then what is being drawn, then a shelf for each project', async () => {
    await library()
    expect(host.prop('news-title', 'text')).toBe('Your 3 notes are done')
    expect(host.prop('open-courier', 'subtitle')).toBe('Drawing the 4th of 6 screens')
    const said = words(host)
    expect(said.indexOf('Your 3 notes are done')).toBeLessThan(said.indexOf('Courier map'))
    expect(said.indexOf('Courier map')).toBeLessThan(said.indexOf('acme/shop'))
    expect(said).toContain('8 screens · 14:31')
    await host.press('see')
    expect(pushed()).toEqual(['canvas', { id: 'checkout' }])
  })
  it('has a shelf for each project, the last ones too, and a line for each past the twelfth', async () => {
    const w = world()
    await library(w)
    const shelves = () =>
      ['acme/shop', 'acme/mobile', 'Brand', 'acme/billing', 'acme/site', 'Sent to you'].map((p) => has(`shelf-${p}`))
    expect(shelves()).toEqual([true, true, true, true, true, true])
    for (const [i, c] of w.canvases.entries()) c.project = `acme/p${i % 20}`
    await changed(host, 'checkout')
    expect(words(host)).toContain('acme/p19')
    expect(has('shelf-acme/p11')).toBe(true)
    expect(has('shelf-acme/p12')).toBe(false)
  })
  it('is only shelves on a day with nothing new', async () => {
    await library(world({ canvases: acme('calm').filter((c) => c.id !== 'courier') }))
    expect(has('news')).toBe(false)
    expect(words(host)[0]).toBe('Canvas')
  })
  it('filters by a tag, and lets go of one that nothing has any more', async () => {
    const w = world()
    await library(w)
    await host.press('tag-campaign')
    expect(has('canvas-gift')).toBe(true)
    expect(has('canvas-track')).toBe(false)
    for (const c of w.canvases) c.tags = c.tags.filter((t) => t !== 'campaign')
    await changed(host, 'gift')
    expect(has('canvas-track')).toBe(true)
  })
  it('opens a project with all of its canvases', async () => {
    await library()
    await host.press('all-acme/shop')
    expect(pushed()).toEqual(['shelf', { project: 'acme/shop' }])
    await host.tick(300)
    expect(host.keys('canvases')).toHaveLength(14)
  })
  it('never sends a picture through the script: only what to ask for it', async () => {
    await library()
    const files = host.findAll({ type: 'Image' } as never).map((n) => n.props?.file as { fn: string; key: string })
    expect(files.length).toBeGreaterThan(10)
    expect(files.every((f) => f.fn === 'canvas::file' && f.key)).toBe(true)
    expect(host.findAll({ type: 'Image' } as never).some((n) => n.props?.src)).toBe(false)
  })
  it('says which canvas can’t be read, and that there is no Chromium', async () => {
    await library(
      world({
        unreadable: [{ canvas_id: 'old', folder: '/home/ana/.iii/canvas/old', why: 'canvas.json is not JSON' }],
        noPictures: { code: 'chromium_missing', why: 'no Chromium' },
      }),
    )
    expect(words(host)).toContain('1 canvas can’t be read')
    expect(words(host).join()).not.toContain('/home/ana')
    await host.press('repair')
    expect(host.chats).toEqual([
      {
        text: 'This canvas can’t be read. Repair it, and lose nothing of what is there:\n- /home/ana/.iii/canvas/old: canvas.json is not JSON',
      },
    ])
    expect(words(host)).toContain('The screens have no pictures yet')
  })
  it('looks again at what makes the pictures when the worker says so, once for all the canvases', async () => {
    const w = world({ noPictures: { code: 'chromium_missing', why: 'no Chromium' } })
    await library(w)
    await host.press('install')
    const before = called(host, 'canvas::pictures').length
    for (const id of ['checkout', 'courier', 'tracking'])
      await host.emitObserved('canvas::on-change', { canvas_id: id, what: 'pictures' } as never)
    await host.tick(300)
    expect(called(host, 'canvas::pictures')).toHaveLength(before + 1)
  })
  for (const width of [360, 390, 412])
    it(`shows the beginning of the next canvas at the edge, ${width} wide`, async () => {
      host = await app(world(), { env: { windowClass: 'compact', width, height: 844 } })
      await host.mount('root')
      await host.tick(300)
      let long = 0
      for (const shelf of host.findAll({ type: 'Column' }).filter((n) => /^shelf-/.test(String(n.props?.testTag)))) {
        const ends = host
          .findAll({ type: 'Column' }, { within: shelf.id })
          .filter((n) => /^canvas-/.test(String(n.props?.testTag)))
          .reduce<[number, number][]>((all, n) => {
            const from = all.length ? all[all.length - 1][1] + 18 : 16
            all.push([from, from + Number(n.props?.width)])
            return all
          }, [])
        if ((ends[ends.length - 1]?.[1] ?? 0) <= width) continue
        long++
        const cut = ends.find(([from, to]) => from <= width - 20 && to >= width + 10)
        expect(cut, JSON.stringify([shelf.props?.testTag, ends])).toBeDefined()
      }
      expect(long).toBeGreaterThan(2)
    })
  it('asks once for several changes that come together', async () => {
    await library()
    const before = called(host, 'canvas::list').length
    for (const what of ['boards', 'notes', 'round'])
      await host.emitObserved('canvas::on-change', { canvas_id: 'checkout', what } as never)
    await host.tick(300)
    expect(called(host, 'canvas::list')).toHaveLength(before + 1)
  })
  it('doesn’t read under another page, and does when it is on top again', async () => {
    const w = world()
    await library(w)
    await host.press('search')
    const before = called(host, 'canvas::list').length
    w.canvases[1].title = 'Checkout, shorter'
    await changed(host, 'checkout')
    expect(called(host, 'canvas::list')).toHaveLength(before)
    await host.back()
    await host.tick(300)
    expect(words(host)).toContain('Checkout, shorter')
  })
  it('shows the last answer asked for, whichever comes last', async () => {
    const w = world()
    const hold = new Held(['canvas::list'])
    host = await app(w, { hold })
    await host.mount('root')
    await host.tick(300)
    await hold.let(host, 'canvas::list')
    w.canvases[1].title = 'Second'
    await changed(host, 'checkout')
    w.canvases[1].title = 'Third'
    await changed(host, 'checkout')
    await hold.let(host, 'canvas::list')
    expect(words(host)).not.toContain('Second')
    await hold.let(host, 'canvas::list')
    expect(words(host)).toContain('Third')
  })
  it('keeps each project’s colour on the device', async () => {
    await library()
    expect(host.storage.get('hues')).toMatchObject({ 'acme/shop': 'green', 'acme/mobile': 'purple', Brand: 'amber' })
  })
  it('tells by how long ago when the engine doesn’t know the timezone', async () => {
    await library(world(), { env: { timeZone: 'Mars/Olympus' } })
    expect(words(host)).toContain('3 screens · 2 h ago')
    const asked = called(host, 'canvas::list')
    expect(asked[asked.length - 1]).not.toHaveProperty('viewer_timezone')
  })
  it('reads every page of a library that is longer than one answer', async () => {
    const w = world()
    w.canvases = Array.from({ length: 450 }, (_, i) => ({ ...checkout('calm'), id: `c${i}`, title: `Canvas ${i}` }))
    await library(w)
    expect(words(host)).toContain('450 canvases in 1 project')
    expect(called(host, 'canvas::list').map((p) => p.cursor)).toEqual([undefined, '200', '400'])
    await host.press('all-acme/shop')
    await host.tick(300)
    expect(host.keys('canvases')).toHaveLength(450)
  })
  it('cuts a name of ninety letters, and never the count under it', async () => {
    const w = world()
    w.canvases[1].title = 'x'.repeat(90)
    await library(w)
    expect(host.findAll('canvas-checkout')).toHaveLength(1)
    expect(words(host)).toContain('8 screens · 14:31')
  })
})

describe('what is done with a canvas', () => {
  const menu = async (label: string) => {
    host = await app(world(), {
      env: PHONE,
      ui: {
        actionMenu: (said: { actions: { label: string }[] }) => said.actions.findIndex((a) => a.label === label),
        prompt: () => 'Checkout, two pages',
        confirm: () => true,
      },
    } as never)
    await host.mount('shelf', { project: 'acme/shop' })
    await host.tick(300)
    await host.itemLongPress('canvases', 'checkout')
    await host.settle()
  }
  it('is renamed', async () => {
    await menu('Rename')
    expect(called(host, 'canvas::update')).toEqual([{ canvas_id: 'checkout', title: 'Checkout, two pages' }])
  })
  it('is put away, with a way back', async () => {
    await menu('Put away')
    expect(called(host, 'canvas::update')).toEqual([{ canvas_id: 'checkout', archived: true }])
    expect(host.toasts[host.toasts.length - 1]).toMatchObject({ text: 'Checkout, one page is put away' })
  })
  it('is deleted only after the person says yes', async () => {
    await menu('Delete')
    expect(JSON.stringify(host.dialogs)).toContain('Delete Checkout, one page?')
    expect(called(host, 'canvas::delete')).toEqual([{ canvas_id: 'checkout' }])
    expect(host.toasts[host.toasts.length - 1]?.text).toBe('Deleted Checkout, one page')
  })
})

describe('words on any screen', () => {
  const look = async (text: string, w = world(), env: object = PHONE) => {
    host = await app(w, { env })
    await host.mount('root')
    await host.tick(300)
    if (env === PHONE) await host.press('search')
    await host.type('find', text)
    await host.tick(300)
  }
  it('finds the screens and opens the canvas at one of them', async () => {
    await look('pix')
    expect(host.prop('found', 'text')).toBe('4 screens')
    expect(words(host)).toContain('in 3 canvases')
    const [picture] = host
      .findAll({ type: 'Image' } as never)
      .filter((n) => n.props?.a11yLabel === 'Gift card, Gift cards')
    await host.press(picture.id)
    expect(pushed()).toEqual(['canvas', { id: 'gift', board: 'gf-1-0-0' }])
    expect(host.storage.get('words')).toEqual(['pix'])
  })
  it('says it when no screen has them', async () => {
    await look('zebra')
    expect(words(host)).toContain('No screen says “zebra”')
  })
  it('says why it couldn’t look', async () => {
    await look('pix', world({ broken: { 'canvas::find': { code: 'timeout', message: 'x' } } }))
    expect(host.prop('error', 'tone')).toBe('danger')
  })
  it('lights the screens on the table of a computer', async () => {
    await look('pix', world(), DESKTOP)
    const boards = host.prop('table', 'boards') as { id: string; state?: string }[]
    expect(boards.filter((b) => b.state !== 'planned').map((b) => b.id)).toEqual([
      'checkout/pay',
      'checkout/done',
      'gift/gf-1-0-0',
      'invoice/iv-1-0-0',
    ])
  })
  it('lists the screens on a fold, and shows the canvas of the one picked', async () => {
    await look('pix', world(), FOLD)
    expect(host.keys('hits')).toEqual(['checkout/pay', 'checkout/done', 'gift/gf-1-0-0', 'invoice/iv-1-0-0'])
    await host.itemPress('hits', 'gift/gf-1-0-0')
    expect(host.prop('title', 'text')).toBe('Gift cards')
  })
})

describe('on a fold', () => {
  it('has the list beside the canvas that says something new', async () => {
    await library(world(), { env: FOLD })
    expect(host.prop('title', 'text')).toBe('Checkout, one page')
    await host.itemPress('canvases', 'autumn')
    await host.tick(300)
    expect(host.prop('title', 'text')).toBe('Autumn launch')
    expect(host.prop('beside', 'boards')).toHaveLength(4)
    await host.press('open')
    expect(pushed()).toEqual(['canvas', { id: 'autumn' }])
  })
  it('lists the ones of the last month, and the older ones when they are asked for', async () => {
    await library(world(), { env: FOLD })
    expect(host.keys('canvases').slice(0, 6)).toEqual([
      'head project acme/shop',
      'checkout',
      'track',
      'gift',
      'late',
      'more project acme/shop',
    ])
    await host.itemPress('canvases', 'more project acme/shop')
    expect(host.keys('canvases').slice(5, 8)).toEqual(['returns-in-two-taps', 'wish-list', 'sizes-and-fit'])
  })
  it('goes on with another when the one picked is deleted', async () => {
    const w = world()
    await library(w, { env: FOLD })
    await host.itemPress('canvases', 'autumn')
    w.canvases = w.canvases.filter((c) => c.id !== 'autumn')
    await changed(host, 'autumn', 'canvas')
    expect(host.prop('title', 'text')).toBe('Checkout, one page')
  })
})

describe('on a computer', () => {
  it('goes to a canvas, says its name, and opens it', async () => {
    await library(world(), { env: DESKTOP })
    await host.press('table', 'gift/gf-1-0-0')
    await host.settle()
    expect(host.prop('table', 'selected')).toEqual(['gift/gf-1-0-0', 'gift/gf-2-1-0'])
    expect(words(host)).toContain('2 screens · Wed')
    // Sharper pictures than the library's, from the canvas itself.
    const boards = host.prop('table', 'boards') as { id: string; files?: unknown[] }[]
    expect(boards.find((b) => b.id === 'gift/gf-1-0-0')?.files?.length).toBeGreaterThan(1)
    await host.shortcut('enter')
    expect(pushed()).toEqual(['canvas', { id: 'gift' }])
    await host.back()
    // A second tap on what was gone to opens it too.
    await host.press('table', 'gift/gf-2-1-0')
    expect(pushed()).toEqual(['canvas', { id: 'gift' }])
  })
  it('is laid by project, by tag or by when, and remembers which', async () => {
    await library(world(), { env: DESKTOP })
    const heads = () =>
      (host.prop('table', 'labels') as { id: string; text: string }[])
        .filter((l) => l.id.startsWith('head '))
        .map((l) => l.text)
    expect(heads().slice(0, 3)).toEqual(['acme/shop', 'acme/mobile', 'Brand'])
    await host.select('by', 2)
    expect(heads()).toEqual(['Today', 'This week', 'Earlier'])
    expect(host.storage.get('laid')).toBe('when')
  })
  it('says what is new and what is being drawn at its edge', async () => {
    await library(world(), { env: DESKTOP })
    expect(host.prop('new-checkout', 'title')).toBe('Your 3 notes are done')
    expect(host.prop('new-courier', 'title')).toBe('Drawing the 4th of 6 screens')
    await host.press('new-checkout')
    expect(pushed()).toEqual(['canvas', { id: 'checkout' }])
  })
  it('is laid again only when its shape changes, not at each pixel', async () => {
    await library(world(), { env: DESKTOP })
    const views = () => host.ops.length
    const before = views()
    await host.env({ width: 1370 } as never)
    expect(views()).toBe(before)
  })
  describe('with a few canvases', () => {
    /** The surface came to rest where it was sent, in a free area of so many dp. */
    const rests = (w: number, h: number) => {
      const of = host.prop('table', 'view') as { x: number; y: number; w: number; h: number }
      const zoom = Math.min((w - 48) / of.w, (h - 48) / of.h)
      return host.region('table', [
        of.x + of.w / 2 - w / zoom / 2,
        of.y + of.h / 2 - h / zoom / 2,
        w / zoom,
        h / zoom,
        zoom,
      ])
    }
    const few = () => world({ canvases: acme().slice(0, 4) })
    const places = () =>
      (host.prop('table', 'boards') as { id: string; x: number; y: number }[]).map((b) => [b.id, b.x, b.y])
    it('is laid for the surface there is, and again when that is another one', async () => {
      await library(few(), { env: { ...DESKTOP, width: 1366, height: 1000 } })
      await rests(1366, 760)
      const lying = places()
      // As it was turned: its place is asked for again.
      await host.env({ width: 1024, height: 1342 } as never)
      const before = host.prop('table', 'view')
      await rests(1024, 1150)
      await host.tick(300)
      expect(places()).not.toEqual(lying)
      expect(host.prop('table', 'view')).not.toEqual(before)
      const view = host.prop('table', 'view') as { w: number; h: number }
      expect(view.w / view.h).toBeCloseTo((1024 - 48) / (1150 - 48), 2)
      // A little less of it, as when a line is told over it, changes nothing.
      const upright = places()
      await rests(1024, 1130)
      expect(places()).toEqual(upright)
    })
    it('leaves its words room to be twice as large on a tablet', async () => {
      const between = async (platform: string) => {
        await library(few(), { env: { ...DESKTOP, platform, width: 1024, height: 1342 } as never })
        await rests(1024, 1150)
        const labels = host.prop('table', 'labels') as { id: string; y: number }[]
        const zoom = (1024 - 48) / (host.prop('table', 'view') as { w: number }).w
        const heads = [...new Set(labels.filter((l) => l.id.startsWith('head ')).map((l) => l.y))].sort((a, b) => a - b)
        const names = labels.filter((l) => !l.id.startsWith('head ') && l.y < heads[1]).map((l) => l.y)
        return (heads[1] - Math.max(...names)) * zoom
      }
      expect(await between('ipados')).toBeGreaterThanOrEqual(10 + 2 * 36 + 2 * 22 + 6)
      host.dispose()
      expect(await between('macos')).toBeLessThan(10 + 36 + 22 + 6 + 40)
    })
    it('stays where the person moved it when the window is another one, until all of it is seen again', async () => {
      await library(few(), { env: { ...DESKTOP, width: 1366, height: 1000 } })
      await rests(1366, 760)
      const [lying, view] = [places(), host.prop('table', 'view')]
      await host.region('table', [200, 100, 1366 / 1.2, 760 / 1.2, 1.2])
      await host.env({ width: 1024, height: 1342 } as never)
      await host.region('table', [400, 60, 1024 / 1.2, 1150 / 1.2, 1.2])
      await host.tick(300)
      expect(places()).toEqual(lying)
      expect(host.prop('table', 'view')).toEqual(view)
      await host.shortcut('0')
      await host.tick(300)
      expect(places()).not.toEqual(lying)
      expect(host.prop('table', 'view')).not.toEqual(view)
    })
    it('is laid for the window it is in once two taps beside the canvases show all of it', async () => {
      await library(few(), { env: { ...DESKTOP, width: 1366, height: 1000 } })
      await rests(1366, 760)
      const [lying, view] = [places(), host.prop('table', 'view') as { x: number; y: number; w: number; h: number }]
      await host.region('table', [200, 100, 1024 / 1.2, 1150 / 1.2, 1.2])
      expect(places()).toEqual(lying)
      const zoom = (1024 - 48) / view.w
      const all = (n: number): [number, number, number, number, number] => {
        const near = zoom * n
        return [view.x - 40, view.y - 300, 1024 / near, 1150 / near, near]
      }
      // Much farther than that is the person's own.
      await host.region('table', all(0.6))
      expect(places()).toEqual(lying)
      await host.region('table', all(0.97))
      await host.tick(300)
      expect(places()).not.toEqual(lying)
    })
    it('stays at the canvas gone to as well', async () => {
      await library(few(), { env: { ...DESKTOP, width: 1366, height: 1000 } })
      await rests(1366, 760)
      const lying = places()
      await host.press('table', 'checkout/pay')
      await host.settle()
      const view = host.prop('table', 'view') as { boards: string[]; pad: number }
      expect([view.boards.includes('checkout/pay'), view.pad]).toEqual([true, 72])
      await host.region('table', [200, 100, 1366 / 2, 760 / 2, 2])
      await host.env({ width: 1024, height: 1342 } as never)
      await host.region('table', [400, 60, 1024 / 2, 1150 / 2, 2])
      await host.tick(300)
      expect(places()).toEqual(lying)
      expect(host.prop('table', 'view')).toEqual(view)
    })
    it('reads the ones that are seen near, for pictures that are sharp, once for each time they change', async () => {
      await library(few(), { env: DESKTOP })
      await host.settle()
      const read = () => called(host, 'canvas::get').map((p) => p.canvas_id)
      const first = read()
      expect(first).toContain('courier')
      expect(new Set(first).size).toBe(first.length)
      const boards = host.prop('table', 'boards') as { id: string; files?: unknown[] }[]
      const mine = boards.filter((b) => b.id.startsWith('courier/') && b.files?.length)
      expect(mine.map((b) => (b.files?.length ?? 0) > 1)).toEqual(mine.map(() => true))
      await host.press('table', mine[0].id)
      await host.settle()
      expect(read()).toEqual(first)
    })
    it('reads none of many', async () => {
      await library(world(), { env: DESKTOP })
      await host.settle()
      expect(called(host, 'canvas::get')).toEqual([])
    })
  })
  it('becomes the list when the window is made narrow', async () => {
    await library(world(), { env: DESKTOP })
    await host.env(FOLD)
    await host.tick(300)
    expect(has('table')).toBe(false)
    expect(host.prop('title', 'text')).toBe('Checkout, one page')
  })
})

/** A request, among the ops of a message. */
const CALL = 20

describe('what a reading costs', () => {
  it.each([
    ['a phone', PHONE],
    ['a fold', FOLD],
    ['a computer', DESKTOP],
  ])('draws again only what changed, on %s', async (_, env) => {
    const w = world()
    await library(w, { env })
    /** What the host was told to draw: the reading itself is an op too. */
    const drawn = () => host.ops.filter(([op]) => op !== CALL).length
    const before = drawn()
    await changed(host, 'track')
    expect(drawn()).toBe(before)
    w.canvases.find((c) => c.id === 'track')!.title = 'Where it is'
    await changed(host, 'track')
    expect(drawn() - before).toBeGreaterThan(0)
    expect(drawn() - before).toBeLessThan(6)
  })
  it.each([
    ['a phone', PHONE],
    ['a fold', FOLD],
    ['a computer', DESKTOP],
  ])('is within a step for a thousand canvases, on %s', async (_, env) => {
    const w = world()
    const project = (i: number) => `acme/p${i % 40}`
    w.canvases = Array.from({ length: 1000 }, (_, i) => ({ ...checkout('calm'), id: `c${i}`, project: project(i) }))
    await library(w, { env })
    await changed(host, 'c7')
    expect(host.failed).toBeNull()
    expect(words(host)).toContain('1,000 canvases in 40 projects')
  })
})

it('takes the time of the day by the worker’s clock', async () => {
  const w = world()
  w.canvases[1].updated = at(1, 23, 59)
  await library(w)
  expect(words(host)).toContain('8 screens · Thu')
})
