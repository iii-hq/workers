/** What a tap acts on is what the person had in front of them, once. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { BUSY, LETTERS, ODD, STOCK } from './data'
import { app, called, has, idsOf, only, read, takeAway, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  expect(host.exceptions).toEqual([])
  host.dispose()
})
const REDRIVE = 'queue::redrive-messages'
const DISCARD = 'queue::discard-messages'
const wide = { env: { windowClass: 'wide' as const, width: 1360, height: 840 } }
const open = async (page: string, params: object, w: World, options = {}) => {
  host = await app(w, { stay: true, ui: { confirm: () => true }, ...options })
  await host.mount(page, params as never)
  await host.settle()
}
/** One more gives up in `name`. */
const arrives = (w: World, name: string, id = 'new') => {
  const like = (name === 'emails' ? LETTERS : STOCK)[0]
  w.dead[name].push({ ...like, id, sent_at: Number(like.sent_at) + 9e6, error: BUSY })
  const row = w.queues.find((q) => q.name === name)
  if (row) Object.assign(row, { dlq_depth: Number(row.dlq_depth) + 1, failed: Number(row.failed) + 1 })
}
/** Until the reading that shows what changed, and no longer. */
const reread = async () => {
  const before = called(host, 'queue::overview').length
  for (let i = 0; i < 80 && called(host, 'queue::overview').length === before; i++) await host.tick(100)
  await host.settle()
}
const ids = (all: { id?: unknown }[]) => all.map((l) => l.id)

describe('one that gives up as the finger is on its way', () => {
  it('is left alone, and said (put back the few)', async () => {
    const w = only(['inventory.sync'])
    host = await app(w)
    await host.tick(1500)
    arrives(w, 'inventory.sync')
    await reread()
    expect(read(host, 'names-inventory.sync')).toContain('guarulhos')
    await host.press('back-inventory.sync')
    expect(host.toasts.at(-1)?.text).toBe('3 messages go back in line. 1 more gave up meanwhile: it is still here')
    await host.tick(8000)
    expect(idsOf(host, REDRIVE)).toEqual(ids(STOCK))
  })

  it('goes with the others once it has been seen', async () => {
    const w = only(['inventory.sync'])
    host = await app(w)
    arrives(w, 'inventory.sync')
    await reread()
    await host.tick(1500)
    expect(host.prop('back-inventory.sync', 'text')).toBe('Put back 4')
    await host.press('back-inventory.sync')
    expect(host.toasts.at(-1)?.text).toBe('4 messages go back in line')
  })

  it('is left alone, and said (the sheet)', async () => {
    const w = only(['emails'])
    host = await app(w)
    await host.press('back-emails')
    expect(read(host, 'put-back-lines')).not.toContain('meanwhile')
    arrives(w, 'emails')
    await host.tick(12_000)
    expect(host.prop('put-back-go', 'text')).toBe('Put back 35')
    expect(read(host, 'put-back-lines')).toContain('1 more gave up meanwhile: it stays here.')
    await host.press('put-back-go')
    await host.tick(8000)
    expect(idsOf(host, REDRIVE)).toHaveLength(35)
    expect(idsOf(host, REDRIVE)).not.toContain('new')
  })

  it('is left alone, and said (throw away)', async () => {
    const w = only(['emails'])
    let yes: (sure: boolean) => void = () => undefined
    await open('gave-up', { queue: 'emails' }, w, {
      ui: {
        confirm: () =>
          new Promise<boolean>((resolve) => {
            yes = resolve
          }),
      },
    })
    await host.press('throw')
    arrives(w, 'emails')
    await host.tick(12_000)
    yes(true)
    await host.settle()
    expect(idsOf(host, DISCARD)).toHaveLength(41)
    expect(idsOf(host, DISCARD)).not.toContain('new')
    expect(host.toasts.at(-1)?.text).toBe('41 thrown away. 1 more gave up meanwhile: it is still here')
  })

  it('does not make what expires in the sheet change what goes', async () => {
    const w = only(['emails'])
    host = await app(w)
    await host.press('back-emails')
    await host.tick(3 * 3_600_000)
    expect(host.prop('put-back-go', 'text')).toBe('Put back 35')
  })
})

describe('the message beside the table', () => {
  it('stays when another reading puts another one first', async () => {
    const w = only(['emails'])
    w.dead.emails = LETTERS.filter((l) => l.id !== ODD)
    w.queues[0].dlq_depth = 40
    await open('gave-up', { queue: 'emails' }, w, wide)
    const first = host.prop('letters', 'selected')
    expect(first).toBe(LETTERS[0].id)
    w.dead.emails.push({ ...LETTERS.find((l) => l.id === ODD), sent_at: 1 })
    Object.assign(w.queues[0], { dlq_depth: 41, failed: Number(w.queues[0].failed) + 1 })
    await host.tick(7000)
    expect(has(host, 'letters')).toBe(true)
    expect(host.prop('letters', 'selected')).toBe(first)
  })

  it('that was taken away is not swapped for the next one under the finger', async () => {
    const w = only(['emails'])
    await open('gave-up', { queue: 'emails' }, w, wide)
    await host.tick(1500)
    expect(host.prop('letters', 'selected')).toBe(ODD)
    takeAway(w, 'emails', [ODD])
    await reread()
    expect(host.prop('letters', 'selected')).not.toBe(ODD)
    await tap('beside-back')
    await tap('beside-throw')
    // Nor is what was being typed.
    await host.edit('inside-fields', ['to'], 'compras@casa-lume.example')
    expect(idsOf(host, REDRIVE)).toEqual([])
    expect(idsOf(host, DISCARD)).toEqual([])
    expect(host.prop('beside-back', 'text')).toBe('Put back')
    await host.tick(1500)
    await host.press('beside-back')
    await host.settle()
    expect(idsOf(host, REDRIVE)).toEqual([LETTERS[0].id])
  })
})

describe('two quick taps', () => {
  const twice = async (target: string) => {
    await host.press(target)
    await host.tick(200)
    if (has(host, target) && host.prop(target, 'enabled') !== false) await host.press(target)
    await host.settle()
  }

  it.each([
    ['try-inventory.sync', 'root', {}, {}, REDRIVE, 1],
    ['one-s-1', 'queue', { queue: 'inventory.sync' }, {}, REDRIVE, 1],
    ['put-back', 'message', { queue: 'emails', id: ODD }, {}, REDRIVE, 1],
    ['throw', 'message', { queue: 'emails', id: ODD }, {}, DISCARD, 1],
    ['beside-back', 'gave-up', { queue: 'emails' }, wide, REDRIVE, 1],
    ['beside-throw', 'gave-up', { queue: 'emails' }, wide, DISCARD, 1],
    ['throw', 'gave-up', { queue: 'emails' }, {}, DISCARD, 41],
  ])('on %s (%s) do it once', async (target, page, params, options, fn, n) => {
    const w = world()
    if (page === 'root') host = await app(w, options)
    else await open(page, params, w, options)
    await twice(target)
    expect(called(host, fn)).toHaveLength(1)
    expect(idsOf(host, fn)).toHaveLength(n)
  })

  it('leave the button busy until a reading that began after it', async () => {
    const w = world()
    const gate = () => {
      let open = () => {}
      const slow = new Promise<void>((resolve) => {
        open = resolve
      })
      return { slow, open }
    }
    await open('gave-up', { queue: 'emails' }, w, wide)
    const enabled = () => host.prop('beside-throw', 'enabled')
    const [early, late] = [gate(), gate()]
    w.slow = early.slow
    // The queues are being read, as they were, when it is thrown away.
    await reread()
    w.slow = late.slow
    await host.press('beside-throw')
    await host.settle()
    expect(idsOf(host, DISCARD)).toEqual([ODD])
    early.open()
    await host.tick(3000)
    expect(enabled()).toBe(false)
    expect(host.prop('queues', 'options')).toContain('emails 40')
    w.slow = null
    late.open()
    await host.tick(1500)
    expect(enabled()).toBe(true)
    expect(host.prop('queues', 'options')).toContain('emails 40')
  })

  it('send one message', async () => {
    const w = world({ fate: 'line' })
    await open('send', { topic: 'inventory.sync' }, w)
    await twice('send-go')
    expect(w.published).toHaveLength(1)
  })
})

/** A tap that was on its way when the screen changed: it comes even if the button waits by now. */
const tap = async (tag: string) => {
  // Also in a widget, which is on no page.
  for (const { id } of host.findAll(tag)) await host.emit(id, 'press', []).catch(() => undefined)
  await host.settle()
}

describe('a view that changed by itself', () => {
  const sent = () => [...idsOf(host, REDRIVE), ...idsOf(host, DISCARD)]
  const M = { size: 'M' as const, w: 358, h: 148 }
  const widget = async (w: World) => {
    host = await app(w, { stay: true })
    await host.mountWidget('needs', {}, M)
    await host.tick(3000)
  }

  it('is not acted on in the widget that goes to another queue', async () => {
    const w = only(['inventory.sync', 'thumbnails'])
    w.dead.thumbnails = []
    const other = w.queues.find((q) => q.name === 'thumbnails')
    await widget(w)
    expect(host.prop('needs', 'title')).toBe('inventory.sync')
    w.dead.thumbnails = STOCK.slice(0, 2).map((l, i) => ({ ...l, id: `t-${i}` }))
    Object.assign(other as object, { dlq_depth: 2, failed: Number(other?.failed) + 2 })
    await reread()
    expect(host.prop('needs', 'title')).toBe('thumbnails')
    await tap('try-thumbnails')
    await tap('back-thumbnails')
    await host.tick(8000)
    expect(sent()).toEqual([])
    expect(host.prop('back-thumbnails', 'enabled')).not.toBe(false)
    await host.press('back-thumbnails')
    await host.tick(8000)
    expect(sent()).toEqual(['t-0', 't-1'])
  })

  it('is not acted on in the widget that goes from few to many, nor back', async () => {
    const w = only(['inventory.sync'])
    w.dead['inventory.sync'] = Array.from({ length: 5 }, (_, i) => ({ ...STOCK[0], id: `s${i}` }))
    w.queues[0].dlq_depth = 5
    await widget(w)
    arrives(w, 'inventory.sync')
    await reread()
    expect(host.findAll('try-inventory.sync')).toEqual([])
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual([])
    takeAway(w, 'inventory.sync', ['s0'])
    await reread()
    await tap('try-inventory.sync')
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual([])
  })

  it('is not acted on beside the queues, where the panel follows the one with most', async () => {
    const w = only(['inventory.sync', 'thumbnails'])
    const other = w.queues.find((q) => q.name === 'thumbnails')
    host = await app(w, wide)
    await host.tick(3000)
    expect(host.prop('panel-name', 'text')).toBe('inventory.sync')
    w.dead.thumbnails = Array.from({ length: 4 }, (_, i) => ({ ...STOCK[0], id: `t-${i}` }))
    Object.assign(other as object, { dlq_depth: 4, failed: Number(other?.failed) + 4 })
    await reread()
    expect(host.prop('panel-name', 'text')).toBe('thumbnails')
    await tap('try-thumbnails')
    await tap('back-thumbnails')
    await host.tick(8000)
    expect(sent()).toEqual([])
    // The one the person goes to is theirs at once.
    await host.press('desk-inventory.sync')
    await host.press('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual(ids(STOCK))
  })

  it('is not acted on when a card comes above, or the one above goes', async () => {
    const w = only(['inventory.sync', 'thumbnails'])
    const other = w.queues.find((q) => q.name === 'thumbnails')
    host = await app(w)
    await host.tick(3000)
    w.dead.thumbnails = [{ ...STOCK[0], id: 't-0' }]
    Object.assign(other as object, { dlq_depth: 1, failed: Number(other?.failed) + 1 })
    await reread()
    await tap('back-thumbnails')
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual([])
    takeAway(w, 'thumbnails', ['t-0'])
    await reread()
    expect(has(host, 'card-thumbnails')).toBe(false)
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual([])
    await host.press('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual(ids(STOCK))
  })

  it('counts at once in a page that was just opened', async () => {
    host = await app(only(['inventory.sync']))
    await host.press('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual(ids(STOCK))
  })

  // What a page shows first counts at once, but only that: a change in its first second is a change.
  it.each([
    ['beside the queues', wide, 4],
    ['in a card that comes above', {}, 1],
  ])('is not acted on in the first second either (%s)', async (_, options, n) => {
    const w = only(['inventory.sync', 'thumbnails'])
    const other = w.queues.find((q) => q.name === 'thumbnails')
    w.dead.thumbnails = []
    Object.assign(other as object, { dlq_depth: 0 })
    host = await app(w, options)
    await host.press('send')
    let answer = () => {}
    w.slow = new Promise<void>((resolve) => {
      answer = resolve
    })
    w.dead.thumbnails = Array.from({ length: n }, (_, i) => ({ ...STOCK[0], id: `t-${i}` }))
    Object.assign(other as object, { dlq_depth: n, failed: Number(other?.failed) + n })
    await host.tick(10_000)
    // As it was known when the page is opened; what is new comes a moment later.
    await host.back()
    expect(has(host, 'back-thumbnails')).toBe(false)
    expect(host.prop('back-inventory.sync', 'enabled')).not.toBe(false)
    w.slow = null
    answer()
    for (let i = 0; i < 9 && !has(host, 'back-thumbnails'); i++) await host.tick(100)
    expect(has(host, 'back-thumbnails')).toBe(true)
    await tap('back-thumbnails')
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual([])
    await host.press('back-thumbnails')
    await host.tick(8000)
    expect(sent()).toEqual(Array.from({ length: n }, (_, i) => `t-${i}`))
  })

  it('is not acted on when all of them were swapped for others', async () => {
    const w = only(['inventory.sync'])
    host = await app(w)
    await host.tick(2000)
    const others = STOCK.map((l, i) => ({ ...l, id: `n-${i}` }))
    w.dead['inventory.sync'] = others
    Object.assign(w.queues[0], { dlq_depth: STOCK.length, failed: Number(w.queues[0].failed) + STOCK.length })
    await reread()
    // Not "Put back 0" either: it says how many there are, and waits.
    expect(host.prop('back-inventory.sync', 'text')).toBe(`Put back ${STOCK.length}`)
    expect(host.prop('back-inventory.sync', 'enabled')).toBe(false)
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(idsOf(host, REDRIVE)).toEqual([])
  })

  it('is waited for where the first one gives up long after the page was opened', async () => {
    const w = only(['inventory.sync'])
    w.dead['inventory.sync'] = []
    w.queues[0].dlq_depth = 0
    host = await app(w)
    await host.tick(20_000)
    arrives(w, 'inventory.sync')
    await reread()
    await tap('back-inventory.sync')
    await host.tick(8000)
    expect(sent()).toEqual([])
  })
})

describe('what a button says is what it does', () => {
  const OLD = LETTERS.filter((l) => (l.payload as { data: { template: string } }).data.template === 'password-reset')
  const asked: string[] = []
  const reset = async (w: World, options = {}) => {
    asked.length = 0
    await open('gave-up', { queue: 'emails' }, w, {
      ui: { confirm: (q: { title: string }) => asked.push(q.title) > 0 },
      ...options,
    })
  }

  it('when all of a kind leave, the filter stays and its buttons go', async () => {
    const w = only(['emails'])
    await reset(w)
    await host.press('kind-password-reset')
    expect(host.prop('throw', 'text')).toBe('Throw away 6')
    await host.tick(3000)
    takeAway(w, 'emails', ids(OLD))
    await reread()
    await host.tick(5000)
    expect(has(host, 'throw')).toBe(false)
    expect(has(host, 'put-back')).toBe(false)
    expect(host.prop('kind-password-reset', 'selected')).toBe(true)
    expect(read(host, 'none-of-these')).toBe('None of these is left\n35 other messages gave up in emails.\nShow all 35')
    expect(asked).toEqual([])
    await host.press('show-all')
    expect(host.prop('throw', 'text')).toBe('Throw away 35')
  })

  it('when the ones that were picked leave, it is not about all the others', async () => {
    const w = only(['emails'])
    await reset(w)
    await host.itemEmit('letters', LETTERS[0].id as string, { type: 'Checkbox' }, 'change', [true])
    expect(host.prop('throw', 'text')).toBe('Throw away 1')
    await host.tick(3000)
    takeAway(w, 'emails', [LETTERS[0].id])
    await reread()
    await host.tick(5000)
    expect(has(host, 'throw')).toBe(false)
    expect(host.prop('order', 'text')).toBe('THE ONES YOU PICKED LEFT')
    await host.press('pick-all')
    expect(host.prop('throw', 'text')).toBe('Throw away 40')
  })

  it('on a wide window too', async () => {
    const w = only(['emails'])
    await reset(w, wide)
    for (const i of [0, 1]) await host.check('letters', LETTERS[i].id as string)
    await host.tick(3000)
    expect(host.prop('throw', 'text')).toBe('Throw away 2')
    takeAway(w, 'emails', [LETTERS[0].id, LETTERS[1].id])
    await reread()
    expect(read(host, 'triage-footer')).toContain('The ones you picked left')
    expect(has(host, 'throw')).toBe(false)
    await host.press('pick-none')
    await host.filter('letters', 'template', 'password-reset')
    await host.tick(3000)
    takeAway(w, 'emails', ids(OLD))
    await reread()
    expect(read(host, 'none-of-these')).toContain('None of these is left')
    expect(host.prop('kind-left', 'text')).toBe('password-reset 0')
    await host.press('kind-left')
    expect(has(host, 'none-of-these')).toBe(false)
  })

  it('it says the number it acts on until one that came has been seen', async () => {
    const w = only(['inventory.sync'])
    host = await app(w)
    await host.tick(1500)
    arrives(w, 'inventory.sync')
    await reread()
    expect(host.prop('back-inventory.sync', 'text')).toBe('Put back 3')
    await host.tick(1000)
    expect(host.prop('back-inventory.sync', 'text')).toBe('Put back 4')
    // Fewer is said at once.
    takeAway(w, 'inventory.sync', ['new', STOCK[0].id])
    await reread()
    expect(host.prop('back-inventory.sync', 'text')).toBe('Put back 2')
  })
})

describe('a widget', () => {
  it('asks nothing: a tap that comes late neither', async () => {
    const w = only(['emails'])
    host = await app(w, { stay: true })
    await host.mountWidget('needs', {}, { size: 'L', w: 358, h: 380 })
    await host.tick(3000)
    // Now more gave up than this app reads, and then all that are read are past their time.
    w.dead.emails = Array.from({ length: 420 }, (_, i) => ({ ...LETTERS[i % 41], id: `x${i}` }))
    Object.assign(w.queues[0], { dlq_depth: 420, failed: Number(w.queues[0].failed) + 379 })
    await reread()
    for (const tag of ['back-emails', 'throw-emails']) await tap(tag)
    await host.tick(8000)
    expect(host.findAll('look-emails')).toHaveLength(1)
    expect(host.dialogs).toEqual([])
    expect(host.menus).toEqual([])
    expect(called(host, 'queue::redrive')).toEqual([])
  })
})
