import { describe, expect, it } from 'vitest'
import { acme, FakeState, type Json, NOW, order, start, WIDE, words } from './fake'

type Any = Record<string, any>
const open = (scope: string, options: Parameters<typeof start>[0] = {}) =>
  start({ page: 'scope', params: { scope }, ...options })
const many = (n: number, value: Json = 1) =>
  Object.fromEntries(Array.from({ length: n }, (_, i) => [`k${100 + i}`, value]))
const column = (host: { prop(t: string, n: string): unknown }, title: string) =>
  (host.prop('table', 'columns') as Any[]).find((c) => c.title === title) as Any

describe('a scope whose values look alike', () => {
  it('is a table with what is in each column', async () => {
    const { host } = await open('orders', { env: WIDE })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('30 keys, 6 fields in common')
    expect((host.prop('table', 'columns') as Any[]).map((c) => c.title)).toEqual([
      'key',
      'status',
      'total',
      'gift',
      'paid_at',
      'customer',
      'items',
    ])
    expect(column(host, 'key').summary.text).toBe('4800 to 4829')
    // As wide as the keys and their ends, not a text's 180 dp: more columns beside the panel.
    expect(column(host, 'key').width).toBe(112)
    expect(column(host, 'status').summary.kind).toBe('split')
    expect(column(host, 'total')).toMatchObject({ detail: 'number', decimals: 1, summary: { kind: 'bars' } })
    expect(column(host, 'paid_at').type).toBe('time')
    // The greatest key first, and it opens beside the table (board S7).
    expect(host.keys('table')[0]).toBe('4829')
    expect(host.prop('panel-title', 'text')).toBe('4829')
    expect((host.items('table') as Any[]).find((row) => row.key === '4800')).toMatchObject({
      cells: ['4800', 'paid', 20.5, true, null, expect.any(String), 1],
    })
  })

  it('orders by a column, one way and the other, with nothing last', async () => {
    const { host } = await open('orders', { env: WIDE })
    await host.sort('table', 'field:total')
    const totals = () => (host.items('table') as Any[]).map((r) => r.cells[2])
    expect(totals()).toEqual([...totals()].sort((a, b) => a - b))
    await host.sort('table', 'field:total')
    expect(host.prop('table', 'sort')).toEqual({ id: 'field:total', dir: 'desc' })
    expect(totals()[0]).toBe(Math.max(...totals()))
    await host.sort('table', 'field:paid_at')
    expect((host.items('table') as Any[]).slice(-6).every((r) => r.cells[4] === null)).toBe(true)
  })

  it('filters by a part of a summary, and the filter comes off', async () => {
    const { host, fake } = await open('orders', { env: WIDE })
    await host.filter('table', 'field:status', 'shipped')
    const shipped = [...(fake.scopes.get('orders') ?? [])].filter(([, v]) => (v as Any).status === 'shipped').length
    expect(host.keys('table')).toHaveLength(shipped)
    expect(host.prop('filter', 'text')).toBe('status is shipped')
    expect(host.prop('table-line', 'text')).toBe(`${shipped} of 30 keys`)
    await host.press('filter')
    expect(host.keys('table')).toHaveLength(30)
    await host.type('table-search', '4807')
    expect(host.keys('table')).toEqual(['4807'])
    await host.type('table-search', 'no such thing (a+)+$')
    expect(host.findAll('table-none')).toHaveLength(1)
  })

  it('opens a row beside it, to read first', async () => {
    const { host } = await open('orders', { env: WIDE })
    await host.select('table', '4801')
    expect(host.prop('panel-title', 'text')).toBe('4801')
    expect(host.prop('value', 'editable')).not.toBe(true)
    // Its last writes, even before one is seen.
    expect(words(host, 'no-writes')).toEqual([
      'None since the app began to watch. Each write shows here as it happens, with who made it.',
    ])
    await host.select('table', '4801')
    expect(host.findAll('panel')).toHaveLength(0)
  })

  it('compares the row with the rest', async () => {
    const fake = new FakeState().put(
      's',
      Object.fromEntries([10, 10, 10, 10, 60].map((total, i) => [`k${i}`, { total, name: `n${i}` }])),
    )
    // The first row, the greatest key, opens beside the table (board S7).
    const { host } = await open('s', { fake, env: WIDE })
    expect(host.prop('panel-title', 'text')).toBe('k4')
    expect(words(host)).toContain('total is 3 times the average of 20. None is larger.')
  })

  it('takes columns off, and keeps that and the view on the device', async () => {
    const { host } = await open('orders', {
      env: WIDE,
      ui: { actionMenu: (args) => (args as Any).actions.findIndex((a: Any) => a.label === 'Show as a list') },
    })
    await host.press('columns')
    await host.toggle(host.findAll('column')[0].id)
    expect(column(host, 'status')).toBeUndefined()
    await host.press('scope-menu')
    expect(host.findAll('table')).toHaveLength(0)
    expect(host.storage.get('views')).toEqual([{ scope: 'orders', as: 'list', hidden: ['status'] }])
    const again = await open('orders', { env: WIDE, storage: { views: host.storage.get('views') as Json } })
    expect(again.host.findAll('keys')).toHaveLength(1)
  })

  it('in a compact window: the spread filters above the cards, and a menu orders', async () => {
    const { host, fake } = await open('orders', {
      ui: { actionMenu: (args) => (args as Any).actions.findIndex((a: Any) => a.label === 'total') },
    })
    const labels = host.prop('split', 'labels') as string[]
    await host.select('split', labels.indexOf('shipped'))
    expect(host.keys('table').every((key) => (fake.get('orders', String(key)) as Any).status === 'shipped')).toBe(true)
    await host.press('order')
    expect(host.prop('order', 'text')).toBe('By total')
    await host.select('table', host.keys('table')[0] as string)
    expect(host.deck.at(-1)?.name).toBe('key')
  })
})

describe('a larger scope', () => {
  const large = (n: number) => {
    const fake = new FakeState()
    return fake.put('orders', Object.fromEntries(Array.from({ length: n }, (_, i) => [`k${10_000 + i}`, order(i)])))
  }

  it('says how much it read, and reads on at the end', async () => {
    const { host, fake } = await open('orders', { fake: large(700), env: WIDE })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('The first 100 of 700 keys')
    // Said once, by the page: the table does not say it again.
    expect(words(host).filter((w) => w === 'The first 100 of 700 keys')).toHaveLength(1)
    await host.emit('table', 'endReached')
    await host.tick(500)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('The first 600 of 700 keys')
    // Pages; the row open beside the table reads its key by name.
    expect(fake.calls('entries').flatMap((p) => (p.keys ? [] : [p.limit]))).toEqual([100, 500])
  })

  it('an order or a search reads them all first, up to a limit it tells', async () => {
    const { host } = await open('orders', { fake: large(700), env: WIDE })
    await host.sort('table', 'field:total')
    await host.tick(500)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toMatch(/^700 keys, /)

    const more = await open('orders', { fake: large(3000), env: WIDE })
    await more.host.type('table-search', 'k1')
    await more.host.tick(500)
    expect(more.host.prop({ type: 'Page' }, 'subtitle')).toBe('The first 2,000 of 3,000 keys')
    expect(words(more.host, 'rest')[0]).toMatch(/^Only the first 2,000 of 3,000 keys were searched/)
  })

  it('opens with the greatest keys first, and the other way reads them all', async () => {
    const { host, fake } = await open('orders', { fake: large(700), env: WIDE })
    expect(host.prop('table', 'sort')).toEqual({ id: 'key', dir: 'desc' })
    expect(host.keys('table').slice(0, 2)).toEqual(['k10699', 'k10698'])
    expect(fake.calls('entries')[0]).toMatchObject({ limit: 100, reverse: true })
    // Of the keys read: the page's subtitle says of how many.
    expect(column(host, 'gift').summary.text).toMatch(/^\d+% yes$/)
    await host.sort('table', 'key')
    await host.tick(500)
    expect(host.prop('table', 'sort')).toEqual({ id: 'key', dir: 'asc' })
    expect(host.keys('table').slice(0, 2)).toEqual(['k10000', 'k10001'])
    expect(host.prop({ type: 'Page' }, 'subtitle')).toMatch(/^700 keys, /)
  })

  it('rows of many fields count for more: it reads fewer of them', async () => {
    const wide = (i: number) => Object.fromEntries(Array.from({ length: 150 }, (_, f) => [`f${f}`, i * f]))
    const fake = new FakeState().put(
      'metrics',
      Object.fromEntries(Array.from({ length: 900 }, (_, i) => [`k${1000 + i}`, wide(i)])),
    )
    const { host } = await open('metrics', { fake, env: WIDE })
    await host.sort('table', 'field:f1')
    await host.tick(500)
    const line = String(host.prop({ type: 'Page' }, 'subtitle'))
    const read = Number(/The first (\d+) of 900 keys/.exec(line)?.[1])
    expect(read).toBeGreaterThanOrEqual(100)
    expect(read).toBeLessThan(200)
    expect(words(host, 'rest')[0]).toMatch(/^Only the first/)
    expect(host.prop('table-hidden', 'text')).toBe('111 fields more than the table takes. Open a key to see them all.')
  })

  it('what a search found past the keys read is read again after a time unheard', async () => {
    const fake = large(3000)
    const { host } = await open('orders', { fake, env: WIDE })
    await host.type('table-search', 'k10007')
    await host.tick(1000)
    expect(host.keys('table')).toEqual(['k10007'])
    await host.env({ online: false })
    fake.change('orders', 'k10007', undefined, null)
    await host.env({ online: true })
    await host.tick(2000)
    expect(host.keys('table')).toEqual([])
  })

  it('keys that keep coming do not grow it without end', async () => {
    const { host, fake } = await open('orders', { fake: large(1990), env: WIDE })
    await host.type('table-search', 'k')
    await host.tick(500)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toMatch(/^1,990 keys, /)
    for (let i = 0; i < 30; i++) await fake.write('orders', `a${100 + i}`, 1)
    await host.tick(1500)
    expect(host.prop('table-line', 'text')).toMatch(/of the first 2,000 of 2,020 keys$|^The first 2,000 of 2,020 keys$/)
  })

  it('a page that fails leaves the rest on screen, with a way on', async () => {
    const { host, fake } = await open('orders', { fake: large(700), env: WIDE })
    fake.overrides.entries = () => {
      throw new Error('ENTRIES_ERROR: Failed to read entries: gone')
    }
    await host.emit('table', 'endReached')
    expect(words(host, 'rest')[0]).toBe('The rest could not be read. Failed to read entries: gone')
    delete fake.overrides.entries
    await host.press('rest-retry')
    await host.tick(500)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('The first 600 of 700 keys')
  })
})

describe('what is written while it is open', () => {
  it('changes, comes and goes in the order of keys', async () => {
    const { host, fake } = await open('orders', { env: WIDE })
    await fake.write('orders', '4801', { ...(fake.get('orders', '4801') as Any), total: 999 })
    await fake.write('orders', '4801b', order(1))
    await fake.write('orders', '4800', undefined)
    await host.tick(500)
    // The greatest key first: the least ones end the table.
    expect(host.keys('table').slice(-3)).toEqual(['4802', '4801b', '4801'])
    expect((host.items('table') as Any[]).at(-1)?.cells[2]).toBe(999)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toMatch(/^30 keys, /)
  })

  it('a change heard while a page was out wins over the page', async () => {
    const fake = acme()
    const { host } = await open('orders', { fake, env: WIDE })
    fake.hold('entries')
    await host.env({ online: false })
    await host.env({ online: true })
    // The page is answered from before the write.
    const old = structuredClone(fake.get('orders', '4801')) as Any
    fake.overrides.entries = (p) =>
      p.keys ? fake.own('entries', p) : { entries: [{ key: '4801', value: old }], total: 1 }
    await fake.write('orders', '4801', { ...old, total: 777 })
    await fake.release('entries')
    await host.tick(500)
    expect(host.items('table')).toHaveLength(1)
    const total = (host.prop('table', 'columns') as Any[]).findIndex((c) => c.title === 'total')
    expect((host.items('table') as Any[])[0].cells[total]).toBe(777)
  })

  it('does not turn the table into a list under the person', async () => {
    const { host, fake } = await open('counters', { env: WIDE })
    expect(host.findAll('keys')).toHaveLength(1)
    for (const key of ['a', 'b', 'c']) await fake.write('counters', key, { x: 1, y: 2 })
    await host.tick(500)
    expect(host.findAll('keys')).toHaveLength(1)
  })
})

describe('a scope of different things', () => {
  it('is a list that says what each key holds', async () => {
    const { host, fake } = await open('sessions')
    // The greatest key first (board S6).
    expect((host.items('keys') as Any[]).map((r) => [r.title, r.preview])).toEqual([
      ['u_19be', `ana · ${NOW + 3_600_000}`],
      ['note', 'free text'],
      ['n', '7'],
    ])
    // A key heard changing keeps its place and says when; one created while it is open comes at the top.
    await fake.write('sessions', 'n', 8)
    await fake.write('sessions', 'a_new', 1)
    await host.tick(500)
    expect((host.items('keys') as Any[]).map((r) => [r.title, r.preview, r.at ?? null])).toEqual([
      ['a_new', '1', NOW + 1000],
      ['u_19be', `ana · ${NOW + 3_600_000}`, null],
      ['note', 'free text', null],
      ['n', '8', NOW + 1000],
    ])
  })

  it('a key created while it is open keeps its place, however much is written after', async () => {
    const fake = new FakeState().put('s', { z: 'text', b: 1 })
    const { host } = await open('s', { fake })
    await fake.write('s', 'a', 1)
    await host.tick(500)
    const keys = () => host.keys('keys')
    expect(keys()).toEqual(['a', 'z', 'b'])
    for (let i = 0; i < 600; i++) await fake.write('s', 'b', i)
    await host.tick(1000)
    expect(keys()).toEqual(['a', 'z', 'b'])
  })

  it('a value too large is named, not fetched', async () => {
    const fake = acme()
    fake.put('sessions', { huge: 'x'.repeat(300_000) })
    const { host } = await open('sessions', { fake })
    expect((host.items('keys') as Any[]).find((r) => r.key === 'huge')?.preview).toBe('Over 300 KB: shown on its page')
  })
})

it('exports the rows on screen as JSON, and says what is missing', async () => {
  const menu = { actionMenu: (args: Json) => (args as Any).actions.findIndex((a: Any) => a.label.startsWith('Export')) }
  const fake = acme(120).put('orders', {
    é: { status: '“ok” 👋', total: 1, gift: true, paid_at: null, customer: {}, items: [] },
  })
  const { host } = await open('orders', { fake, env: WIDE, ui: menu })
  await host.press('scope-menu')
  for (let i = 0; i < 20; i++) await host.tick(10)
  const [file] = host.saved as Any[]
  const saved = JSON.parse(Buffer.from(file.data, 'base64').toString('utf8'))
  expect(file).toMatchObject({ mime: 'application/json', filename: 'orders.json' })
  expect(Object.keys(saved)).toHaveLength(100)
  // The greatest keys are the ones read.
  expect(saved['4900']).toEqual(fake.get('orders', '4900'))
  expect(host.toasts.at(-1)?.text).toMatch(/, only the keys read so far$/)
})

describe('what an export has', () => {
  const menu = { actionMenu: (args: Json) => (args as Any).actions.findIndex((a: Any) => a.label.startsWith('Export')) }
  const saved = (host: Awaited<ReturnType<typeof open>>['host']) =>
    Object.keys(JSON.parse(Buffer.from((host.saved.at(-1) as Any).data, 'base64').toString('utf8')))

  it('is what the search of a list left on screen', async () => {
    const { host } = await open('feature-flags', { ui: menu })
    await host.press('scope-menu')
    await host.tick(100)
    expect(saved(host)).toHaveLength(3)
    // Three keys have no search field: with more, it has one.
    const fake = new FakeState().put('s', { ...many(20), 'the-one': 'text' })
    const list = await open('s', { fake, ui: menu })
    await list.host.type('keys-search', 'the-one')
    await list.host.press('scope-menu')
    await list.host.tick(100)
    expect(saved(list.host)).toEqual(['the-one'])
  })

  it('says it is only a part when it was, though the rest came while it was made', async () => {
    const fake = new FakeState().put('s', many(120, 'x'.repeat(3000)))
    const { host } = await open('s', { fake, ui: menu })
    // The host is a while saving it.
    const inner = host as Any
    const own = inner._request.bind(inner)
    let save = () => {}
    inner._request = (id: number, method: number, args: Any) => {
      if (args.filename) save = () => own(id, method, args)
      else own(id, method, args)
    }
    await host.press('scope-menu')
    await host.tick(100)
    await host.emit('keys', 'endReached')
    await host.tick(500)
    save()
    await host.settle()
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('120 keys')
    expect(saved(host)).toHaveLength(100)
    expect(host.toasts.at(-1)?.text).toMatch(/, only the keys read so far$/)
  })
})
