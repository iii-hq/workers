/** The widgets on the iii app's Home. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { marksOf } from '../src/format'
import { acme, FakeState, type Json, NOW, start, words } from './fake'

type Any = Record<string, any>
/** The body's box under the header, as Android gives it on a phone: the cell less 32 dp wide and 58 dp tall. */
const CELLS = {
  S: { size: 'S', w: 138, h: 112 },
  M: { size: 'M', w: 326, h: 112 },
  L: { size: 'L', w: 326, h: 300 },
} as const

async function widget(
  id: string,
  size: keyof typeof CELLS,
  params: Json = {},
  options: Parameters<typeof start>[0] = {},
) {
  const { host, fake } = await start({ page: null, ...options })
  const inst = await host.mountWidget(id, params, CELLS[size])
  await host.tick(1500)
  return { host, fake, inst }
}
const pins = (...list: [string, string, boolean?][]) => ({
  storage: { pins: list.map(([scope, key, ask]) => ({ scope, key, ...(ask ? { ask } : {}) })) },
})
const filters = (host: TestHost) => [...host.subscriptions.values()].map((s) => s.filters)

describe('a pinned key', () => {
  it('says what to do before there is one', async () => {
    const { host } = await widget('pin', 'S')
    expect(words(host, 'hint')).toEqual(['Pin a key in State to see it here.'])
    expect(host.prop('pin-widget', 'open')).toBe('root')
  })

  it('a counter, hearing only of its own key', async () => {
    const { host, fake } = await widget('pin', 'S', {}, pins(['counters', 'signups-today']))
    expect(host.find('pin-widget').props).toMatchObject({
      title: 'counters',
      open: 'key',
      openParams: { scope: 'counters', key: 'signups-today' },
    })
    expect(host.prop('pin-widget', 'subtitle') ?? null).toBeNull()
    expect(host.prop('widget-key', 'text')).toBe('signups-today')
    expect(filters(host)).toEqual([{ 'input.scope': { $eq: 'counters' }, 'input.key': { $eq: 'signups-today' } }])
    expect(host.prop('figure', 'text')).toBe('128')
    await fake.write('counters', 'signups-today', 130)
    expect([host.prop('figure', 'text'), host.prop('step', 'text')]).toEqual(['130', '+2'])
    expect(host.prop('figure-series', 'min')).toBeCloseTo(127.8)
  })

  it('the second one, a flag with its share', async () => {
    const two = pins(['counters', 'signups-today'], ['feature-flags', 'checkout-v2'])
    const { host, fake } = await widget('pin', 'M', { pin: 2 }, two)
    expect(host.prop('flag-said', 'text')).toBe('On for 25%')
    await host.slide('flag-share', 60)
    expect(fake.get('feature-flags', 'checkout-v2')).toEqual({ enabled: true, rollout: 60 })
    await host.toggle('flag')
    expect(fake.get('feature-flags', 'checkout-v2')).toEqual({ enabled: false, rollout: 60 })
  })

  it('at S, a flag is its scope above, its key big and its share in words, without the slider', async () => {
    const flag = pins(['feature-flags', 'checkout-v2'])
    const { host } = await widget('pin', 'S', {}, flag)
    expect(host.prop('pin-widget', 'title')).toBe('feature-flags')
    expect([host.prop('widget-key', 'text'), host.prop('widget-key', 'role')]).toEqual(['checkout-v2', 'title'])
    expect(host.prop('flag-said', 'text')).toBe('On for 25%')
    expect(host.findAll('flag-share')).toHaveLength(0)
    expect(host.findAll('flag')).toHaveLength(1)
    const wider = await widget('pin', 'M', {}, flag)
    expect(wider.host.findAll('flag-share')).toHaveLength(1)
  })

  it('a value of several fields, and a key that is gone', async () => {
    const { host } = await widget('pin', 'M', {}, pins(['sessions', 'u_19be']))
    expect([host.prop('pin-title', 'text'), host.prop('pin-at', 'at')]).toEqual(['ana', NOW + 3_600_000])
    const fake = new FakeState().put('s', { point: { x: 1, y: 2 } })
    const fields = await widget('pin', 'M', {}, { fake, ...pins(['s', 'point']) })
    expect(fields.host.prop('pin-fields', 'dense')).toBe(true)
    const gone = await widget('pin', 'S', {}, pins(['sessions', 'nope']))
    expect(words(gone.host, 'pin-quiet')).toEqual(['It is no longer there'])
  })

  it('a number no pinned key has', async () => {
    const { host } = await widget('pin', 'S', { pin: 5 }, pins(['counters', 'signups-today']))
    expect(words(host, 'hint')).toEqual([
      'No pinned key has the number 5. Edit the pinned keys in State to see theirs.',
    ])
  })

  it('stays the key it was when others go, move and come', async () => {
    const pin = (key: string, n: number) => ({ scope: 'feature-flags', key, n })
    const storage = (last: number, ...list: Json[]) => ({ storage: { pins: { last, pins: list } } })
    // Number 1 went, and the others moved up.
    const left = storage(3, pin('maintenance', 3), pin('checkout-v2', 2))
    const { host } = await widget('pin', 'S', { pin: 2 }, left)
    expect(host.prop('widget-key', 'text')).toBe('checkout-v2')
    const gone = await widget('pin', 'S', { pin: 1 }, left)
    expect(gone.host.findAll('flag')).toHaveLength(0)
    expect(words(gone.host, 'hint')).toEqual([
      "Key 1 was removed from the pinned keys. Choose another one in the widget's settings.",
    ])
  })
})

describe('the switches', () => {
  const some = pins(
    ['counters', 'signups-today'],
    ['feature-flags', 'checkout-v2'],
    ['feature-flags', 'maintenance', true],
    ['feature-flags', 'new-search'],
  )

  it('are the pinned ones, as many as fit', async () => {
    const { host, inst } = await widget('flags', 'M', {}, some)
    expect(host.findAll('flag').map((n) => n.props?.a11yLabel)).toEqual(['checkout-v2, enabled', 'maintenance'])
    expect(host.prop('flags-widget', 'badge')).toBe('1 more')
    await host.resizeWidget(inst, CELLS.L)
    expect(host.findAll('flag')).toHaveLength(3)
    expect(host.prop('flags-widget', 'badge') ?? null).toBeNull()
  })

  it('two to a body of 112 dp, the rows sharing it, though a host measures it a fraction under', async () => {
    const { host, inst } = await widget('flags', 'M', {}, some)
    for (const h of [112, 111.6, 111.11]) {
      await host.resizeWidget(inst, { ...CELLS.M, h })
      expect(host.findAll('flag')).toHaveLength(2)
      expect(host.prop('flags-widget', 'badge')).toBe('1 more')
      // Each row and the hairline between them: never more than the body.
      const rows = host.findAll('flag-row').map((n) => Number(n.props?.height))
      expect(rows.reduce((sum, one) => sum + one, 0) + rows.length - 1).toBeLessThanOrEqual(h)
    }
    await host.resizeWidget(inst, { ...CELLS.M, h: 100 })
    expect(host.findAll('flag')).toHaveLength(1)
    expect(host.prop('flags-widget', 'badge')).toBe('2 more')
  })

  it('ask in their place when marked so', async () => {
    const { host, fake } = await widget('flags', 'M', {}, some)
    expect(host.findAll('flag-said').map((n) => n.props?.text)).toEqual(['On for 25%', 'Asks before turning on'])
    await host.toggle(host.findAll('flag')[1].id)
    expect(fake.calls('update')).toHaveLength(0)
    await host.press('flag-confirm')
    expect(fake.get('feature-flags', 'maintenance')).toBe(true)
  })

  it('say who reacts before turning on', async () => {
    const fake = acme()
    fake.listeners = {
      'feature-flags/new-search': [
        { target: 'web::reload', worker: 'web', exact: true },
        { target: 'search::reindex', worker: 'search', exact: true },
      ],
    }
    const { host } = await widget('flags', 'L', {}, { fake, ...some })
    expect(host.findAll('flag-said').map((n) => n.props?.text)).toEqual([
      'On for 25%',
      'Asks before turning on',
      'Asks before turning on',
    ])
    await host.toggle(host.findAll('flag')[2].id)
    expect(fake.calls('update')).toHaveLength(0)
    expect(host.prop('flag-reaction', 'text')).toBe('2 functions react to this')
    expect(words(host)).toContain('Turn on new-search, enabled?')
    await host.press('flag-confirm')
    expect(fake.get('feature-flags', 'new-search')).toEqual({ enabled: true, owner: 'search' })
    // Only the switches ask who listens, each of its own key.
    expect(fake.calls('watchers').some((asked) => asked.scope === 'counters')).toBe(false)
  })

  it('say how to have some', async () => {
    const { host } = await widget('flags', 'M', {}, pins(['counters', 'signups-today']))
    expect(words(host, 'hint')).toEqual(['Pin a flag in State, a yes or no, to turn it on and off here.'])
  })
})

describe('live', () => {
  it('says how much is written and where, never what', async () => {
    const { host, fake } = await widget('live', 'L')
    expect(words(host, 'hint')).toEqual(['Waiting for the first write.'])
    await fake.write('sessions', 'u_19be', { token: 'hunter2' }, 'auth::login')
    await fake.write('orders', '4801', undefined, 'shop::clean')
    await host.tick(1000)
    expect(host.prop('live-widget', 'badge')).toMatch(/^2 writes in \d+ s$/)
    expect(host.findAll('changed').map((n) => n.props?.text)).toEqual(['orders / 4801', 'sessions / u_19be'])
    expect(words(host)).toEqual(expect.arrayContaining(['Deleted by shop::clean', 'Written by auth::login']))
    expect(host.messages.join('')).not.toContain('hunter2')
  })

  it('draws only whole rows, from the body it has', async () => {
    const drawn = async (size: 'M' | 'L') => {
      const { host, fake } = await widget('live', size)
      for (const key of ['4821', '4822', '4823', '4824', '4825', '4826']) {
        await fake.write('orders', key, { n: 1 }, 'checkout::start')
      }
      await host.tick(1000)
      const rows = host.findAll('changed').length
      const chart = host.prop('live-bars', 'height') as number
      return { rows, chart, used: chart + (rows ? 8 : 0) + rows * 48 }
    }
    // M: 112 dp under the header; the chart gives way for one row, whole.
    expect(await drawn('M')).toEqual({ rows: 1, chart: 56, used: 112 })
    // L: the chart as it is, and the rows that fit under it.
    expect(await drawn('L')).toEqual({ rows: 4, chart: 72, used: 272 })
  })

  it('of one scope', async () => {
    const { host } = await widget('live', 'M', { of: 'scope' })
    expect(words(host, 'hint')).toEqual(["Choose the scope in the widget's settings."])
    expect(host.subscriptions.size).toBe(0)
    const one = await widget('live', 'M', { of: 'scope', scope: 'orders' })
    expect(filters(one.host)).toEqual([{ 'input.scope': { $eq: 'orders' } }])
    expect(one.host.prop('live-widget', 'openParams')).toEqual({ scope: 'orders' })
    expect(one.host.widgetForm('live', 'M', { of: 'all' })).toEqual(['of'])
  })

  it('starts over when it is to listen to something else, also before a scope is chosen', async () => {
    const { host, fake, inst } = await widget('live', 'L')
    await fake.write('orders', '4801', 1)
    await host.tick(1000)
    expect(host.findAll('changed')).toHaveLength(1)
    await host.setWidgetParams(inst, { of: 'scope' })
    await host.tick(1000)
    expect(words(host, 'hint')).toEqual(["Choose the scope in the widget's settings."])
    expect(host.findAll('changed')).toHaveLength(0)
    expect(host.prop('live-widget', 'badge') ?? null).toBeNull()
  })

  it('its rate goes down to none, and starts over when it hears again', async () => {
    const { host, fake } = await widget('live', 'M')
    await fake.write('orders', '4801', 1)
    await host.tick(70_000)
    expect(host.prop('live-widget', 'badge')).toBe('0 writes a minute')
    await fake.write('orders', '4801', 2)
    await host.tick(1000)
    await host.env({ online: false })
    await host.env({ online: true })
    await host.tick(100)
    expect(words(host, 'hint')).toEqual(['Waiting for the first write.'])
    expect(host.prop('live-widget', 'badge') ?? null).toBeNull()
  })

  it('listens only while it is on screen, and starts its count over', async () => {
    const { host, fake, inst } = await widget('live', 'M')
    await fake.write('orders', '4801', 1)
    await host.tick(1000)
    await host.env({ visible: false })
    expect(host.subscriptions.size).toBe(0)
    await host.tick(60_000)
    await host.env({ visible: true })
    await fake.write('orders', '4801', 2)
    await host.tick(1000)
    expect(host.prop('live-widget', 'badge')).toMatch(/^1 write in [12] s$/)
    await host.unmountWidget(inst)
    expect(host.subscriptions.size).toBe(0)
  })
})

describe('the breakdown', () => {
  it('counts the keys by the field chosen, as they change', async () => {
    const { host, fake } = await widget('breakdown', 'L', { scope: 'orders', field: 'status' })
    expect(host.prop('breakdown-widget', 'title')).toBe('orders, by status')
    expect(host.prop('total', 'text')).toBe('30')
    // The count big, by the scope's name, and the rows over the height, a hairline between them.
    expect([host.prop('total', 'role'), host.prop('of', 'text')]).toEqual(['display', 'orders'])
    const parts = host.findAll('part').length
    expect(parts).toBeGreaterThan(1)
    expect(host.findAll({ type: 'Divider' })).toHaveLength(parts - 1)
    const shown = () => {
      const counts = host.findAll('part-count').map((n) => n.props?.text)
      return Object.fromEntries(host.findAll('part').map((n, i) => [n.props?.text, counts[i]]))
    }
    const before = shown()
    await fake.write('orders', '4801', { ...(fake.get('orders', '4801') as Any), status: 'shipped' })
    await host.tick(1000)
    expect(Number(shown().shipped)).toBe(Number(before.shipped) + 1)
    expect(Number(shown().paid)).toBe(Number(before.paid) - 1)
  })

  it('a value seen once does not take the rest away, and what does not fit is counted', async () => {
    const { host, fake } = await widget('breakdown', 'L', { scope: 'orders', field: 'status' })
    const parts = host.findAll('part').length
    await fake.write('orders', '4801', { ...(fake.get('orders', '4801') as Any), status: 'lost' })
    await host.tick(1000)
    expect(host.findAll('part').map((n) => n.props?.text)).toContain('lost')
    expect(host.findAll('part')).toHaveLength(parts + 1)
    for (const i of [2, 3, 4, 5, 6, 7]) {
      await fake.write('orders', `480${i}`, { ...(fake.get('orders', `480${i}`) as Any), status: `odd ${i}` })
    }
    await fake.write('orders', '4809', 'not an order')
    await host.tick(1000)
    expect(host.prop('breakdown-widget', 'badge')).toMatch(/^\d more$/)
    expect(host.prop('of', 'text')).toBe('orders, 1 without status')
  })

  it('writes its numbers as the locale of the person does', async () => {
    const orders = Array.from({ length: 1204 }, (_, i) => [`o${i}`, { status: i % 2 ? 'paid' : 'shipped' }])
    const fake = new FakeState().put('orders', Object.fromEntries(orders))
    const { host } = await widget('breakdown', 'L', { scope: 'orders', field: 'status' }, { fake })
    const said = () => [host.prop('total', 'text'), ...host.findAll('part-count').map((n) => n.props?.text)]
    expect(said()).toEqual(['1,204', '602', '602'])
    await host.env({ locale: 'pt-BR' })
    expect(said()).toEqual(['1.204', '602', '602'])
    await host.env({ locale: 'fr-FR' })
    expect(said()[0]).toBe('1\u202f204')
  })

  it('shows nothing of a scope until the person chose the field', async () => {
    const keys = Array.from({ length: 12 }, (_, i) => [`u${i}`, { api_key: `sk-live-${i % 3}`, n: i }])
    const fake = new FakeState().put('users', Object.fromEntries(keys))
    const { host } = await widget('breakdown', 'L', { scope: 'users', field: ' ' }, { fake })
    expect(words(host, 'hint')).toEqual(["Choose the field to count by in the widget's settings."])
    expect(host.prop('breakdown-widget', 'title')).toBe('users')
    expect(words(host).join(' ')).not.toContain('sk-live')
    expect(fake.calls('entries')).toHaveLength(0)
  })

  it('says what is missing', async () => {
    const why = async (params: Json, fake?: FakeState) =>
      words((await widget('breakdown', 'M', params, fake ? { fake } : {})).host, 'hint')
    expect(await why({})).toEqual(["Choose a scope in the widget's settings."])
    expect(await why({ scope: 'orders', field: 'total' })).toEqual(['total holds no texts to count here.'])
    expect(await why({ scope: 'nope', field: 'x' })).toEqual(['It has no keys.'])
    const bad = acme()
    bad.overrides.entries = () => {
      throw new Error('ENTRIES_ERROR: Failed to read entries: io')
    }
    expect(await why({ scope: 'orders', field: 'status' }, bad)).toEqual([
      'It could not be read. Failed to read entries: io',
    ])
  })
})

describe('numbers in words', () => {
  it('group as the locale does', () => {
    const group = (locale: string) => marksOf(locale).group
    expect(['en-US', 'pt-BR', 'de-DE', 'de-CH', 'sv-SE', 'es-MX', 'xx'].map(group)).toEqual([
      ',',
      '.',
      '.',
      '’',
      '\u00a0',
      ',',
      ',',
    ])
    // Spanish and Polish leave four digits together.
    expect([marksOf('es-ES').from, marksOf('pl-PL').from, marksOf('pt-BR').from]).toEqual([5, 5, 4])
  })
})
