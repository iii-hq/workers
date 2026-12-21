import { describe, expect, it } from 'vitest'
import { acme, FakeState, flagLine, NOW, start, WIDE, words } from './fake'

const pins = (...list: [string, string, boolean?][]) => ({
  pins: list.map(([scope, key, ask]) => ({ scope, key, ...(ask ? { ask } : {}) })),
})
type Row = Record<string, any>

describe('the scopes', () => {
  it('are listed with their keys, a family as one row that opens', async () => {
    const { host } = await start()
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('8 scopes · live')
    const rows = host.items('scopes') as Row[]
    expect(rows.map((r) => [r.title, r.subtitle])).toEqual([
      ['console-…-batch', '4 scopes, 4 keys'],
      ['counters', '1 key'],
      ['feature-flags', '3 keys'],
      ['orders', '30 keys'],
      ['sessions', '3 keys'],
    ])
    await host.itemPress('scopes', rows[0].key)
    const opened = host.items('scopes') as Row[]
    expect(opened.slice(0, 5).map((r) => [r.title, r.depth])).toEqual([
      ['console-…-batch', 0],
      ['console-a1b2c3d4e5f6-batch', 1],
      ['console-b2c3d4e5f6a7-batch', 1],
      ['console-c3d4e5f6a7b8-batch', 1],
      ['console-d4e5f6a7b8c9-batch', 1],
    ])
    await host.itemPress('scopes', opened[1].key)
    expect(host.deck.at(-1)).toMatchObject({ name: 'scope', params: { scope: 'console-a1b2c3d4e5f6-batch' } })
  })

  it('say nothing of activity before a change is seen, then put the active one first when the person comes back', async () => {
    const { host, fake } = await start()
    const titles = () => (host.items('scopes') as Row[]).map((r) => r.title)
    const row = () => (host.items('scopes') as Row[]).find((r) => r.title === 'sessions')
    expect(row()).toMatchObject({ at: null, active: false })
    expect(host.find('scopes-order').props?.text ?? '').toBe('')
    expect(words(host, 'activity')).toContain('Live')
    const before = titles()
    await host.tick(10_000)
    await fake.write('sessions', 'n', 8)
    await fake.write('sessions', 'n', 9)
    await host.tick(30_000)
    // While the page is open nothing moves under the finger or the pointer: the row says it in place.
    expect(row()).toMatchObject({ at: NOW + 11_000, active: true })
    expect(titles()).toEqual(before)
    expect(host.find('scopes-order').props?.text ?? '').toBe('')
    expect(host.prop('rate', 'text')).toMatch(/^2 writes in /)
    // A scope that comes while it is open goes at the end.
    await fake.write('aaa-new', 'k', 1)
    await host.tick(6000)
    expect(titles()).toEqual([...before, 'aaa-new'])
    // Back from another page: the most active first.
    await host.itemPress('scopes', row()?.key)
    await host.back()
    await host.tick(500)
    expect(titles()[0]).toBe('sessions')
    expect(host.prop('scopes-order', 'text')).toBe('Most active first')
  })

  it('the ones that come while it is open stay where they came', async () => {
    const { host, fake } = await start()
    const titles = () => (host.items('scopes') as Row[]).map((r) => r.title)
    const before = titles()
    await fake.write('bbb-new', 'k', 1)
    await host.tick(6000)
    await fake.write('aaa-new', 'k', 1)
    await host.tick(6000)
    expect(titles()).toEqual([...before, 'bbb-new', 'aaa-new'])
  })

  it('the rate goes down to none when nobody writes', async () => {
    const { host, fake } = await start()
    await fake.write('sessions', 'n', 8)
    await host.tick(70_000)
    expect(host.prop('rate', 'text')).toBe('0 writes a minute')
  })

  it('count again when a key comes or goes', async () => {
    const { host, fake } = await start()
    await fake.write('counters', 'logins', 1)
    await host.tick(6000)
    expect((host.items('scopes') as Row[]).find((r) => r.title === 'counters')?.subtitle).toBe('2 keys')
  })

  it('tens of thousands of them fit the time of a step, and say what is left out', async () => {
    const fake = new FakeState()
    const word = (i: number) => [...String(i).padStart(5, '0')].map((c) => 'abcdefghij'[Number(c)]).join('')
    for (let i = 0; i < 12_000; i++) {
      fake.put(`session-${(Math.imul(i + 1, 2654435761) >>> 0).toString(16).padStart(8, '0')}`, { a: 1 })
      fake.put(`user-${word(i)}`, { a: 1 })
    }
    const { host } = await start({ fake })
    expect((host.items('scopes') as Row[])[0].title).toBe('session-…')
    expect(host.items('scopes')).toHaveLength(300)
    await host.emit('scopes', 'endReached')
    expect(host.items('scopes')).toHaveLength(600)
    expect(host.prop('too-many', 'text')).toMatch(/^Only the first 20,000 of 24,000 scopes are here/)
  })

  it('a store with nothing in it says so, and an answer out of shape does not break it', async () => {
    const { host } = await start({ fake: new FakeState() })
    expect(host.find('no-scopes').props?.title).toBe('Nothing is stored yet')
    const odd = acme()
    odd.overrides.scopes = () => ({
      scopes: [null, 5, { name: 7 }, { name: 'ok', keys: 'many' }, { name: 'b', keys: 2 }],
    })
    const second = await start({ fake: odd })
    expect((second.host.items('scopes') as Row[]).map((r) => r.title)).toEqual(['ok', 'b'])
  })
})

describe('when it cannot read', () => {
  it('says why and tries again', async () => {
    const fake = acme()
    fake.overrides.scopes = () => {
      throw new Error('SCOPES_ERROR: Failed to list scopes: connection refused')
    }
    const { host } = await start({ fake })
    expect(words(host, 'failed')).toContain('Failed to list scopes: connection refused')
    delete fake.overrides.scopes
    await host.press('retry')
    expect(host.items('scopes')).toHaveLength(5)
  })

  it('a call that hangs ends in words, not in a spinner', async () => {
    const fake = acme()
    fake.hold('scopes')
    const { host } = await start({ fake })
    expect(host.findAll('loading')).toHaveLength(1)
    await host.tick(30_000)
    expect(words(host, 'failed')).toContain("The engine didn't answer in time.")
  })

  it('offline it keeps what it read, and reads again when it is back', async () => {
    const { host, fake } = await start()
    await host.env({ online: false })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('8 scopes · offline')
    expect(host.subscriptions.size).toBe(0)
    fake.put('late', { a: 1 })
    await host.env({ online: true })
    await host.tick(1000)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('9 scopes · live')
  })

  it('listens only while it can be seen, with one observer for every page', async () => {
    const { host } = await start()
    await host.mount('live')
    await host.mount('scope', { scope: 'orders' })
    expect([...host.subscriptions.values()]).toEqual([{ fn: 'state::on-changed', args: {}, filters: {} }])
    await host.env({ visible: false })
    expect(host.subscriptions.size).toBe(0)
    await host.env({ visible: true })
    expect(host.subscriptions.size).toBe(1)
  })
})

describe('the pinned keys', () => {
  it('teach what a pin is when there is none', async () => {
    const { host } = await start()
    expect(host.prop('pins-none', 'text')).toMatch(/^Pin a key/)
  })

  it('a counter moves as it is written', async () => {
    const { host, fake } = await start({ storage: pins(['counters', 'signups-today']) })
    expect(host.prop('pin-figure', 'text')).toBe('128')
    expect(host.prop('pin-delta', 'visible')).toBe(false)
    await fake.write('counters', 'signups-today', 129)
    expect([host.prop('pin-figure', 'text'), host.prop('pin-delta', 'text')]).toEqual(['129', '+1'])
    expect(host.prop('pin-series', 'series')).toEqual([128, 129])
    // Its own range, not one from 0: a count of hundreds that went up by one still draws a slope.
    expect(host.prop('pin-series', 'min')).toBeCloseTo(127.9)
    await fake.write('counters', 'signups-today', 129)
    expect(host.prop('pin-series', 'min')).toBeCloseTo(127.9)
  })

  it('a flag switches, writing only its field', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'checkout-v2']) })
    await host.toggle('pin-switch')
    expect(fake.calls('update')).toEqual([
      { scope: 'feature-flags', key: 'checkout-v2', ops: [{ type: 'set', path: 'enabled', value: false }] },
    ])
    await host.slide('pin-share', [30, 40])
    expect(fake.get('feature-flags', 'checkout-v2')).toEqual({ enabled: false, rollout: 40 })
    expect(host.prop('pin-percent', 'text')).toBe('40%')
    expect(flagLine(host)).toBeUndefined()
    expect(host.prop('pin-switch', 'a11yLabel')).toBe('checkout-v2, enabled')
  })

  it('asks before it turns on only the one marked so, and never to turn off', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'maintenance', true]) })
    await host.toggle('pin-switch')
    expect(fake.calls('update')).toHaveLength(0)
    expect(host.prop('pin-switch', 'checked')).not.toBe(true)
    await host.press('pin-cancel')
    expect(host.findAll('pin-ask')).toHaveLength(0)
    await host.toggle('pin-switch')
    await host.press('pin-confirm')
    expect(fake.get('feature-flags', 'maintenance')).toBe(true)
    await host.toggle('pin-switch')
    expect(fake.get('feature-flags', 'maintenance')).toBe(false)
  })

  describe('whose functions react', () => {
    const flag = pins(['feature-flags', 'maintenance'])
    const on = (fake: FakeState, ...rows: Record<string, unknown>[]) => {
      fake.listeners = { 'feature-flags/maintenance': rows }
      return fake
    }
    const sure = (target: string) => ({ target, worker: target.split('::')[0], exact: true })

    it('says how many, and asks before it turns on', async () => {
      const fake = on(acme(), sure('web::reload'), sure('checkout::reload'), sure('email::pause'))
      const { host } = await start({ fake, storage: flag })
      expect(flagLine(host)).toBe('3 functions react to this')
      await host.toggle('pin-switch')
      expect(fake.calls('update')).toHaveLength(0)
      expect(words(host)).toContain('3 functions react to this. Turn it on?')
      expect(flagLine(host)).toBeUndefined()
      await host.press('pin-confirm')
      expect(fake.get('feature-flags', 'maintenance')).toBe(true)
      // Turning it off is never asked.
      await host.toggle('pin-switch')
      expect(fake.get('feature-flags', 'maintenance')).toBe(false)
    })

    it('one that only may react is told apart, and asks too', async () => {
      const may = { target: 'email::pause', worker: 'email', exact: false }
      const one = await start({ fake: on(acme(), may), storage: flag })
      expect(flagLine(one.host)).toBe('1 function may react to this')
      await one.host.toggle('pin-switch')
      expect(words(one.host)).toContain('1 function may react to this. Turn it on?')
      const both = await start({ fake: on(acme(), sure('web::reload'), may, may), storage: flag })
      expect(flagLine(both.host)).toBe('1 function reacts to this, 2 more may')
      // Of a list cut short, what is in it.
      const all = Array.from({ length: 250 }, (_, i) => sure(`w${i}::react`))
      const cut = await start({ fake: on(acme(), ...all), storage: flag })
      expect(flagLine(cut.host)).toBe('At least 100 functions react to this')
    })

    it('asks about who began to listen after the card was drawn', async () => {
      const fake = acme()
      const { host } = await start({ fake, storage: flag })
      expect(flagLine(host)).toBeUndefined()
      on(fake, sure('web::reload'))
      fake.hold('watchers')
      await host.toggle('pin-switch')
      expect(host.prop('pin-switch', 'enabled')).toBe(false)
      await fake.release('watchers')
      expect(fake.calls('update')).toHaveLength(0)
      expect(words(host)).toContain('1 function reacts to this. Turn it on?')
      await host.press('pin-cancel')
      expect(host.prop('pin-switch', 'enabled')).not.toBe(false)
    })

    it('a worker that cannot tell claims nothing: only the mark asks', async () => {
      const older = acme()
      older.listeners = null
      const { host, fake } = await start({ fake: older, storage: flag })
      expect(flagLine(host)).toBeUndefined()
      await host.toggle('pin-switch')
      expect(fake.get('feature-flags', 'maintenance')).toBe(true)
      expect(words(host).join(' ')).not.toMatch(/react|0 function/)
      const failing = acme()
      failing.overrides.watchers = () => {
        throw new Error('WATCHERS_ERROR: Failed to list observers: timeout')
      }
      const marked = await start({ fake: failing, storage: pins(['feature-flags', 'maintenance', true]) })
      await marked.host.toggle('pin-switch')
      expect(words(marked.host)).toContain('Turn it on?')
      expect(failing.calls('update')).toHaveLength(0)
      expect(marked.host.toasts).toEqual([])
    })
  })

  it('goes back and says why when the write fails', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'maintenance']) })
    fake.overrides.update = () => {
      throw new Error('UPDATE_ERROR: Failed to update value: disk full')
    }
    await host.toggle('pin-switch')
    expect(host.prop('pin-switch', 'checked')).not.toBe(true)
    expect(host.toasts.at(-1)).toMatchObject({
      text: 'Nothing is known to be saved in maintenance. Failed to update value: disk full',
      kind: 'error',
    })
  })

  it('does not write over a switch somebody just flipped', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'checkout-v2']) })
    // Their event has not arrived yet.
    fake.put('feature-flags', { 'checkout-v2': 'removed' })
    await host.toggle('pin-switch')
    expect(fake.calls('update')).toHaveLength(0)
    expect(fake.get('feature-flags', 'checkout-v2')).toBe('removed')
    expect(host.toasts.at(-1)?.text).toBe('checkout-v2 was not changed: somebody else just changed it.')
  })

  it('one that is gone, and one too large, say so', async () => {
    const fake = acme()
    fake.put('blobs', { big: 'x' }).large.set('blobs/big', 9_400_000)
    const { host } = await start({ fake, storage: pins(['orders', 'nope'], ['blobs', 'big']) })
    expect(host.findAll('pin-quiet').map((n) => n.props?.text)).toEqual([
      'It is no longer there',
      'Too large to show here',
    ])
  })

  it('are arranged on their own page', async () => {
    const menus: number[] = []
    const { host } = await start({
      storage: pins(['counters', 'signups-today'], ['feature-flags', 'maintenance']),
      ui: { actionMenu: () => menus.shift() ?? -1 },
    })
    await host.press('pins-edit')
    expect(host.deck.at(-1)?.name).toBe('pins')
    const keys = host.keys('pins')
    await host.drop('pins', keys[1], 0)
    menus.push(0)
    await host.itemPress('pins', keys[1])
    expect(host.storage.get('pins')).toEqual({
      pins: [
        { scope: 'feature-flags', key: 'maintenance', n: 2, ask: true },
        { scope: 'counters', key: 'signups-today', n: 1 },
      ],
      last: 2,
    })
    expect((host.items('pins') as Row[])[0].subtitle).toBe('feature-flags · number 2 · always asks before it turns on')
    menus.push(1)
    await host.itemPress('pins', keys[0])
    expect(host.storage.get('pins')).toEqual({
      pins: [{ scope: 'feature-flags', key: 'maintenance', n: 2, ask: true }],
      last: 2,
    })
  })

  it('a storage with something else in it is no pins, not a failure', async () => {
    const { host } = await start({ storage: { pins: { a: 1 }, views: 'x' } })
    expect(host.findAll('pins-none')).toHaveLength(1)
  })
})

describe('a wide window', () => {
  it('has scopes, keys and the value side by side', async () => {
    const { host, fake } = await start({ env: WIDE })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('8 scopes · 41 keys · live')
    expect(host.findAll('activity')).toHaveLength(1)
    const orders = (host.items('scopes') as Row[]).find((r) => r.title === 'orders')
    await host.itemPress('scopes', orders?.key)
    expect(host.prop('keys-total', 'text')).toBe('30 keys')
    // The greatest keys first, the newest of keys that grow (board S6).
    expect((host.items('keys') as Row[]).slice(0, 2).map((r) => r.title)).toEqual(['4829', '4828'])
    expect((host.items('keys') as Row[]).find((r) => r.title === '4801')).toMatchObject({
      preview: 'paid · 57.5 · Customer 1',
    })
    await host.itemPress('keys', '4801')
    expect(host.prop('panel-title', 'text')).toBe('4801')
    expect(host.findAll('who-listens')).toHaveLength(1)
    expect(host.prop('value', 'editable')).not.toBe(true)
    await host.press('edit')
    await host.edit('value', ['status'], 'shipped')
    await host.press('save')
    expect((fake.get('orders', '4801') as Row).status).toBe('shipped')
    await fake.write('orders', '4801', { gone: true }, 'shop::clean')
    await host.tick(1000)
    // Heard changing, it keeps its place and says when.
    const keys = host.items('keys') as Row[]
    expect(keys.findIndex((r) => r.title === '4801')).toBe(keys.length - 2)
    expect(keys.find((r) => r.title === '4801')).toMatchObject({ preview: 'gone: yes', at: NOW + 1000 })
    expect(words(host)).toContain('by shop::clean')
  })

  it('narrows the keys where the value would not have 400 dp, then opens the key over them (the Fold)', async () => {
    const open = async (width: number) => {
      const { host } = await start({ env: { ...WIDE, width } })
      const orders = (host.items('scopes') as Row[]).find((r) => r.title === 'orders')
      await host.itemPress('scopes', orders?.key)
      return host
    }
    // 1280 dp: 360 of scopes, 320 of keys, and the value has the rest.
    let host = await open(1280)
    expect(host.prop('keys-column', 'width')).toBe(320)
    // 1050 dp: the keys narrow so the value keeps 400.
    host = await open(1050)
    expect(host.prop('keys-column', 'width')).toBe(240)
    await host.itemPress('keys', '4801')
    expect(host.prop('panel-title', 'text')).toBe('4801')
    expect(host.findAll('keys')).toHaveLength(1)
    expect(host.findAll('back-to-keys')).toHaveLength(0)
    // Unfolded to a box of 900 dp, the key is over the keys, with a way back to them.
    await host.env({ width: 900 })
    expect(host.findAll('keys')).toHaveLength(0)
    expect(host.prop('panel-title', 'text')).toBe('4801')
    expect(host.findAll('close')).toHaveLength(0)
    await host.press('back-to-keys')
    expect(host.findAll('panel-title')).toHaveLength(0)
    expect(host.findAll('keys')).toHaveLength(1)
    expect(host.prop('keys-column', 'width')).toBeUndefined()
    await host.itemPress('keys', '4802')
    expect(host.prop('panel-title', 'text')).toBe('4802')
    // An older host says no width: as before.
    host = await open(0)
    expect(host.prop('keys-column', 'width')).toBe(320)
  })

  it('a scope and a key with no name open too', async () => {
    const fake = new FakeState().put('', { '': 1, a: 2 })
    const { host } = await start({ fake, env: WIDE })
    await host.itemPress('scopes', host.keys('scopes')[0])
    await host.itemPress('keys', '')
    expect(host.prop('panel-title', 'text')).toBe('(no name)')
    expect(host.prop('value', 'value')).toEqual([1])
  })
})
