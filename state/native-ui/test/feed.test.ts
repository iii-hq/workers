import { describe, expect, it } from 'vitest'
import { changedPaths, changeOf, Feed, MAX_ROWS, rateText, readEvent, type StateEvent } from '../src/feed'
import { count } from '../src/format'

const T0 = 1_800_000_000_000
const event = (patch: Partial<StateEvent> = {}): StateEvent => ({
  type: 'updated',
  scope: 'orders',
  key: '4821',
  before: { status: 'pending' },
  after: { status: 'paid' },
  writer: null,
  order: null,
  ...patch,
})

describe('an event', () => {
  it('is read field by field', () => {
    const wire = {
      type: 'state',
      event_type: 'state:updated',
      scope: 's',
      key: 'k',
      old_value: 1,
      new_value: 2,
      writer: { function_id: 'shop::pay', worker_name: 'shop' },
      order: 1_800_000_000_000_000,
    }
    expect(readEvent(wire)).toEqual({
      type: 'updated',
      scope: 's',
      key: 'k',
      before: 1,
      after: 2,
      writer: 'shop::pay',
      order: 1_800_000_000_000_000,
    })
    expect(readEvent({ ...wire, order: undefined })?.order).toBeNull()
    expect(readEvent({ ...wire, writer: { worker_name: 'shop' } })?.writer).toBe('shop')
    expect(readEvent({ ...wire, writer: undefined })?.writer).toBeNull()
    for (const bad of [
      null,
      'x',
      { ...wire, event_type: 'state:other' },
      { ...wire, key: 5 },
      { ...wire, scope: null },
    ])
      expect(readEvent(bad)).toBeNull()
  })

  it('tells a stored null from nothing there', () => {
    const wire = { event_type: 'state:created', scope: 's', key: 'k', old_value: null, new_value: null }
    expect(readEvent(wire)).toMatchObject({ before: undefined, after: null })
    expect(readEvent({ ...wire, event_type: 'state:deleted' })).toMatchObject({ before: null, after: undefined })
  })
})

describe('what changed', () => {
  const diff = (before: StateEvent['before'], after: StateEvent['after']) => {
    const { paths, ends, ...change } = changeOf(event({ before, after }))
    return change
  }

  it('keeps where, for who wrote a field', () => {
    const { paths } = changeOf(event({ before: { a: { b: [1, 2] }, c: 1 }, after: { a: { b: [1, 3] } } }))
    expect(paths).toEqual([['a', 'b', 1], ['c']])
    expect(changeOf(event({ type: 'created', before: undefined })).paths).toEqual([[]])
  })

  it('is only the fields that differ, and how many more', () => {
    expect(diff({ a: 1, b: 2, c: { d: 3, e: 4 } }, { a: 1, b: 5, c: { d: 6, e: 4 } })).toEqual({
      before: { b: 2, c: { d: 3 } },
      after: { b: 5, c: { d: 6 } },
      more: 0,
    })
    const wide = (n: number) => Object.fromEntries([1, 2, 3, 4, 5].map((i) => [`f${i}`, n]))
    expect(diff(wide(1), wide(2))).toEqual({ before: { f1: 1, f2: 1, f3: 1 }, after: { f1: 2, f2: 2, f3: 2 }, more: 2 })
  })

  it('a field that came or went, an item, the whole value, and nothing at all', () => {
    expect(diff({ a: 1 }, { a: 1, b: 2 })).toEqual({ before: {}, after: { b: 2 }, more: 0 })
    expect(diff({ l: [{ q: 1 }, { q: 2 }] }, { l: [{ q: 1 }, { q: 3 }] })).toEqual({
      before: { 'l[1]': { q: 2 } },
      after: { 'l[1]': { q: 3 } },
      more: 0,
    })
    expect(diff({ l: [1] }, { l: [1, 2] })).toEqual({ before: { l: '1 item' }, after: { l: '2 items' }, more: 0 })
    expect(diff(1, 2)).toEqual({ before: 1, after: 2, more: 0 })
    expect(diff({ a: 1 }, { a: 1 })).toEqual({ before: null, after: null, more: 0 })
  })

  it('an item and a field called like it are told apart', () => {
    const value = (n: number) => ({ a: [{ x: n }], 'a[0]': { x: { y: n } } })
    expect(diff(value(1), value(2))).toEqual({
      before: { a: { '[0]': { x: 1 } }, 'a[0]': { x: { y: 1 } } },
      after: { a: { '[0]': { x: 2 } }, 'a[0]': { x: { y: 2 } } },
      more: 0,
    })
    // The same name twice, one in place of the other.
    expect(diff({ a: [1], 'a[0]': 1 }, { a: [2], 'a[0]': 3 })).toMatchObject({
      after: { a: { '[0]': 2 }, 'a[0]': 3 },
    })
  })

  it('long texts are cut where they begin to differ', () => {
    const { before, after } = diff(`${'x'.repeat(5000)}old`, `${'x'.repeat(5000)}new`)
    expect(before).toBe(`…${'x'.repeat(20)}old`)
    expect(after).toBe(`…${'x'.repeat(20)}new`)
  })

  it('keeps little of a large value', () => {
    const big = Object.fromEntries(Array.from({ length: 5000 }, (_, i) => [`k${i}`, 'y'.repeat(500)]))
    for (const c of [event({ type: 'created', before: undefined, after: big }), event({ before: {}, after: big })])
      expect(JSON.stringify(changeOf(c)).length).toBeLessThan(2500)
  })

  it('counts all the differences, also past the ones it lists', () => {
    expect(changedPaths({ a: 1, b: 1, c: 1 }, { a: 2, b: 2, d: 1 }, 1)).toEqual({
      paths: [['a']],
      total: 4,
      cut: false,
    })
  })

  it('says when a value was too large to compare whole, and never that nothing changed', () => {
    const big = (last: number) => ({ list: [...Array(30_000).fill(1), last] })
    expect(diff(big(1), big(2))).toEqual({
      before: undefined,
      after: undefined,
      more: 0,
      cut: true,
    })
    expect(diff({ n: 1, ...big(1) }, { n: 2, ...big(2) })).toEqual({
      before: { n: 1 },
      after: { n: 2 },
      more: 0,
      cut: true,
    })
  })
})

describe('the feed', () => {
  it('counts what came, and says nothing before the first change', () => {
    const feed = new Feed(T0)
    expect(feed.minute()).toBeNull()
    expect(feed.lastOf('orders')).toBeNull()
    expect(feed.pulse('orders')).toBeNull()
    for (let i = 0; i < 12; i++) feed.add(event(), T0 + i * 1000)
    expect(feed.rate(T0 + 20_000)).toEqual({ writes: 12, seconds: 20 })
    expect(feed.rate(T0 + 65_000)).toEqual({ writes: 6, seconds: 60 })
    expect(feed.rate(T0 + 600_000)).toEqual({ writes: 0, seconds: 60 })
  })

  it('a minute by seconds, up to the last one that had a change', () => {
    const feed = new Feed(T0)
    feed.add(event(), T0)
    feed.add(event({ type: 'created' }), T0 + 100)
    feed.add(event({ type: 'deleted' }), T0 + 3000)
    const minute = feed.minute()
    expect(minute?.at).toBe(T0 + 3000)
    expect(minute?.updated.slice(-4)).toEqual([1, 0, 0, 0])
    expect(minute?.created.slice(-4)).toEqual([1, 0, 0, 0])
    expect(minute?.deleted.slice(-4)).toEqual([0, 0, 0, 1])
    feed.add(event(), T0 + 100_000)
    expect(feed.minute()?.deleted).toEqual(new Array(60).fill(0))
  })

  it('a pause holds the list, and counts by scope what arrives', () => {
    const feed = new Feed(T0)
    feed.add(event({ key: 'a' }), T0)
    feed.pause()
    feed.add(event({ key: 'b' }), T0 + 1)
    feed.add(event({ key: 'c', scope: 'sessions' }), T0 + 2)
    expect(feed.list().map((r) => r.key)).toEqual(['a'])
    expect([feed.waiting(), feed.waiting('orders'), feed.waiting('sessions'), feed.waiting('x')]).toEqual([2, 1, 1, 0])
    // The counts do not stop.
    expect(feed.rate(T0 + 2).writes).toBe(3)
    expect(feed.ofKey('orders', 'b')).toHaveLength(1)
    feed.resume()
    expect(feed.list().map((r) => r.key)).toEqual(['c', 'b', 'a'])
    expect(feed.list('orders').map((r) => r.key)).toEqual(['b', 'a'])
    expect(feed.waiting()).toBe(0)
  })

  it('counts by kind what arrives in a pause, also past what it keeps', () => {
    const feed = new Feed(T0)
    feed.pause()
    for (let i = 0; i < MAX_ROWS + 1; i++) feed.add(event(), T0 + i)
    feed.add(event({ type: 'created', scope: 'sessions' }), T0)
    expect([feed.waiting(null, 'updated'), feed.waiting('orders', 'updated')]).toEqual([MAX_ROWS + 1, MAX_ROWS + 1])
    expect([feed.waiting(null, 'created'), feed.waiting('orders', 'created')]).toEqual([1, 0])
    expect([feed.waiting(), feed.waiting('orders')]).toEqual([MAX_ROWS + 2, MAX_ROWS + 1])
    feed.resume()
    expect([feed.waiting(null, 'updated'), feed.dropped]).toEqual([0, 2])
  })

  it('the changes of a key go by their places, also the ones of a pause', () => {
    const feed = new Feed(T0)
    const change = (order: number, writer: string) => feed.add(event({ order, writer }), T0)
    change(10, 'w10')
    change(12, 'w12')
    feed.pause()
    change(13, 'w13')
    change(11, 'w11')
    expect(feed.ofKey('orders', '4821').map((row) => row.writer)).toEqual(['w13', 'w12', 'w11', 'w10'])
    // The list on screen does not move.
    expect(feed.list().map((row) => row.writer)).toEqual(['w12', 'w10'])
  })

  it('drops the oldest past its limit, and says how many', () => {
    const feed = new Feed(T0)
    for (let i = 0; i < MAX_ROWS + 10; i++) feed.add(event({ key: `${i}` }), T0 + i)
    expect(feed.list()).toHaveLength(MAX_ROWS)
    expect(feed.dropped).toBe(10)
    feed.pause()
    for (let i = 0; i < MAX_ROWS + 5; i++) feed.add(event(), T0 + i)
    expect(feed.waiting()).toBe(MAX_ROWS + 5)
    feed.resume()
    expect(feed.dropped).toBe(10 + 5 + MAX_ROWS)
    expect(new Set(feed.list().map((r) => r.id)).size).toBe(MAX_ROWS)
  })

  it("a scope's minute, and the scopes by activity", () => {
    const feed = new Feed(T0)
    feed.add(event({ scope: 'quiet' }), T0)
    for (const at of [0, 1000, 12_000]) feed.add(event(), T0 + at)
    expect(feed.scopes()).toEqual(['orders', 'quiet'])
    expect(feed.lastOf('orders')).toBe(T0 + 12_000)
    const pulse = feed.pulse('orders')
    expect(pulse?.bars.slice(-3)).toEqual([2, 0, 1])
    for (let i = 0; i < 200; i++) feed.add(event(), T0 + i * 5000)
    expect(feed.pulse('orders')?.bars).toHaveLength(12)
  })

  it('what nobody watched is a gap, and the counts start over', () => {
    const feed = new Feed(T0)
    feed.add(event({ key: 'a' }), T0)
    feed.add(event({ key: 'a' }), T0 + 1000)
    feed.stop(T0 + 2000)
    feed.start(T0 + 62_000)
    expect([feed.minute(), feed.lastOf('orders'), feed.ofKey('orders', 'a')]).toEqual([null, null, []])
    feed.add(event({ key: 'a' }), T0 + 63_000)
    const rows = feed.list()
    expect(rows).toHaveLength(3)
    expect([feed.awayBetween(rows[0], rows[1]), feed.awayBetween(rows[1], rows[2])]).toEqual([60_000, 0])
    expect(feed.rate(T0 + 64_000)).toEqual({ writes: 1, seconds: 2 })
    expect(feed.ofKey('orders', 'a')).toHaveLength(1)
    expect(feed.changesOf('orders')).toBe(1)
  })

  it('a clock set back breaks nothing', () => {
    const feed = new Feed(T0)
    feed.add(event(), T0 + 5000)
    feed.add(event(), T0)
    expect(feed.minute()?.updated.slice(-1)).toEqual([2])
    expect(feed.rate(T0).writes).toBe(2)
  })
})

it('the rate in words', () => {
  expect(rateText({ writes: 44, seconds: 60 })).toEqual({ value: '44', unit: 'writes a minute' })
  expect(rateText({ writes: 1, seconds: 8 })).toEqual({ value: '1', unit: 'write in 8 s' })
  expect(count(1234567)).toBe('1,234,567')
})
