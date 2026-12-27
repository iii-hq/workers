/**
 * What the app shows when changes are heard in any order, when a read fails,
 * and what that costs the store. With the place of each change, as the worker
 * says it, and without: a Redis user that may not read the clock has none.
 */

import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { acme, FakeState, type Json, order, start, WIDE, words } from './fake'

type Any = Record<string, any>
type Host = Awaited<ReturnType<typeof start>>['host']
const open = (options: Parameters<typeof start>[0] = {}) =>
  start({ page: 'key', params: { scope: 'orders', key: '4801' }, ...options })
const value = (host: Host) => (host.prop('value', 'value') as [Json])[0] as Any
const stored = (fake: FakeState) => fake.get('orders', '4801') as Any
const pins = (...list: [string, string][]) => ({ pins: list.map(([scope, key]) => ({ scope, key })) })
const many = (n: number, value: (i: number) => Json) =>
  Object.fromEntries(Array.from({ length: n }, (_, i) => [`k${10_000 + i}`, value(i)]))
const without = () => {
  const fake = acme()
  fake.ordered = false
  return fake
}
const subtitle = (host: Host) => host.findAll({ type: 'Page' }).at(-1)?.props?.subtitle as string
const MODES = [
  ['with their place', true],
  ['without it', false],
] as const

/** Writes each value (undefined: deletes), and tells them in the order given. */
const burst = async (fake: FakeState, scope: string, key: string, values: (Json | undefined)[], as: number[]) => {
  const events = values.map((value, i) => fake.change(scope, key, value, `shop::w${i}`))
  for (const i of as) await fake.tell(events[i])
}
const ORDERS = [
  [2, 1, 0],
  [2, 0, 1],
  [1, 2, 0],
  [0, 2, 1],
]

describe.each(MODES)('changes made together, heard in any order %s', (_, ordered) => {
  const store = (fake = acme()) => {
    fake.ordered = ordered
    return fake
  }

  it('a key, and a figure of the board, end as the store', async () => {
    for (const as of ORDERS) {
      const { host, fake } = await open({ fake: store() })
      const asked = fake.reads().length
      const now = { ...stored(fake), status: 'cancelled' }
      await burst(fake, 'orders', '4801', [{ a: 1 }, undefined, now], as)
      if (ordered) expect(value(host)).toEqual(now)
      await host.tick(1500)
      expect(value(host)).toEqual(now)
      if (ordered) expect(fake.reads()).toHaveLength(asked)

      const board = await start({ fake: store(), storage: pins(['counters', 'signups-today']) })
      await burst(board.fake, 'counters', 'signups-today', [129, 130, 131], as)
      await board.host.tick(1500)
      expect(board.host.prop('pin-figure', 'text')).toBe('131')
    }
  })

  it('a switch turned off and on by others in an instant stays as it is', async () => {
    const { host, fake } = await start({ fake: store(), storage: pins(['feature-flags', 'checkout-v2']) })
    const on = fake.get('feature-flags', 'checkout-v2') as Any
    await burst(fake, 'feature-flags', 'checkout-v2', [{ ...on, enabled: false }, on], [1, 0])
    await host.tick(1500)
    expect(host.prop('pin-switch', 'checked')).toBe(true)
  })

  it('a list and its count end as the store', async () => {
    for (const as of ORDERS) {
      const { host, fake } = await start({
        fake: store(new FakeState().put('runs', many(900, order))),
        page: 'scope',
        params: { scope: 'runs' },
      })
      const asked = fake.reads().length
      const row = (key: string) => (host.items('table') as Any[]).find((item) => item.key === key)?.cells[0]
      // The page has the greatest keys.
      await burst(fake, 'runs', 'k10896', ['a', undefined, 'b'], as)
      await burst(fake, 'runs', 'k10897', [undefined, 'a', undefined], as)
      // One not read yet.
      await burst(fake, 'runs', 'k10003', [undefined, 'a', undefined], as)
      await host.tick(3000)
      expect([row('k10896'), row('k10897')]).toEqual(['k10896 · b', undefined])
      expect(subtitle(host)).toBe('The first 99 of 898 keys')
      // Gone, written, gone: heard out of order, a key that comes back to what it was is read (see late.test.ts).
      const read = fake
        .reads()
        .slice(asked)
        .flatMap((p) => p.keys)
      if (ordered) expect(read).not.toContain('k10896')
    }
  })

  it('a key of a page still on its way ends as the store', async () => {
    for (const widget of [false, true]) {
      const fake = store()
      fake.hold('entries')
      const { host } = await start({ fake, page: widget ? null : 'scope', params: { scope: 'orders' } })
      if (widget)
        await host.mountWidget('breakdown', { scope: 'orders', field: 'status' }, { size: 'L', w: 360, h: 380 })
      const was = stored(fake)
      await burst(
        fake,
        'orders',
        '4801',
        [
          { ...was, status: 'one' },
          { ...was, status: 'two' },
        ],
        [1, 0],
      )
      await host.tick(1000)
      await fake.release('entries')
      await host.tick(5000)
      if (widget) expect(words(host, 'part')).toEqual(expect.arrayContaining(['two']))
      else {
        const row = (host.items('table') as Any[]).find((item) => item.key === '4801')
        expect(row?.cells.map((cell: Any) => cell?.text ?? cell)).toContain('two')
      }
    }
  })

  it('a key written while it is read for the first time is shown at once', async () => {
    const fake = store()
    fake.hold('entries')
    const { host } = await open({ fake })
    await fake.write('orders', '4801', { ...stored(fake), status: 'one' })
    await fake.release('entries')
    await host.tick(50)
    expect(value(host).status).toBe('one')
  })

  it('the last writer is the one who wrote what it holds', async () => {
    const { host, fake } = await open({ fake: store() })
    const was = stored(fake)
    await burst(
      fake,
      'orders',
      '4801',
      [
        { ...was, status: 'one' },
        { ...was, status: 'two' },
      ],
      [1, 0],
    )
    await host.tick(2000)
    expect(value(host).status).toBe('two')
    const by = words(host).filter((line) => line.startsWith('by '))
    expect(by).toEqual([ordered ? 'by shop::w1' : 'by somebody'])
    await host.edit('value', ['status'], 'shipped')
    await host.tick(500)
    expect(host.findAll('notice')).toEqual([])
  })

  it('a notice names who wrote what it says, or nobody', async () => {
    const { host, fake } = await open({ fake: store() })
    await host.edit('value', ['status'], 'shipped')
    const was = stored(fake)
    await burst(
      fake,
      'orders',
      '4801',
      [
        { ...was, status: 'one' },
        { ...was, status: 'two' },
      ],
      [1, 0],
    )
    await host.tick(2000)
    expect(host.prop('notice', 'headline')).toBe(`${ordered ? 'shop::w1' : 'Somebody'} just changed status`)
  })
})

it('the rows of the Live page go by the place of each change', async () => {
  const { host, fake } = await start({ page: 'live' })
  const was = stored(fake)
  const statuses = ['one', 'two', 'three', 'four']
  const tell = (as: number[]) =>
    burst(
      fake,
      'orders',
      '4801',
      statuses.map((status) => ({ ...was, status })),
      as,
    )
  const shown = () => (host.items('changes') as Any[]).map((row) => row.writer)
  await tell([2, 0, 3, 1])
  await host.tick(1000)
  expect(shown()).toEqual(['shop::w3', 'shop::w2', 'shop::w1', 'shop::w0'])
  // And what came during a pause.
  await host.press('pause')
  await tell([1, 3, 0, 2])
  await host.press('pause')
  await host.tick(1000)
  expect(shown().slice(0, 4)).toEqual(['shop::w3', 'shop::w2', 'shop::w1', 'shop::w0'])
})

it('a clock set back does not stop what is heard', async () => {
  const { host, fake } = await open()
  await fake.write('orders', '4801', { ...stored(fake), status: 'one' })
  // The worker began again, a minute earlier.
  fake.setBack(60_000_000)
  for (const status of ['two', 'three']) {
    await fake.write('orders', '4801', { ...stored(fake), status })
    await host.tick(2500)
    expect(value(host).status).toBe(status)
  }
})

describe('a read that fails', () => {
  it('is asked again, and the key ends as the store', async () => {
    for (const last of ['two', undefined]) {
      const { host, fake } = await open({ fake: without() })
      fake.failReads(2)
      const was = stored(fake)
      await burst(
        fake,
        'orders',
        '4801',
        [{ ...was, status: 'one' }, last && { ...was, status: last }].map((v) => v || undefined),
        [1, 0],
      )
      await host.tick(20_000)
      if (last) expect(value(host).status).toBe(last)
      else expect(words(host, 'nothing')).toContain('It is not there')
      expect(subtitle(host)).toBe('orders')
    }
  })

  it('is asked again for the rows of a table, and for a switch of the board', async () => {
    const list = await start({ fake: without(), page: 'scope', params: { scope: 'orders' } })
    list.fake.failReads(1)
    const was = stored(list.fake)
    await burst(
      list.fake,
      'orders',
      '4801',
      ['one', 'two'].map((status) => ({ ...was, status })),
      [1, 0],
    )
    await list.host.tick(20_000)
    const row = (list.host.items('table') as Any[]).find((item) => item.key === '4801')
    expect(JSON.stringify(row?.cells)).toContain('two')

    const board = await start({ fake: without(), storage: pins(['feature-flags', 'maintenance']) })
    board.fake.failReads(1)
    await burst(board.fake, 'feature-flags', 'maintenance', [true, false, true], [1, 0, 2])
    await board.host.tick(20_000)
    expect(board.host.prop('pin-switch', 'checked')).toBe(true)
  })

  it('is asked less and less often, and the page says it is not live', async () => {
    const { host, fake } = await open({ fake: without() })
    const asked = fake.reads().length
    fake.failReads(Number.POSITIVE_INFINITY)
    await burst(fake, 'orders', '4801', [{ a: 1 }, { a: 2 }], [1, 0])
    await host.tick(1000)
    expect(subtitle(host)).toBe('orders')
    await host.tick(4000)
    expect(subtitle(host)).toBe('orders · not live')
    await host.tick(120_000)
    const tries = fake.calls('entries').slice(-(fake.reads().length - asked))
    expect(tries.length).toBeGreaterThan(5)
    expect(tries.length).toBeLessThan(15)
    fake.failReads(0)
    await host.tick(31_000)
    expect([value(host), subtitle(host)]).toEqual([{ a: 2 }, 'orders'])
  })

  it('the first one too: the page recovers by itself', async () => {
    const fake = acme()
    fake.failReads(1)
    const { host } = await open({ fake })
    await host.tick(5000)
    expect(value(host)).toEqual(stored(fake))
  })

  it('the list read again after a disconnection is asked for until it comes', async () => {
    const { host, fake } = await start({ page: 'scope', params: { scope: 'orders' } })
    await host.env({ online: false })
    fake.change('orders', '4801', 'written meanwhile', null)
    let fails = 2
    fake.overrides.entries = (p) => {
      if (fails-- > 0) throw new HostError('timeout', 'state::entries')
      return fake.own('entries', p)
    }
    await host.env({ online: true })
    await host.tick(200)
    expect(subtitle(host)).toContain('not live')
    await host.tick(20_000)
    expect((host.items('table') as Any[]).find((item) => item.key === '4801')?.cells[0]).toContain('written meanwhile')
    expect(subtitle(host)).not.toContain('not live')
  })
})

describe('a switch whose answer did not come', () => {
  const timeout = () => {
    throw new HostError('timeout', 'state::update')
  }
  it('says nothing is known to be saved, and shows what the store says', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'maintenance']) })
    // It landed, and its answer was lost.
    fake.overrides.update = (p) => {
      fake.change(p.scope, p.key, p.ops[0].value, null)
      return timeout()
    }
    await host.toggle('pin-switch')
    await host.tick(2000)
    expect(host.toasts.at(-1)?.text).toBe(
      "Nothing is known to be saved in maintenance. The engine didn't answer in time.",
    )
    expect(host.prop('pin-switch', 'checked')).toBe(true)
  })

  it('goes back when the write is lost and the read fails for a while', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'maintenance']) })
    fake.overrides.update = timeout
    await host.toggle('pin-switch')
    fake.failReads(3)
    await host.tick(100)
    expect(host.prop('pin-switch', 'checked')).toBe(false)
    await host.tick(30_000)
    expect(host.prop('pin-switch', 'checked')).toBe(fake.get('feature-flags', 'maintenance'))
    expect(subtitle(host)).toContain(' · live')
  })
})

describe('what it costs the store', () => {
  /** Each key written three times in a row, heard last first, for `seconds`; `after` each tenth of one. */
  const storm = async (
    host: Host,
    fake: FakeState,
    keys: string[],
    seconds: number,
    { heard = [2, 1, 0], after = async () => {} } = {},
  ) => {
    for (let t = 0; t < seconds * 1000; t += 100) {
      for (const key of keys)
        await burst(
          fake,
          's',
          key,
          [t + 1, t + 2, t + 3].map((n) => ({ n, status: 'a' })),
          heard,
        )
      await host.tick(100)
      await after()
    }
  }
  /** A store that answers `takes` ms after it was asked, by the app's own clock: `answer` as the clock goes. */
  const slow = (host: Host, fake: FakeState, takes: number) => {
    const from = fake.reads().length
    const asked = () => fake.asked.filter((call) => call.fn === 'state::entries' && call.payload.keys).slice(from)
    fake.hold('entries')
    return {
      asked: () => asked().map((call) => call.at),
      async answer() {
        if (host.clock - (asked().at(-1)?.at ?? host.clock) < takes) return
        await fake.release('entries')
        fake.hold('entries')
      },
    }
  }
  /** Values the storm never writes: none comes back to what it was (see late.test.ts). */
  const busy = () =>
    new FakeState().put(
      's',
      many(200, (n) => ({ n: -n - 1, status: 'a' })),
    )
  const PAGES = [
    ['scope', { page: 'scope', params: { scope: 's' } }],
    ['key', { page: 'key', params: { scope: 's', key: 'k10001' } }],
    ['board', { storage: pins(...Array.from({ length: 24 }, (_, i): [string, string] => ['s', `k${10_000 + i}`])) }],
  ] as const

  it.each(PAGES)('a storm over 50 keys: the page of the %s', async (_, where) => {
    for (const ordered of [true, false]) {
      const fake = busy()
      fake.ordered = ordered
      const { host } = await start({ fake, ...where } as Parameters<typeof start>[0])
      const from = fake.calls('entries').length
      const keys = [...(fake.scopes.get('s')?.keys() ?? [])].slice(0, 50)
      await storm(host, fake, keys, 5)
      const asked = fake.calls('entries').length - from
      if (ordered) expect(asked).toBe(0)
      else expect(asked).toBeLessThanOrEqual(7)
      await host.tick(5000)
      expect(subtitle(host) ?? '').not.toContain('not live')
    }
  })

  it('a key that does not change asks for nothing, whatever its scope does', async () => {
    for (const ordered of [true, false]) {
      const fake = busy()
      fake.ordered = ordered
      const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k10199' } })
      const from = fake.asked.length
      await storm(host, fake, ['k10001', 'k10002'], 3)
      expect(fake.asked.slice(from).filter((call) => call.fn === 'state::entries')).toEqual([])
    }
  })

  it('a slow store is asked less often', async () => {
    const fake = busy()
    fake.ordered = false
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k10001' } })
    const store = slow(host, fake, 500)
    // Changes are heard while each answer is on its way, too.
    await storm(host, fake, ['k10001'], 20, { after: store.answer })
    const asked = store.asked()
    expect(asked.length).toBeGreaterThan(1)
    expect(asked.length).toBeLessThanOrEqual(6)
    for (let i = 1; i < asked.length; i++) expect(asked[i] - (asked[i - 1] + 500)).toBeGreaterThanOrEqual(5000)
  })

  it.each([
    0, 500,
  ])('changes that go on from each other are checked once they stop: a store of %i ms', async (takes) => {
    const fake = busy()
    fake.ordered = false
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k10001' } })
    const store = slow(host, fake, takes)
    const after = async () => {
      expect(subtitle(host)).not.toContain('not live')
      await store.answer()
    }
    await storm(host, fake, ['k10001'], 20, { heard: [0, 1, 2], after })
    expect(store.asked()).toEqual([])
    for (let t = 0; t < 5000; t += 100) {
      await host.tick(100)
      await after()
    }
    expect(store.asked()).toHaveLength(1)
  })

  it.each([0, 500])('a key that goes on changing is checked less and less often: a store of %i ms', async (takes) => {
    const fake = busy()
    fake.ordered = false
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k10001' } })
    const store = slow(host, fake, takes)
    for (let i = 0; i < 30; i++) {
      await fake.write('s', 'k10001', { n: i, status: 'b' })
      for (let t = 0; t < 2000; t += 100) {
        await host.tick(100)
        await store.answer()
        expect(subtitle(host)).not.toContain('not live')
      }
    }
    expect(store.asked().length).toBeLessThanOrEqual(3)
    // One that does not go on from there is asked about at once, all the same.
    const asked = store.asked().length
    fake.change('s', 'k10001', { n: 100, status: 'b' }, null)
    await fake.write('s', 'k10001', { n: 101, status: 'b' })
    await host.tick(500)
    expect(store.asked()).toHaveLength(asked + 1)
  })

  const REACHED = [
    ['key', { page: 'key', params: { scope: 's', key: 'k10199' } }],
    ['scope', { page: 'scope', params: { scope: 's' } }],
  ] as const
  it.each(REACHED)('a key that changes during each check is still live: the page of the %s', async (page, where) => {
    const fake = busy()
    fake.ordered = false
    const { host } = await start({ fake, ...where } as Parameters<typeof start>[0])
    let n = 0
    // In doubt once, so that a list checks it too.
    fake.change('s', 'k10199', { n: ++n, status: 'a' }, null)
    await fake.write('s', 'k10199', { n: ++n, status: 'a' })
    await host.tick(1500)
    const from = fake.reads().length
    const store = slow(host, fake, 3000)
    for (let t = 0; t < 100_000; t += 100) {
      if (t % 2000 === 0) await fake.write('s', 'k10199', { n: ++n, status: 'a' })
      await host.tick(100)
      await store.answer()
      expect(subtitle(host) ?? '').not.toContain('not live')
    }
    const reads = fake.reads().length - from
    expect(reads).toBeGreaterThan(1)
    expect(reads).toBeLessThanOrEqual(5)
    // Once they stop the store has the last word, also of a change never heard, and is asked no more.
    fake.put('s', { k10199: { n: 7777, status: 'a' } })
    for (let t = 0; t < 40_000; t += 100) {
      await host.tick(100)
      await store.answer()
    }
    const last = fake.reads().length
    expect(last - from - reads).toBeLessThanOrEqual(2)
    const held = page === 'key' ? host.prop('value', 'value') : (host.items('table') as Any[])[0]
    expect(JSON.stringify(held)).toMatch(/7,?777/)
    await host.tick(60_000)
    expect(fake.reads()).toHaveLength(last)
  })

  it('a key is read by its name alone, and its neighbours once', async () => {
    const { host, fake } = await open()
    const reads = fake.calls('entries')
    expect(reads.filter((p) => p.keys)).toEqual([{ scope: 'orders', keys: ['4801'] }])
    expect(reads.filter((p) => !p.keys)).toHaveLength(1)
    await host.env({ online: false })
    await host.env({ online: true })
    await host.tick(2000)
    expect(fake.calls('entries').filter((p) => !p.keys)).toHaveLength(1)
  })

  it('what does not fit one answer is asked for again', async () => {
    const fake = busy()
    fake.ordered = false
    fake.sent = 2
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' }, env: WIDE })
    for (let i = 0; i < 5; i++) await burst(fake, 's', `k1019${i}`, [{ n: 1 }, { n: 500 + i }], [1, 0])
    await host.tick(10_000)
    const row = (key: string) => (host.items('table') as Any[]).find((item) => item.key === key)
    expect([0, 1, 2, 3, 4].map((i) => JSON.stringify(row(`k1019${i}`)?.cells).includes(`${500 + i}`))).toEqual(
      Array.from({ length: 5 }, () => true),
    )
  })
})
