/** What the first look on a real host (Android, compact) changed: the order of the fields, and amounts. */
import { describe, expect, it } from 'vitest'
import { acme, type Json, NOW, start, WIDE, words } from './fake'

type Any = Record<string, any>

/** As the store hands a value: every object's fields in alphabetical order. */
const abc = (value: Json): Json =>
  Array.isArray(value)
    ? value.map(abc)
    : value !== null && typeof value === 'object'
      ? Object.fromEntries(
          Object.keys(value)
            .sort()
            .map((field) => [field, abc(value[field])]),
        )
      : value

const TOTALS = [189.9, 64.5, 312, 98, 41.95, 156.7, 720, 133.2, 88.4, 205]
const STATUS = ['paid', 'pending', 'shipped', 'paid', 'cancelled', 'paid', 'shipped', 'pending', 'paid', 'shipped']
const anOrder = (i: number): Json =>
  abc({
    status: STATUS[i % 10],
    total: TOTALS[i % 10],
    gift: i % 8 === 0,
    paid_at: new Date(NOW - i * 60_000).toISOString(),
    customer: { name: `Customer ${i}`, email: `c${i}@example.com` },
    items: [{ name: `Item ${i}`, qty: 1 + (i % 3), price: 9.9 }],
  })
const shop = () => {
  const fake = acme()
  fake.put('orders', Object.fromEntries(Array.from({ length: 30 }, (_, i) => [`${4800 + i}`, anOrder(i)])))
  return fake
}
const keysOf = (value: unknown) => Object.keys(value as Any)

describe('the fields of a value, by what they tell', () => {
  it('on the key page: choices, numbers, yes or no, times, texts, then objects and lists', async () => {
    const { host } = await start({ fake: shop(), page: 'key', params: { scope: 'orders', key: '4801' } })
    const [value] = host.prop('value', 'value') as Any[]
    expect(keysOf(value)).toEqual(['status', 'total', 'gift', 'paid_at', 'customer', 'items'])
    // Inside, an object's name goes first, and an item of a list begins with it.
    expect(keysOf(value.customer)).toEqual(['name', 'email'])
    expect(keysOf(value.items[0])).toEqual(['name', 'price', 'qty'])
  })

  it('the same in the table and on its cards, and as the line of a key', async () => {
    const wide = await start({ fake: shop(), page: 'scope', params: { scope: 'orders' }, env: WIDE })
    expect((wide.host.prop('table', 'columns') as Any[]).map((c) => c.title)).toEqual([
      'key',
      'status',
      'total',
      'gift',
      'paid_at',
      'customer',
      'items',
    ])
    // A compact window's card shows the second and third columns.
    const compact = await start({ fake: shop(), page: 'scope', params: { scope: 'orders' } })
    expect((compact.host.prop('table', 'columns') as Any[]).slice(1, 3).map((c) => c.title)).toEqual([
      'status',
      'total',
    ])
    const fake = shop()
    fake.put('mixed', { a: abc({ note: 'x', status: 'paid', total: 189.9 }), b: 7 })
    const list = await start({ fake, page: 'scope', params: { scope: 'mixed' } })
    expect((list.host.items('keys') as Any[])[0].preview).toBe('189.9 · x · paid')
  })

  it('a pinned record says its figures before its texts', async () => {
    const fake = acme()
    fake.put('jobs', { nightly: abc({ deleted: 418, finished_at: NOW, runner: 'night', state: 'Done' }) })
    const { host } = await start({ fake, storage: { pins: { pins: [{ scope: 'jobs', key: 'nightly', n: 1 }] } } })
    expect(host.prop('pin-title', 'text')).toBe('Done')
    expect(words(host, 'pin-line')).toEqual(['deleted: 418', 'night'])
  })

  it('rows do not move under the person when the neighbours change', async () => {
    const fake = shop()
    // The scope's page under it: the key's page learns from what it holds, as it changes.
    const { host } = await start({ fake, page: 'scope', params: { scope: 'orders' } })
    await host.mount('key', { scope: 'orders', key: '4801' })
    await host.tick(1000)
    // Ten totals that are words: the field would no longer be a number.
    for (let i = 0; i < 10; i++) {
      await fake.write('orders', `${4810 + i}`, { ...(fake.get('orders', `${4810 + i}`) as Any), total: 'n/a' })
    }
    await host.tick(1000)
    expect(keysOf((host.prop('value', 'value') as Any[])[0])).toEqual([
      'status',
      'total',
      'gift',
      'paid_at',
      'customer',
      'items',
    ])
  })
})

describe('amounts', () => {
  it('a field whose numbers have two decimals at most, some two, shows two', async () => {
    const { host } = await start({ fake: shop(), page: 'key', params: { scope: 'orders', key: '4801' } })
    const hints = host.prop('value', 'hints') as Any[]
    // 200.965, as binary has it.
    expect(hints.find((h) => h.path.join('.') === 'total')).toMatchObject({ decimals: 2, note: 'average 200.96' })
  })

  it('not one that has more decimals itself, nor a field of whole numbers or of one decimal', async () => {
    const fake = shop()
    fake.put('odd', { a: { n: 1.5, m: 2 }, b: { n: 2.25, m: 3 }, c: { n: 0.125, m: 4 } })
    const one = await start({ fake, page: 'key', params: { scope: 'odd', key: 'c' } })
    expect((one.host.prop('value', 'hints') as Any[]).find((h) => h.path[0] === 'n')?.decimals).toBeUndefined()
    const whole = await start({ fake, page: 'key', params: { scope: 'odd', key: 'a' } })
    expect((whole.host.prop('value', 'hints') as Any[]).find((h) => h.path[0] === 'm')?.decimals).toBeUndefined()
    const tenths = await start({ page: 'key', params: { scope: 'orders', key: '4801' } })
    expect((tenths.host.prop('value', 'hints') as Any[]).find((h) => h.path[0] === 'total')?.decimals).toBeUndefined()
  })

  it('the line of a key writes them so too', async () => {
    const fake = shop()
    fake.put('few', { a: abc({ note: 'x', total: 189.9 }), b: abc({ note: 'y', total: 41.95 }), c: 3 })
    const list = await start({ fake, page: 'scope', params: { scope: 'few' } })
    expect((list.host.items('keys') as Any[]).map((r) => r.preview)).toEqual(['189.90 · x', '41.95 · y', '3'])
  })
})
