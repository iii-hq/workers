/**
 * Where the places of changes alone would mislead: a page that has read
 * nothing yet, a store whose places go back, a scope whose keys come and go,
 * and a read that took long. A doubt costs a read, never a wrong screen.
 */

import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { acme, FakeState, type Json, start, WIDE, words } from './fake'

type Any = Record<string, any>
type Host = Awaited<ReturnType<typeof start>>['host']
const shown = (host: Host) => (host.findAll('value').at(-1)?.props?.value as [Json] | undefined)?.[0] as Any
const list = (host: Host) => (host.findAll('keys').length ? 'keys' : 'table')
const opens = (host: Host) => async (key: string) =>
  list(host) === 'keys' ? host.itemPress('keys', key) : host.select('table', key)
const rows = (host: Host) => (host.items(list(host)) as Any[]).map((row) => row.key ?? row.title)
const flags = (fake: FakeState) => fake.get('feature-flags', 'new-search') as Any

describe('a page that has read nothing yet', () => {
  it('reads the store, whatever it hears before the read can go', async () => {
    const { host, fake } = await start({ page: 'scope', params: { scope: 'feature-flags' } })
    const open = opens(host)
    fake.hold('entries')
    await open('maintenance')
    await host.tick(300)
    await host.back()
    await host.tick(50)
    const was = flags(fake)
    const first = fake.change('feature-flags', 'new-search', { ...was, owner: 'ana' }, 'search::a')
    const last = fake.change('feature-flags', 'new-search', { ...was, owner: 'bia' }, 'search::b')
    await fake.tell(last)
    await open('new-search')
    await host.tick(20)
    // Heard while the read of `maintenance` holds the store: the last one by its place, for now.
    await fake.tell(first)
    await fake.release('entries')
    await host.tick(10_000)
    expect(shown(host)).toEqual(flags(fake))
    expect(fake.reads('new-search').length).toBeGreaterThan(0)
  })

  it('reads the store when two or three late changes come before the read can go', async () => {
    for (const late of [2, 3]) {
      const { host, fake } = await start({ page: 'scope', params: { scope: 'feature-flags' } })
      const open = opens(host)
      fake.hold('entries')
      await open('maintenance')
      await host.tick(300)
      await host.back()
      await host.tick(50)
      const was = flags(fake)
      const owners = ['ana', 'bia', 'carla', 'dora'].slice(0, late + 1)
      const changes = owners.map((owner) => fake.change('feature-flags', 'new-search', { ...was, owner }, 'search::a'))
      // The last one is told before the page opens; the others come late, after the first of them was taken.
      await fake.tell(changes[late])
      await open('new-search')
      await host.tick(20)
      for (const change of changes.slice(0, -1)) await fake.tell(change)
      await fake.release('entries')
      await host.tick(120_000)
      expect([late, shown(host).owner]).toEqual([late, owners.at(-1)])
      expect(fake.reads('new-search').length).toBeGreaterThan(0)
    }
  })
})

describe('a store whose places go back', () => {
  it('a change that begins where the key is is read, not dropped', async () => {
    for (const back of [3_000_000, 12_000_000]) {
      const { host, fake } = await start({ page: 'key', params: { scope: 'feature-flags', key: 'new-search' } })
      const was = flags(fake)
      await fake.write('feature-flags', 'new-search', { ...was, owner: 'from-a' }, 'search::a')
      await host.tick(500)
      // A second worker whose clock is behind, or a store that came back with an older clock.
      fake.setBack(back)
      await fake.write('feature-flags', 'new-search', { ...was, owner: 'from-b' }, 'search::b')
      await host.tick(5000)
      expect(shown(host).owner).toBe('from-b')
      expect(words(host)).not.toContain('Not live')
    }
  })

  it('changes taken as late are read when one goes on from what comes after them', async () => {
    const { host, fake } = await start({ page: 'key', params: { scope: 'feature-flags', key: 'new-search' } })
    const was = flags(fake)
    await host.tick(500)
    const reads = fake.reads('new-search').length
    // Each change gets a place further back, as from a store whose clock steps back with each write.
    const first = fake.change('feature-flags', 'new-search', { ...was, owner: 'ana' }, 'search::a')
    fake.setBack(3_000_000)
    const second = fake.change('feature-flags', 'new-search', { ...was, owner: 'ana', team: 'search' }, 'search::b')
    fake.setBack(3_000_000)
    const third = fake.change('feature-flags', 'new-search', { ...was, owner: 'bia', team: 'search' }, 'search::c')
    // The last two come first: older than what was read, and not going on from it, they look late.
    await fake.tell(third)
    await fake.tell(second)
    await fake.tell(first)
    await host.tick(5000)
    expect(shown(host)).toEqual(flags(fake))
    expect(fake.reads('new-search').length).toBeGreaterThan(reads)
  })

  it('what the person saved stays on screen', async () => {
    const { host, fake } = await start({ page: 'key', params: { scope: 'feature-flags', key: 'new-search' } })
    const was = flags(fake)
    await fake.write('feature-flags', 'new-search', { ...was, owner: 'search-team' }, 'search::own')
    await host.tick(500)
    fake.setBack(3_000_000)
    await host.edit('value', ['enabled'], true)
    await host.press('save')
    await host.tick(5000)
    expect(flags(fake)).toEqual({ enabled: true, owner: 'search-team' })
    expect(shown(host)).toEqual(flags(fake))
    expect(host.findAll('save')).toHaveLength(0)
  })

  it('what the person saved stays on screen when its event comes during the read after it', async () => {
    const { host, fake } = await start({ page: 'key', params: { scope: 'feature-flags', key: 'new-search' } })
    const was = flags(fake)
    await fake.write('feature-flags', 'new-search', { ...was, owner: 'search-team' }, 'search::own')
    await host.tick(500)
    fake.setBack(3_000_000)
    // The save's event waits, and the read that follows the save is out when it comes.
    const tell = fake.tell.bind(fake)
    const told: Any[] = []
    fake.overrides.update = (p) => {
      fake.tell = async (event) => void told.push(event)
      const answer = fake.own('update', p)
      fake.tell = tell
      fake.hold('entries')
      return answer
    }
    await host.edit('value', ['enabled'], true)
    await host.press('save')
    await host.tick(1000)
    expect(fake.reads('new-search').length).toBeGreaterThan(0)
    for (const event of told) await fake.tell(event)
    await fake.release('entries')
    await host.tick(500)
    expect(shown(host)).toEqual({ enabled: true, owner: 'search-team' })
    await host.tick(30_000)
    expect(flags(fake)).toEqual({ enabled: true, owner: 'search-team' })
    expect(shown(host)).toEqual(flags(fake))
    expect(host.findAll('save')).toHaveLength(0)
  })

  it('a row of the scope is read, not dropped', async () => {
    const { host, fake } = await start({ page: 'scope', params: { scope: 'feature-flags' } })
    const was = flags(fake)
    await fake.write('feature-flags', 'new-search', { ...was, owner: 'from-a' }, 'search::a')
    await host.tick(500)
    fake.setBack(3_000_000)
    await fake.write('feature-flags', 'new-search', { ...was, owner: 'from-b' }, 'search::b')
    await host.tick(5000)
    expect(JSON.stringify(host.items(list(host)))).toContain('from-b')
  })
})

describe('a value that comes back to what it was', () => {
  // Off and on again in an instant, heard on first: the off goes on from what is known, as a change of a
  // store whose places went back does. Only a read tells them apart.
  it('heard out of order, costs one read', async () => {
    const { host, fake } = await start({ storage: { pins: [{ scope: 'feature-flags', key: 'checkout-v2' }] } })
    const on = fake.get('feature-flags', 'checkout-v2') as Any
    const read = fake.reads('checkout-v2').length
    const off = fake.change('feature-flags', 'checkout-v2', { ...on, enabled: false }, 'flags::a')
    const back = fake.change('feature-flags', 'checkout-v2', on, 'flags::b')
    await fake.tell(back)
    await fake.tell(off)
    await host.tick(3000)
    expect(host.prop('pin-switch', 'checked')).toBe(true)
    expect(fake.reads('checkout-v2')).toHaveLength(read + 1)
  })
})

describe('a scope whose keys come and go', () => {
  const churn = async (count: number, more: (fake: FakeState) => Promise<void>) => {
    const fake = new FakeState().put('sessions', { keep: { user: 'ana' } })
    const { host } = await start({ fake, page: 'scope', params: { scope: 'sessions' } })
    let n = 0
    const pair = async () => {
      const i = n++
      await fake.write('sessions', `s${i}`, { user: `u${i}` }, 'auth::login')
      await fake.write('sessions', `s${i}`, undefined, 'auth::logout')
    }
    for (let i = 0; i < count; i++) {
      await pair()
      if (i % 500 === 0) await host.tick(50)
    }
    await more(fake)
    return { host, fake, pair }
  }

  it('a new key heard a moment late is shown, and costs no read', async () => {
    let late = {} as Any
    const { host, fake, pair } = await churn(7999, async (fake) => {
      late = fake.change('sessions', 'late', { user: 'bia' }, 'auth::login')
    })
    await pair()
    await fake.tell(late)
    await host.tick(5000)
    expect(rows(host)).toEqual(['late', 'keep'])
    expect(fake.reads()).toHaveLength(0)
  }, 300_000)

  it('the places of keys gone long ago are let go, and a late key still counts', async () => {
    let late = {} as Any
    const { host, fake, pair } = await churn(3999, async (fake) => {
      // Eleven seconds on: what went before is let go.
      fake.setBack(-11_000_000)
      late = fake.change('sessions', 'late', { user: 'bia' }, 'auth::login')
    })
    await pair()
    await fake.tell(late)
    await host.tick(5000)
    expect(rows(host)).toEqual(['late', 'keep'])
    expect(fake.reads()).toHaveLength(0)
  }, 300_000)

  it('a key heard after thousands of others came and went is read', async () => {
    let late = {} as Any
    const { host, fake } = await churn(0, async (fake) => {
      late = fake.change('sessions', 'late', { user: 'bia' }, 'auth::login')
    })
    let n = 0
    for (let i = 0; i < 8200; i++) {
      await fake.write('sessions', `t${n}`, { user: 'x' }, 'auth::login')
      await fake.write('sessions', `t${n++}`, undefined, 'auth::logout')
      if (i % 500 === 0) await host.tick(50)
    }
    await fake.tell(late)
    await host.tick(5000)
    expect(rows(host)).toEqual(['late', 'keep'])
  }, 300_000)
})

describe('a read that took long', () => {
  it('does not hold the next one back for more than half a minute', async () => {
    const fake = acme()
    fake.ordered = false
    const { host } = await start({ fake, page: 'key', params: { scope: 'feature-flags', key: 'new-search' } })
    const was = flags(fake)
    const told = async (a: string, b: string) => {
      const first = fake.change('feature-flags', 'new-search', { ...was, owner: a }, 'search::a')
      const second = fake.change('feature-flags', 'new-search', { ...was, owner: b }, 'search::b')
      await fake.tell(second)
      await fake.tell(first)
    }
    // Heard out of order: a doubt, and its read takes twenty seconds.
    fake.hold('entries')
    await told('one', 'two')
    await host.tick(20_000)
    await fake.release('entries')
    await host.tick(1000)
    const before = fake.reads().length
    await told('three', 'four')
    await host.tick(31_000)
    expect(fake.reads().length).toBeGreaterThan(before)
    expect(shown(host).owner).toBe('four')
  })
})

describe('a value the list does not keep', () => {
  const wide = (n: number) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`f${i}`, i]))

  it('says what its page does with it', async () => {
    const fake = acme().put('sessions', {
      json: wide(5000),
      long: 'x'.repeat(300_000),
      wide: wide(12_000),
    })
    const { host } = await start({ fake, page: 'scope', params: { scope: 'sessions' } })
    const preview = (key: string) => (host.items('keys') as Any[]).find((row) => row.title === key)?.preview
    expect(preview('json')).toBe('Over 3,000 fields: its page shows it as JSON, read-only')
    expect(preview('long')).toBe('Over 300 KB: shown on its page')
    expect(preview('wide')).toBe('Too large to show (over 10,000 fields)')
  })
})

describe('a change whose place is not known', () => {
  it('is checked with the store, though it begins where the key is', async () => {
    const fake = new FakeState().put('s', { k: 'A' })
    fake.ordered = false
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k' } })
    const there = fake.change('s', 'k', 'B', null)
    await fake.tell(fake.change('s', 'k', 'A', null))
    await host.tick(3000)
    expect(shown(host)).toBe('A')
    // The first of the two, heard after the store was asked.
    await fake.tell(there)
    await host.tick(3000)
    expect(shown(host)).toBe('A')
  })
})

describe('a list whose changes have no place', () => {
  it('ends as the store when the first of two changes is heard long after the second', async () => {
    const fake = new FakeState().put('s', { k: { is: 'A' }, other: { is: 'C' } })
    fake.ordered = false
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
    const row = () => JSON.stringify((host.items('table') as Any[]).find((item) => item.key === 'k')?.cells)
    const there = fake.change('s', 'k', { is: 'B' }, null)
    await fake.tell(fake.change('s', 'k', { is: 'A' }, null))
    await host.tick(3000)
    expect(row()).toContain('A')
    await fake.tell(there)
    await host.tick(3000)
    expect(row()).toContain('A')
    expect(row()).not.toContain('B')
  })

  it('ends as the store when the count was asked for between two changes', async () => {
    const fake = new FakeState().put(
      's',
      Object.fromEntries(Array.from({ length: 700 }, (_, i) => [`k${1000 + i}`, { is: 'A' }])),
    )
    fake.ordered = false
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
    const row = () => JSON.stringify((host.items('table') as Any[])[0])
    // The count is asked for with this key, and the answer has its next change before that is heard.
    await fake.write('s', 'k9', { is: 'A' })
    const there = fake.change('s', 'k9', { is: 'B' }, null)
    await host.tick(2000)
    expect(row()).toContain('B')
    await fake.write('s', 'k9', { is: 'A' })
    await fake.tell(there)
    await host.tick(3000)
    expect(row()).toContain('"k9","A"')
  })

  it('a value too large to be sent is not asked for at each change', async () => {
    const large = (n: number) => `${n}`.repeat(200_001)
    const fake = new FakeState().put('s', { k: large(0), other: 'C' })
    fake.large.set('s/k', 9_000_000)
    fake.ordered = false
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
    // In doubt once.
    fake.change('s', 'k', 'small', null)
    await fake.write('s', 'k', 'other')
    await host.tick(4000)
    for (let i = 0; i < 40; i++) {
      await fake.write('s', 'k', large(i % 10))
      await host.tick(4000)
    }
    expect(fake.reads().length).toBeLessThanOrEqual(6)
  })

  it('does not ask about changes heard in order', async () => {
    const fake = new FakeState().put('s', Object.fromEntries(Array.from({ length: 90 }, (_, i) => [`k${i}`, { n: 0 }])))
    fake.ordered = false
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
    for (let n = 1; n < 4; n++) {
      for (let i = 0; i < 90; i++) await fake.write('s', `k${i}`, { n })
      await host.tick(2000)
    }
    expect(fake.reads()).toEqual([])
  })
})

describe('a read that fails while a key goes on changing', () => {
  it.each(['key', 'scope'])('leaves the page not live, as before the change: the page of the %s', async (page) => {
    const fake = new FakeState().put('s', { k: { is: 'A' }, other: { is: 'C' } })
    fake.ordered = false
    const { host } = await start({ fake, page, params: { scope: 's', ...(page === 'key' ? { key: 'k' } : {}) } })
    const says = () => host.findAll({ type: 'Page' }).at(-1)?.props?.subtitle as string
    // One that does not go on from there, and while the store is asked one that does.
    const read = fake.reads().length
    fake.hold('entries')
    fake.change('s', 'k', { is: 'B' }, null)
    await fake.write('s', 'k', { is: 'A' })
    await host.tick(200)
    expect(fake.reads()).toHaveLength(read + 1)
    await fake.write('s', 'k', { is: 'D' })
    await host.tick(1500)
    await fake.release('entries', new HostError('timeout', 'state::entries'))
    fake.failReads(100)
    await host.tick(4000)
    expect(says()).toContain('not live')
    fake.failReads(0)
    await host.tick(35_000)
    expect(says()).not.toContain('not live')
  })
})

describe('how many keys there are', () => {
  const thousand = (more: Record<string, Json> = {}) =>
    new FakeState().put('s', {
      ...more,
      ...Object.fromEntries(Array.from({ length: 1000 }, (_, i) => [`k${1000 + i}`, { n: i }])),
    })
  const says = (host: Host) => host.findAll({ type: 'Page' }).at(-1)?.props?.subtitle as string

  it.each([true, false])('is asked for once, however many go unseen (places: %s)', async (ordered) => {
    const nulls = Object.fromEntries(Array.from({ length: 1000 }, (_, i) => [`a${i}`, null]))
    const fake = thousand(nulls)
    fake.ordered = ordered
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
    expect(says(host)).toContain('2,000 keys')
    for (let i = 0; i < 2000; i++) {
      // Half of them were there. Nothing before them says which.
      await fake.tell(fake.change('s', `a${i}`, undefined, null))
      if (i % 100 === 0) await host.tick(100)
    }
    // One on screen heard not to go on from what is there waits for none of them.
    fake.change('s', 'k1990', { n: -1 }, null)
    const event = fake.change('s', 'k1990', { n: -2 }, null)
    if (ordered) event.order = 1
    await fake.tell(event)
    await host.tick(1500)
    expect(fake.reads('k1990')).toHaveLength(1)
    for (let t = 0; t < 10_000; t += 100) {
      await host.tick(100)
      expect(says(host)).not.toContain('not live')
    }
    expect(says(host)).toContain('1,000 keys')
    expect(fake.reads().length).toBeLessThanOrEqual(2)
  })

  it.each([500, 2000])('is asked for now and then while they go, one each %i ms', async (every) => {
    const { host, fake } = await start({ fake: thousand(), page: 'scope', params: { scope: 's' } })
    for (let t = 0; t < 70_000; t += every) {
      await fake.tell(fake.change('s', 'a', undefined, null))
      await host.tick(every)
    }
    expect(fake.reads().length).toBeGreaterThanOrEqual(2)
    expect(fake.reads().length).toBeLessThanOrEqual(4)
  })

  it('without places, is checked once the keys stop coming and going', async () => {
    const fake = thousand()
    fake.ordered = false
    const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
    // Made before the page counted them, and heard after.
    const late = Array.from({ length: 5 }, (_, i) => fake.change('s', `a${i}`, 1, null))
    fake.change('s', 'k1999', { n: 'other' }, null)
    await fake.write('s', 'k1999', { n: 'another' })
    await host.tick(500)
    for (const event of late) await fake.tell(event)
    await host.tick(3000)
    expect(says(host)).toContain('1,005 keys')
    const asked = fake.reads().length
    for (let i = 0; i < 60; i++) {
      await fake.write('s', `b${i}`, 1)
      await host.tick(500)
    }
    expect(fake.reads().length - asked).toBeLessThanOrEqual(1)
    expect(says(host)).toContain('1,065 keys')
  })

  it('is asked for until it is answered, whatever is heard of the key asked for', async () => {
    const nulls = Object.fromEntries(Array.from({ length: 5 }, (_, i) => [`a${i}`, null]))
    const { host, fake } = await start({ fake: thousand(nulls), page: 'scope', params: { scope: 's' } })
    // Never there, and among the keys read; then five that were, past them.
    await fake.tell(fake.change('s', 'k1990-none', undefined, null))
    for (const key of Object.keys(nulls)) await fake.write('s', key, undefined)
    fake.failReads(1)
    await host.tick(1500)
    expect(fake.reads().map(({ keys }) => keys)).toEqual([['k1990-none']])
    await fake.write('s', 'k1990-none', { n: 1 })
    await host.tick(10_000)
    expect(says(host)).toContain('1,001 keys')
  })

  it('does not go back to an answer from before the page that came after it', async () => {
    const { host, fake } = await start({ fake: thousand({ a: null }), page: 'scope', params: { scope: 's' } })
    let answer = () => {}
    fake.overrides.entries = (p) => {
      const then = fake.own('entries', p)
      if (!p.keys) return then
      return new Promise((resolve) => {
        answer = () => resolve(then)
      })
    }
    await fake.write('s', 'a', undefined)
    await host.tick(2000)
    for (let i = 0; i < 100; i++) await fake.write('s', `k${1000 + i}`, undefined)
    await host.emit(list(host), 'endReached')
    await host.tick(1000)
    expect(says(host)).toContain('900 keys')
    answer()
    await host.settle()
    await host.tick(1000)
    expect(says(host)).toContain('900 keys')
  })
})

it('an answer asked for before the page that brought the key does not take it away', async () => {
  // Read the greatest first: the first of them is on the last page.
  const fake = new FakeState().put('s', {
    a: null,
    ...Object.fromEntries(Array.from({ length: 150 }, (_, i) => [`k${i}`, { n: i }])),
  })
  const { host } = await start({ fake, page: 'scope', params: { scope: 's' }, env: WIDE })
  const own = (p: Any) => fake.own('entries', p)
  let answer = () => {}
  fake.overrides.entries = (p) => {
    if (!p.keys) return own(p)
    const then = own(p)
    return new Promise((resolve) => {
      answer = () => resolve(then)
    })
  }
  // Nothing before it: a null, or nothing there.
  await fake.write('s', 'a', undefined)
  await host.tick(1000)
  fake.change('s', 'a', { n: 5 }, null)
  for (let i = 0; i < 3; i++) await host.emit('table', 'endReached')
  await host.tick(100)
  expect(host.keys('table')).toContain('a')
  answer()
  for (let t = 0; t < 2000; t += 100) {
    await host.tick(100)
    expect(host.keys('table')).toContain('a')
  }
})

it('a key in doubt for as long as a slow save says so once the save is over', async () => {
  const fake = acme()
  fake.ordered = false
  const { host } = await start({ fake, page: 'key', params: { scope: 'feature-flags', key: 'new-search' } })
  const subtitle = () => host.prop({ type: 'Page' }, 'subtitle')
  fake.hold('update')
  await host.edit('value', ['enabled'], true)
  await host.press('save')
  // Heard while the save is out, and it does not go on from what is known: the store is to be asked.
  const was = flags(fake)
  fake.change('feature-flags', 'new-search', { ...was, owner: 'ana' }, null)
  await fake.tell(fake.change('feature-flags', 'new-search', { ...was, owner: 'bia' }, null))
  await host.tick(5000)
  fake.hold('entries')
  await fake.release('update')
  await host.tick(200)
  expect([subtitle(), fake.reads('new-search').length > 1]).toEqual(['feature-flags · not live', true])
  await fake.release('entries')
  await host.tick(500)
  expect(subtitle()).toBe('feature-flags')
})
