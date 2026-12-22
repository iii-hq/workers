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
    await host.press('beside-back')
    await host.settle()
    expect(idsOf(host, REDRIVE)).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe('compras@casa-lume was not there any more')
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
