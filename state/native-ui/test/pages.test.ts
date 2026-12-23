/** The live feed, the search and a new key. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { acme, FakeState, type Json, start } from './fake'

type Any = Record<string, any>

describe('the live feed', () => {
  it('shows each change as it happens, with what changed and who wrote it', async () => {
    const { host, fake } = await start({ page: 'live' })
    expect(host.prop('live-rate', 'text')).toBe('Waiting for the first write')
    expect(host.findAll('live-empty')).toHaveLength(1)
    const before = fake.get('orders', '4801') as Any
    await fake.write('orders', '4801', { ...before, status: 'shipped' }, 'warehouse::ship')
    await fake.write('sessions', 'u_19be', undefined, 'auth::logout')
    await fake.write('sessions', 'fresh', null, null)
    await host.tick(500)
    const rows = host.items('changes') as Any[]
    expect(rows.map((r) => [r.title, r.writer])).toEqual([
      ['sessions / fresh, created', ''],
      ['sessions / u_19be, deleted', 'auth::logout'],
      ['orders / 4801, updated', 'warehouse::ship'],
    ])
    // Only the field that changed travels, and "nothing there" is not a null.
    expect([rows[2].before, rows[2].after]).toEqual([[{ status: before.status }], [{ status: 'shipped' }]])
    expect([rows[0].before ?? null, rows[0].after]).toEqual([null, [null]])
    expect(rows[1].after ?? null).toBeNull()
    expect(host.prop('live-rate', 'text')).toBe('3')
    const chart = host.prop('live-chart', 'series') as number[][]
    expect(chart.map((s) => s.at(-1))).toEqual([1, 1, 1])
  })

  it('a pause holds the list and counts, by scope', async () => {
    const { host, fake } = await start({ page: 'live' })
    await fake.write('counters', 'signups-today', 1)
    await fake.write('sessions', 'n', 1)
    await host.tick(500)
    await host.press('pause')
    await host.tick(500)
    await fake.write('sessions', 'n', 2)
    await fake.write('counters', 'signups-today', 2)
    await fake.write('counters', 'signups-today', 3)
    await host.tick(500)
    expect(host.items('changes')).toHaveLength(2)
    expect(host.prop('pause', 'text')).toBe('Resume, 3 new')
    const chip = host.findAll('scope-chip').find((c) => c.props?.text === 'counters')
    await host.press(chip?.id as number)
    expect(host.prop('pause', 'text')).toBe('Resume, 2 new')
    expect(host.items('changes')).toHaveLength(1)
    await host.press('pause')
    await host.tick(500)
    expect(host.items('changes')).toHaveLength(3)
    await host.press('scope-all')
    expect(host.items('changes')).toHaveLength(5)
  })

  it('says when nobody was watching', async () => {
    const { host, fake } = await start({ page: 'live' })
    await fake.write('counters', 'signups-today', 1)
    await host.tick(500)
    await host.env({ visible: false })
    await host.tick(240_000)
    await host.env({ visible: true })
    await fake.write('counters', 'signups-today', 2)
    await host.tick(500)
    expect((host.items('changes') as Any[]).map((r) => r.title)).toEqual([
      'counters / signups-today, updated',
      'Nobody was watching for 4 min',
      'counters / signups-today, updated',
    ])
  })

  it('after a time unwatched, its chips are the scopes listed and it no longer waits', async () => {
    const { host, fake } = await start({ page: 'live' })
    await fake.write('orders', '4801', 1)
    await fake.write('payments', 'cursor', 'evt_9KBX')
    await host.tick(500)
    await host.env({ visible: false })
    await host.tick(60_000)
    await host.env({ visible: true })
    await host.tick(500)
    // Counts start over, the rows stay: the page says nothing of a rate, and waits for nothing.
    expect(host.items('changes')).toHaveLength(2)
    expect(host.findAll('live-rate').map((n) => n.props?.text)).not.toContain('Waiting for the first write')
    await fake.write('sessions', 'u_77c1', undefined, 'auth::logout')
    await host.tick(500)
    expect(host.findAll('scope-chip').map((n) => n.props?.text)).toEqual(['sessions', 'payments', 'orders'])
  })

  it('opens the key of a change', async () => {
    const { host, fake } = await start({ page: 'live', params: { scope: 'orders' } })
    await fake.write('orders', '4802', 5)
    await host.tick(500)
    await host.itemPress('changes', host.keys('changes')[0], { type: 'ListRow' })
    expect(host.deck.at(-1)).toMatchObject({ name: 'key', params: { scope: 'orders', key: '4802' } })
  })

  it('skips an event out of shape', async () => {
    const { host, fake } = await start({ page: 'live' })
    for (const bad of [null, 5, {}, { event_type: 'state:updated', scope: 1 }]) await fake.tell(bad as Any)
    await host.tick(500)
    expect(host.items('changes')).toHaveLength(0)
  })

  it('a burst of writes with large values fits the VM and its time', async () => {
    const { host, fake } = await start({ page: 'live' })
    const large = (n: number): Json => ({ n, blob: 'x'.repeat(50_000), list: Array.from({ length: 500 }, (_, i) => i) })
    for (let i = 0; i < 700; i++) await fake.write('blobs', `k${i % 20}`, large(i))
    await host.tick(1000)
    expect(host.items('changes')).toHaveLength(500)
    expect(host.prop('live-dropped', 'text')).toBe('It keeps the last 500. 200 older changes are no longer here.')
    expect(host.failed).toBeNull()
  })
})

const many = (n: number, keys: number) => Array.from({ length: n }, (_, i): [string, number] => [`old-${i}`, keys])

describe('go to any key', () => {
  it('finds scopes and keys by any part of the name', async () => {
    const { host } = await start({ page: 'search' })
    expect(host.prop('searched', 'text')).toBe('Searched 41 keys in 8 scopes.')
    await host.type('search-text', 'CHECK')
    expect((host.items('found') as Any[]).map((r) => [r.title, r.subtitle])).toEqual([['checkout-v2', 'feature-flags']])
    await host.type('search-text', 'session')
    expect((host.items('found') as Any[])[0]).toMatchObject({ title: 'sessions', key: null })
    await host.type('search-text', 'zzz(')
    expect(host.prop('found-none', 'text')).toBe('No scope or key has that in its name')
  })

  it('follows the keys that come and go, and reads them again after a time unheard', async () => {
    const { host, fake } = await start({ page: 'search' })
    const found = async (text: string) => {
      await host.type('search-text', text)
      return (host.items('found') as Any[]).filter((r) => r.key !== null).map((r) => `${r.scope}/${r.key}`)
    }
    await fake.write('counters', 'fresh-count', 1)
    await fake.write('feature-flags', 'maintenance', undefined)
    await fake.write('brand-new', 'fresh-first', 1)
    await host.tick(2000)
    expect(await found('fresh')).toEqual(expect.arrayContaining(['counters/fresh-count', 'brand-new/fresh-first']))
    expect(await found('maintenance')).toEqual([])
    // A write of a key that was there reads nothing.
    const asked = fake.calls('list_keys').length
    await fake.write('counters', 'signups-today', 129)
    await host.tick(2000)
    expect(fake.calls('list_keys')).toHaveLength(asked)
    await host.env({ online: false })
    fake.change('counters', 'fresh-count', undefined, null)
    fake.change('counters', 'unheard', 1, null)
    await host.env({ online: true })
    await host.tick(2000)
    expect([await found('fresh-count'), await found('unheard')]).toEqual([[], ['counters/unheard']])
    expect(host.prop('searched', 'text')).toMatch(/^Searched \d+ keys in 9 scopes\.$/)
  })

  const names = async (host: Any, text: string) => {
    await host.type('search-text', text)
    await host.tick(1000)
    return (host.items('found') as Any[]).filter((r) => r.key !== null).map((r) => `${r.scope}/${r.key}`)
  }

  it.each([true, false])('a creation heard after the key went does not bring it back (places: %s)', async (ordered) => {
    const fake = acme()
    fake.ordered = ordered
    const { host } = await start({ fake, page: 'search' })
    const came = fake.change('counters', 'ghost', 1, null)
    await fake.tell(fake.change('counters', 'ghost', undefined, null))
    await host.tick(2000)
    await fake.tell(came)
    await host.tick(2000)
    expect(await names(host, 'ghost')).toEqual([])
    await fake.write('counters', 'ghost', 2)
    await host.tick(3000)
    expect(await names(host, 'ghost')).toEqual(['counters/ghost'])
  })

  it('what was heard before a time unheard is not put in the names read after it', async () => {
    const { host, fake } = await start({ page: 'search' })
    await fake.write('counters', 'brief', 1)
    await host.env({ online: false })
    fake.change('counters', 'brief', undefined, null)
    await host.env({ online: true })
    await host.tick(3000)
    expect(await names(host, 'brief')).toEqual([])
  })

  it('a scope that fails to be read again is found once, by what it had and by what it is asked', async () => {
    const { host, fake } = await start({ page: 'search' })
    fake.overrides.list_keys = (p) => {
      if (p.scope === 'feature-flags') throw new Error('io')
      return fake.own('list_keys', p)
    }
    await host.env({ online: false })
    await host.env({ online: true })
    await host.tick(2000)
    expect(await names(host, 'mainten')).toEqual(['feature-flags/maintenance'])
    expect(host.prop('searched', 'text')).toContain('In feature-flags, only keys that begin with it.')
  })

  it('keeps to its limits as scopes come, also ones read at once, and says what it left out', async () => {
    const fake = new FakeState()
    for (let i = 0; i < 299; i++) fake.put(`s${i}`, { k: 1 })
    const { host } = await start({ fake, page: 'search' })
    expect(host.prop('searched', 'text')).toBe('Searched 299 keys in 299 scopes.')
    fake.hold('list_keys')
    for (const scope of ['new-a', 'new-b']) {
      await fake.write(scope, 'fresh', 1)
      await host.tick(1500)
    }
    await fake.release('list_keys')
    await host.tick(1500)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 300 keys in 300 scopes. 1 scope not searched: open one to search it.',
    )
    await fake.write('new-c', 'fresh', 1)
    await host.tick(2000)
    expect(host.prop('searched', 'text')).toContain('2 scopes not searched')
    // Those are asked for what is typed.
    expect((await names(host, 'fresh')).sort()).toEqual(['new-a/fresh', 'new-b/fresh', 'new-c/fresh'])
  })

  /** As many scopes as it reads, and the scopes past them. */
  const crowd = (more: Record<string, number>) => {
    const fake = new FakeState()
    for (let i = 0; i < 300; i++) fake.put(`s${i}`, { k: 1 })
    for (const scope of Object.keys(more))
      fake.put(scope, Object.fromEntries(Array.from({ length: more[scope] }, (_, i) => [`needle-${10 + i}`, 1])))
    return fake
  }

  it('finds the keys of a large scope it left out, however many small ones come after', async () => {
    const { host, fake } = await start({ fake: crowd({ big: 20 }), page: 'search' })
    const found = async () => (await names(host, 'needle')).length
    expect(await found()).toBe(10)
    const asked = fake.calls('entries').length
    for (let i = 0; i < 20; i++) {
      await fake.write(`new-${i}`, 'k', 1)
      for (let t = 0; t < 1000; t += 100) {
        await host.tick(100)
        // Nor do they go for a moment while the new ones are asked.
        expect(host.items('found')).toHaveLength(10)
      }
    }
    // The large one, and as many of the new ones as fit beside it, once each.
    expect(fake.calls('entries').slice(asked)).toHaveLength(7)
    expect(await found()).toBe(10)
  })

  it('asks a scope it left out that has grown among the largest', async () => {
    const { host, fake } = await start({ fake: crowd(Object.fromEntries(many(9, 5))), page: 'search' })
    await fake.write('late', 'mine-0', 1)
    await host.tick(2000)
    for (let i = 1; i < 30; i++) await fake.write('late', `mine-${i}`, 1)
    await host.tick(6000)
    expect(await names(host, 'mine-')).toHaveLength(10)
  })

  it('reads a scope that the list it began with did not have', async () => {
    const fake = acme()
    // Made a moment before the page opened: what listens did not hear of it.
    let old = true
    fake.overrides.scopes = (p) => {
      const { scopes } = fake.own('scopes', p) as { scopes: Any[] }
      return { scopes: old ? scopes.filter(({ name }) => name !== 'early') : scopes }
    }
    fake.put('early', { 'early-bird': 1 })
    const { host } = await start({ fake, page: 'search' })
    expect(await names(host, 'early')).toEqual([])
    old = false
    await fake.write('counters', 'another', 1)
    await host.tick(7000)
    expect(await names(host, 'early')).toEqual(['early/early-bird'])
    expect(fake.calls('list_keys').filter((p) => p.scope === 'early')).toHaveLength(1)
  })

  it('without places, reads the names again once the keys stop coming and going', async () => {
    const fake = acme()
    fake.ordered = false
    const { host } = await start({ fake, page: 'search' })
    const asked = fake.calls('list_keys').length
    const churn = async (seconds: number) => {
      for (let t = 0; t < seconds * 5; t++) {
        await fake.write('counters', `x${t % 5}`, t % 10 < 5 ? 1 : undefined)
        await host.tick(200)
      }
      return fake.calls('list_keys').length - asked
    }
    expect(await churn(20)).toBe(0)
    await host.tick(10_000)
    expect(fake.calls('list_keys')).toHaveLength(asked + 1)
    // One that never stops is read all the same, now and then.
    expect(await churn(90)).toBeLessThanOrEqual(4)
    expect(fake.calls('list_keys').length).toBeGreaterThan(asked + 2)
  })

  it('a scope that comes while the last places are taken gets one that is given back', async () => {
    const fake = new FakeState()
    for (let i = 0; i < 298; i++) fake.put(`s${i}`, { k: 1 })
    const { host } = await start({ fake, page: 'search' })
    fake.hold('list_keys')
    await fake.write('new-a', 'fresh', 1)
    await fake.write('new-b', 'fresh', 1)
    await host.tick(1500)
    await fake.write('new-c', 'fresh', 1)
    await host.tick(1500)
    await fake.release('list_keys', new HostError('timeout', 'state::list_keys'))
    await host.tick(35_000)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 299 keys in 299 scopes. 2 scopes not searched: open one to search it.',
    )
    expect(fake.calls('list_keys').filter((p) => p.scope === 'new-c')).toHaveLength(1)
  })

  it('a scope heard with the ones that take the last places gets the place of one that is not read', async () => {
    const fake = new FakeState()
    for (let i = 0; i < 298; i++) fake.put(`s${i}`, { k: 1 })
    const { host } = await start({ fake, page: 'search' })
    fake.overrides.list_keys = (p) => {
      if (p.scope === 'new-a') throw new HostError('timeout', 'state::list_keys')
      return fake.own('list_keys', p)
    }
    for (const scope of ['new-a', 'new-b', 'new-c']) await fake.write(scope, 'fresh', 1)
    await host.tick(35_000)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 300 keys in 300 scopes. 1 scope not searched: open one to search it.',
    )
    expect(fake.calls('list_keys').filter((p) => p.scope === 'new-c')).toHaveLength(1)
  })

  it('two scopes heard while it rests, for the last place: the second is read when the first cannot be', async () => {
    const fake = new FakeState()
    for (let i = 0; i < 298; i++) fake.put(`s${i}`, { k: 1 })
    let answer = () => {}
    fake.overrides.list_keys = (p) => {
      if (p.scope === 'slow')
        return new Promise((resolve) => {
          answer = () => resolve({ keys: ['k'] })
        })
      if (p.scope === 'new-a') throw new HostError('timeout', 'state::list_keys')
      return fake.own('list_keys', p)
    }
    const { host } = await start({ fake, page: 'search' })
    // A read that takes a second: it rests for ten after it.
    await fake.write('slow', 'k', 1)
    await host.tick(3000)
    await host.tick(1000)
    answer()
    await host.settle()
    for (const scope of ['new-a', 'new-b']) await fake.write(scope, 'fresh', 1)
    await host.tick(3000)
    expect(host.prop('searched', 'text')).not.toContain('not searched')
    await host.tick(35_000)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 300 keys in 300 scopes. 1 scope not searched: open one to search it.',
    )
    expect(fake.calls('list_keys').filter((p) => p.scope === 'new-b')).toHaveLength(1)
  })

  it('reads as many as fit of the scopes that come at once, and leaves out the rest', async () => {
    const { host, fake } = await start({ fake: new FakeState().put('first', { k: 1 }), page: 'search' })
    const asked = fake.calls('list_keys').length
    for (let i = 0; i < 1000; i++) await fake.write(`new-${i}`, 'k', 1)
    await host.tick(10_000)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 300 keys in 300 scopes. 701 scopes not searched: open one to search it.',
    )
    expect(fake.calls('list_keys')).toHaveLength(asked + 299)
  })

  it('leaves out a scope whose keys do not fit anymore', async () => {
    const fake = new FakeState().put('small', { k: 1 })
    fake.overrides.list_keys = (p) =>
      p.scope === 'new' ? { keys: Array.from({ length: 50_000 }, (_, i) => `n${i}`) } : fake.own('list_keys', p)
    const { host } = await start({ fake, page: 'search' })
    await fake.write('new', 'n0', 1)
    await host.tick(2000)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 1 key in 1 scope. 1 scope not searched: open one to search it.',
    )
  })

  it('a key heard going while the names are on their way is not in them', async () => {
    const { host, fake } = await start({ page: null })
    const was = { keys: ['old-one', 'signups-today'] }
    let answer = () => {}
    fake.overrides.list_keys = (p) =>
      p.scope === 'counters'
        ? new Promise((resolve) => {
            answer = () => resolve(was)
          })
        : fake.own('list_keys', p)
    fake.put('counters', { 'old-one': 1 })
    await host.mount('search')
    await host.tick(1000)
    await fake.write('counters', 'old-one', undefined)
    await host.tick(2000)
    answer()
    await host.settle()
    await host.tick(2000)
    await host.type('search-text', 'old-one')
    expect(host.items('found')).toHaveLength(0)
  })

  it('opens the key in its place', async () => {
    const { host } = await start({ page: 'search' })
    await host.type('search-text', 'maintenance')
    await host.itemPress('found', host.keys('found')[0])
    expect(host.deck.at(-1)).toMatchObject({ name: 'key', params: { scope: 'feature-flags', key: 'maintenance' } })
  })

  it('says which scopes it left out', async () => {
    const fake = acme()
    fake.overrides.list_keys = (p) => {
      if (p.scope === 'orders') throw new Error('io')
      return { keys: ['a', 7, null] }
    }
    const { host } = await start({ page: 'search', fake })
    expect(host.prop('searched', 'text')).toBe(
      'Searched 7 keys in 7 scopes. 1 scope not searched: open one to search it.',
    )
  })
})

describe('a new key', () => {
  it('is written only when there is none by that name', async () => {
    const { host, fake } = await start({ page: 'new', params: { scope: 'counters' } })
    expect(host.prop('create', 'enabled')).toBe(false)
    // The width of the form, as the board has it (Android B6).
    expect(host.prop('create', 'width')).toBe(-1)
    await host.type('new-key', 'signups-today')
    await host.select('new-kind', 1)
    await host.type('new-value', '12.5')
    await host.press('create')
    expect(host.prop('problem', 'detail')).toBe('counters already has a key signups-today.')
    expect(fake.get('counters', 'signups-today')).toBe(128)
    await host.type('new-key', 'logins')
    await host.press('create')
    expect(fake.get('counters', 'logins')).toBe(12.5)
    expect(host.deck.at(-1)).toMatchObject({ name: 'key', params: { scope: 'counters', key: 'logins' } })
  })

  it('takes a text, a yes or no, and JSON, each as what it is', async () => {
    const fake = new FakeState().put('s', { x: 1 })
    const create = async (key: string, kind: number, value: string | number) => {
      const { host } = await start({ page: 'new', params: { scope: 's' }, fake })
      await host.type('new-key', key)
      await host.select('new-kind', kind)
      if (kind === 2) await host.select('new-yes', value as number)
      else await host.type('new-value', value as string)
      await host.press('create')
    }
    await create('text', 0, 'true')
    await create('toggle', 2, 1)
    await create('json', 3, '{"a":[1]}')
    expect([fake.get('s', 'text'), fake.get('s', 'toggle'), fake.get('s', 'json')]).toEqual(['true', true, { a: [1] }])
  })

  it('does not take what it could not write as typed', async () => {
    const { host } = await start({ page: 'new', params: { scope: 's' } })
    await host.type('new-key', 'k ')
    expect(host.prop('new-key', 'error')).toBe('It begins or ends with a space')
    await host.type('new-key', 'k')
    await host.select('new-kind', 1)
    await host.type('new-value', '9007199254740993')
    expect(host.prop('new-value', 'error')).toBe('Too large to hold exactly')
    expect(host.prop('create', 'enabled')).toBe(false)
  })

  it("offers the person's scopes, not the machine's, and says why one is refused", async () => {
    const fake = acme()
    fake.overrides['compare-and-set'] = () => {
      throw new Error('RESERVED_SCOPE: scope "harness" is private')
    }
    const { host } = await start({ page: 'new', fake })
    expect(host.findAll('new-suggested').map((c) => c.props?.text)).toEqual([
      'counters',
      'feature-flags',
      'orders',
      'sessions',
    ])
    await host.press(host.findAll('new-suggested')[0].id)
    expect(host.prop('new-scope', 'value')).toBe('counters')
    await host.type('new-key', 'k')
    await host.press('create')
    expect(host.prop('problem', 'detail')).toBe('scope "harness" is private')
  })
})
