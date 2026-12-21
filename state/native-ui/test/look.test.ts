/** What the first look on a real host (Android, compact) changed: the boards S1, S2, S4 and S7 as drawn. */
import type { NodeView, TestHost } from '@iii-dev/native-ui/testing'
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

/** A node's children, in its main slot. */
const kids = (node: unknown): Any[] => (node as NodeView | undefined)?.slots?.children ?? []
/** The words of a node and of everything in it. */
const inside = (host: TestHost, tag: string) =>
  host
    .findAll({}, { within: host.find(tag).id })
    .flatMap((node) =>
      ['text', 'title', 'value'].flatMap((name) =>
        typeof node.props?.[name] === 'string' ? [node.props[name] as string] : [],
      ),
    )

/** The nodes from the page down to the first one with `tag`. */
function pathTo(host: TestHost, tag: string): NodeView[] {
  const walk = (node: NodeView, trail: NodeView[]): NodeView[] | null => {
    const here = [...trail, node]
    if (node.props?.testTag === tag) return here
    for (const child of Object.values(node.slots ?? {}).flat()) {
      const found = walk(child, here)
      if (found) return found
    }
    return null
  }
  const root = host.tree()
  return (root && walk(root, [])) ?? []
}
const padding = (node: NodeView) => (node.props as Any)?.padding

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
    expect((list.host.items('keys') as Any[]).find((r) => r.key === 'a')?.preview).toBe('189.9 · x · paid')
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
    // The greatest key first.
    expect((list.host.items('keys') as Any[]).map((r) => r.preview)).toEqual(['3', '41.95 · y', '189.90 · x'])
  })
})

describe('the board (S1)', () => {
  const board = (...pins: [string, string][]) => ({
    storage: { pins: { pins: pins.map(([scope, key], i) => ({ scope, key, n: i + 1 })) } },
  })

  it('a switch is named for a screen reader, not on screen, and stands alone at the end', async () => {
    const { host } = await start(board(['feature-flags', 'checkout-v2']))
    const sw = host.find('pin-switch').props as Any
    expect(sw.label ?? null).toBeNull()
    expect(sw.a11yLabel).toBe('checkout-v2, enabled')
    expect(inside(host, 'pin-flag').slice(0, 2)).toEqual(['feature-flags', 'checkout-v2'])
    // `enabled` says what it turns on: it isn't written.
    expect(host.findAll('pin-detail').every((n) => n.props?.visible === false)).toBe(true)
  })

  it('names the field it writes when its name doesn not say', async () => {
    const fake = acme()
    fake.put('beta', { search: { beta: false, rollout: 10 } })
    const { host } = await start({ fake, ...board(['beta', 'search']) })
    expect(host.prop('pin-detail', 'text')).toBe('beta')
  })

  it('its percentage is at the end of the slider’s line, not over the thumb', async () => {
    const { host } = await start(board(['feature-flags', 'checkout-v2']))
    const slider = host.find('pin-share').props as Any
    expect(slider.label ?? null).toBeNull()
    expect(slider.a11yLabel).toBe('rollout percent')
    expect(slider.weight).toBe(1)
    expect(host.prop('pin-percent', 'text')).toBe('25%')
    const line = pathTo(host, 'pin-share').at(-2) as Any
    expect(line.type).toBe('Row')
    expect(kids(line).map((c: Any) => c.props?.testTag)).toEqual(['pin-share', 'pin-percent'])
  })

  it('a counter is half a line, its scope above its key, even alone; a switch takes the whole line', async () => {
    const { host } = await start(board(['counters', 'signups-today'], ['feature-flags', 'maintenance']))
    expect(inside(host, 'pin-number').slice(0, 3)).toEqual(['counters', 'signups-today', '128'])
    const counter = pathTo(host, 'pin-number').at(-2) as Any
    expect(counter.type).toBe('Row')
    expect(kids(counter)).toHaveLength(2)
    expect(kids(counter)[1].props?.weight).toBe(1)
    const flag = pathTo(host, 'pin-flag').at(-2) as Any
    expect(kids(flag)).toHaveLength(1)
  })

  it('two figures share a line', async () => {
    const fake = acme()
    fake.put('counters', { a: 1, b: 2 })
    const { host } = await start({ fake, ...board(['counters', 'a'], ['counters', 'b']) })
    const row = pathTo(host, 'pin-number').at(-2) as Any
    expect(kids(row).map((c: Any) => c.props?.testTag)).toEqual(['pin-number', 'pin-number'])
  })
})

describe('a scope in a compact window (S7)', () => {
  const open = (options: Parameters<typeof start>[0] = {}) =>
    start({ fake: shop(), page: 'scope', params: { scope: 'orders' }, ...options })

  it('puts its search and its order on one line, and says how much it read once', async () => {
    const { host } = await open()
    const line = pathTo(host, 'table-search').at(-2) as Any
    expect(kids(line).map((c: Any) => c.props?.testTag)).toEqual(['table-search', 'order'])
    expect(host.findAll('table-line').filter((n) => n.props?.visible !== false && n.props?.text)).toHaveLength(0)
    await host.type('table-search', '480')
    expect(words(host, 'table-line')).toEqual(['10 of 30 keys'])
  })

  it('orders in the words of each kind, and marks only the one in force', async () => {
    const menus: Any[] = []
    let pick: string | null = null
    const { host } = await open({
      ui: {
        actionMenu: (args) => {
          menus.push(args as Any)
          return (args as Any).actions.findIndex((a: Any) => a.label === pick)
        },
      },
    })
    const said = () => (menus.at(-1) as Any).actions.filter((a: Any) => 'checked' in a || 'hint' in a)
    /** Opens the menu and leaves it as it is. */
    const look = async () => {
      pick = null
      await host.press('order')
      return said()
    }
    // As the worker reads them: the greatest keys first.
    expect(await look()).toEqual([{ label: 'key', checked: true, hint: 'Z to A' }])
    expect((menus.at(-1) as Any).actions.find((a: Any) => a.label === 'status')).toEqual({ label: 'status' })
    for (const [field, ways] of [
      ['total', ['Lowest first', 'Highest first']],
      ['paid_at', ['Oldest first', 'Newest first']],
      ['gift', ['No first', 'Yes first']],
      ['items', ['Fewest items first', 'Most items first']],
      ['status', ['A to Z', 'Z to A']],
    ] as const) {
      pick = field
      await host.press('order')
      expect(await look()).toEqual([{ label: field, checked: true, hint: ways[0] }])
      pick = field
      await host.press('order')
      expect(await look()).toEqual([{ label: field, checked: true, hint: ways[1] }])
      expect(host.prop('order', 'a11yLabel')).toBe(`Order by ${field}, ${ways[1].toLowerCase()}`)
      // Back to the first way, for the next field to start from.
      pick = field
      await host.press('order')
    }
  })
})

describe('Live (S2)', () => {
  it('has the filter in its header, by kind of change', async () => {
    const { host, fake } = await start({
      page: 'live',
      ui: { actionMenu: (args) => (args as Any).actions.findIndex((a: Any) => a.label === 'Only deletions') },
    })
    await fake.write('sessions', 'u_19be', undefined, 'auth::logout')
    await fake.write('counters', 'signups-today', 129)
    await host.tick(500)
    expect(host.items('changes')).toHaveLength(2)
    await host.press('live-filter')
    expect((host.items('changes') as Any[]).map((r) => r.title)).toEqual(['sessions / u_19be, deleted'])
    expect(host.prop('live-filter', 'active')).toBe(true)
  })

  it('a row: its kind in a tinted square, the scope muted before the key', async () => {
    const { host, fake } = await start({ page: 'live' })
    await fake.write('sessions', 'u_19be', undefined, 'auth::logout')
    await fake.write('sessions', 'fresh', 1, null)
    await fake.write('counters', 'signups-today', 129)
    await host.tick(500)
    expect((host.items('changes') as Any[]).map((r) => [r.where, r.shown, r.hue])).toEqual([
      // Hues travel as their index: none, green, rose.
      ['counters /', 'signups-today', 0],
      ['sessions /', 'fresh', 4],
      ['sessions /', 'u_19be', 6],
    ])
    const square = host.findAll({ type: 'Avatar' }, { templates: true })[0] as Any
    expect(square.props).toMatchObject({ shape: 'rounded', size: 28 })
  })
})

describe('rows outside a list', () => {
  it('start where the title of their section does, outside the page’s padding', async () => {
    const fake = shop()
    fake.listeners = { 'orders/4801': [{ target: 'email::receipt', worker: 'email', exact: true }] }
    const { host } = await start({ fake, page: 'key', params: { scope: 'orders', key: '4801' } })
    await fake.write('orders', '4801', { ...(fake.get('orders', '4801') as Any), status: 'shipped' })
    for (const section of ['who-listens', 'last-writes']) {
      const trail = pathTo(host, section)
      expect(trail.length).toBeGreaterThan(0)
      // No container above the section pads it at the sides.
      for (const above of trail.slice(0, -1)) {
        const pad = padding(above)
        expect(Array.isArray(pad) ? (pad[1] ?? pad[0]) : (pad ?? 0)).toBe(0)
      }
      const [title, ...rows] = kids(trail.at(-1)) as Any[]
      expect(title.props.padding[3]).toBe(16)
      for (const row of rows.filter((r) => r.type === 'ListRow')) expect(row.props.padding).toEqual([0, 16])
    }
  })

  it('the board’s way to the feed as well', async () => {
    const { host } = await start()
    const trail = pathTo(host, 'activity')
    expect(trail.at(-1)?.props?.padding).toEqual([0, 16])
  })
})
