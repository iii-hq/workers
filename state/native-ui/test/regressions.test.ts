/** Ways this app once lost a change, stopped, said something false or showed too much. */

import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { acme, FakeState, flagLine, type Json, MIN, NOW, order, start, WIDE, words } from './fake'

type Any = Record<string, any>
type Host = Awaited<ReturnType<typeof start>>['host']
const open = (options: Parameters<typeof start>[0] = {}) =>
  start({ page: 'key', params: { scope: 'orders', key: '4801' }, ...options })
const value = (host: Host) => (host.prop('value', 'value') as [Json])[0] as Any
const stored = (fake: FakeState) => fake.get('orders', '4801') as Any
const pins = (...list: [string, string][]) => ({ pins: list.map(([scope, key]) => ({ scope, key })) })
/** Answers the menu with the action of that name. */
const menu = (label: string) => (args: Json) => (args as Any).actions.findIndex((a: Any) => a.label === label)
const many = (n: number, value: (i: number) => Json) =>
  Object.fromEntries(Array.from({ length: n }, (_, i) => [`k${10_000 + i}`, value(i)]))

describe('what is typed while a save is out', () => {
  it('stays, over what the save wrote', async () => {
    const { host, fake } = await open()
    fake.hold('update')
    await host.edit('value', ['status'], 'shipped')
    await host.press('save')
    await host.edit('value', ['total'], 999)
    fake.change('orders', '4801', { ...stored(fake), note: 'theirs' }, null)
    await fake.release('update')
    await host.tick(500)
    expect(value(host)).toMatchObject({ status: 'shipped', total: 999 })
    expect(host.prop('changes-count', 'text')).toBe('1 change')
    expect(stored(fake)).toMatchObject({ status: 'shipped', total: 57.5 })
    await host.press('save')
    await host.tick(500)
    expect(stored(fake)).toMatchObject({ status: 'shipped', total: 999, note: 'theirs' })
    expect(fake.calls('update').at(-1)?.ops).toEqual([{ type: 'set', path: 'total', value: 999 }])
    expect(value(host)).toMatchObject({ total: 999, note: 'theirs' })
    expect(host.findAll('save')).toHaveLength(0)
  })

  it('stays in the JSON tab too, finished or not', async () => {
    for (const typed of ['"first and a second part"', '"first and half of']) {
      const { host, fake } = await open({ params: { scope: 'sessions', key: 'note' } })
      fake.hold('update')
      await host.select('as', 1)
      await host.type('json-edit', '"first"')
      await host.press('save')
      await host.type('json-edit', typed)
      await fake.release('update')
      await host.tick(500)
      expect(fake.get('sessions', 'note')).toBe('first')
      expect(host.prop('json-edit', 'value')).toBe(typed)
      expect(host.findAll('save')).toHaveLength(1)
    }
  })

  it('stays when there was nothing to write, and when not all was written', async () => {
    const { host, fake } = await open()
    fake.hold('entries')
    await host.edit('value', ['status'], 'shipped')
    await host.press('save')
    await host.edit('value', ['total'], 999)
    fake.change('orders', '4801', { ...stored(fake), status: 'shipped' }, null)
    await fake.release('entries')
    await host.tick(500)
    expect(fake.calls('update')).toHaveLength(0)
    expect([value(host).total, host.prop('changes-count', 'text')]).toEqual([999, '1 change'])

    const partly = await open()
    partly.fake.overrides.update = () => {
      const old = stored(partly.fake)
      const now = { ...old, status: 'shipped', more: 1 }
      partly.fake.put('orders', { '4801': now })
      return { old_value: old, new_value: now, errors: [{ message: 'no gift' }] }
    }
    await partly.host.edit('value', ['status'], 'shipped')
    await partly.host.edit('value', ['gift'], true)
    partly.fake.hold('update')
    await partly.host.press('save')
    await partly.host.edit('value', ['total'], 999)
    await partly.fake.release('update')
    expect(partly.host.prop('notice', 'headline')).toBe('Not all of it was saved: no gift')
    // Gift and total: the status landed, and what somebody else added is not the person's to remove.
    expect(partly.host.prop('changes-count', 'text')).toBe('2 changes')
    expect(value(partly.host)).toMatchObject({ status: 'shipped', gift: true, total: 999 })
  })
})

it('says what else the store changed, never that it saved alone', async () => {
  const value = { status: 'paid', items: [], cents: 100000000000001 }
  const fake = new FakeState().put('orders', { '4801': value })
  fake.overrides.update = () => ({
    old_value: value,
    new_value: { status: 'shipped', items: {}, cents: 100000000000000 },
  })
  const { host } = await open({ fake })
  await host.edit('value', ['status'], 'shipped')
  await host.press('save')
  expect(host.prop('notice', 'headline')).toBe('Saved, but the store changed items and cents too')
  expect(host.findAll('over').map((n) => [n.props?.before, n.props?.after])).toEqual([
    [[[]], [{}]],
    [[100000000000001], [100000000000000]],
  ])
  expect(host.toasts).toEqual([])

  const flag = { enabled: false, tags: [] }
  fake.put('flags', { f: flag }).overrides.update = () => ({ old_value: flag, new_value: { enabled: true, tags: {} } })
  const board = await start({ fake, storage: pins(['flags', 'f']) })
  await board.host.toggle('pin-switch')
  expect(board.host.toasts.at(-1)?.text).toBe('f was changed, but the store changed tags too.')
})

describe('a key open in two places', () => {
  /** A key edited beside the list, and the same key on the page of its scope over it. */
  const twice = async () => {
    const started = await start({ env: WIDE })
    const { host } = started
    await host.itemPress('scopes', 'scope orders')
    await host.itemPress('keys', '4801')
    await host.press('edit')
    await host.edit('value', ['status'], 'shipped')
    await host.press('open-scope')
    await host.tick(500)
    await host.select('table', '4801')
    const top = (tag: string) => host.findAll(tag).at(-1)?.id as number
    return { ...started, top }
  }

  it('has one edit: what one changes the other shows, and a save ends both', async () => {
    const { host, fake, top } = await twice()
    await host.emit(top('value'), 'edit', [['total'], 999])
    expect(host.findAll('value').map((n) => (n.props?.value as [Any])[0].total)).toEqual([999, 999])
    await host.back()
    await host.press('save')
    expect(stored(fake)).toMatchObject({ status: 'shipped', total: 999 })
    expect([host.findAll('save').length, host.findAll('notice').length]).toEqual([0, 0])
  })

  it('asks only where Save was pressed', async () => {
    const { host, fake, top } = await twice()
    await fake.write('orders', '4801', { ...stored(fake), status: 'cancelled' })
    await host.press(top('save'))
    expect(
      host.findAll({ type: 'Sheet' }).filter((n) => n.props?.open && n.props.title === 'Changed on both sides'),
    ).toHaveLength(1)
  })
})

it('Undo puts back what was deleted, not what was on screen', async () => {
  const ui = { actionMenu: menu('Delete'), confirm: () => true, toast: () => true }
  const { host, fake } = await open({ ui })
  // Written, and its event is still on the way.
  const now = { ...stored(fake), status: 'cancelled', refund: 'R-9' }
  fake.change('orders', '4801', now, 'shop::cancel')
  await host.press('more')
  expect(host.toasts.at(-1)?.text).toBe('4801 is back')
  expect(stored(fake)).toEqual(now)

  // A null is put back only when it is known to have been one.
  const nulls = new FakeState().put('s', { k: null, gone: 1 })
  const one = await start({ fake: nulls, page: 'key', params: { scope: 's', key: 'k' }, ui })
  await one.host.press('more')
  expect(nulls.get('s', 'k')).toBeNull()
  const two = await start({ fake: nulls, page: 'key', params: { scope: 's', key: 'gone' }, ui })
  nulls.change('s', 'gone', undefined, null)
  await two.host.press('more')
  expect(nulls.get('s', 'gone')).toBeUndefined()
})

it('a typed number is never another one', async () => {
  const create = async (text: string, locale: string) => {
    const { host, fake } = await start({ page: 'new', params: { scope: 's' }, env: { locale } })
    await host.type('new-key', 'n')
    await host.select('new-kind', 1)
    await host.type('new-value', text)
    const error = host.prop('new-value', 'error')
    if (!host.prop('create', 'enabled')) return error
    await host.press('create')
    return fake.get('s', 'n')
  }
  expect(await create('1,234', 'en-US')).toBe('It can be read in two ways. Write 1234 or 1.234')
  expect(await create('1,234', 'pt-BR')).toBe(1.234)
  expect(await create('1.234', 'pt-BR')).toBe('It can be read in two ways. Write 1234 or 1,234')
  expect(await create('0x10', 'en-US')).toBe('Not a number')
})

it('a tap on the board never changes a fact of a record', async () => {
  const { host, fake } = await start({ storage: pins(['orders', '4801'], ['feature-flags', 'new-search']) })
  expect(host.findAll('pin-switch').map((n) => n.props?.a11yLabel)).toEqual(['new-search, enabled'])
  expect(flagLine(host)).toBeUndefined()
  expect(host.prop('pin-title', 'text')).toBe('paid')
  expect(words(host, 'pin-line')).toEqual(['total: 57.5', 'gift: no'])
  expect(host.prop('pin-at', 'at')).toBe(NOW - MIN)
  expect(fake.calls('update')).toHaveLength(0)
})

describe('a key deleted between the check and the write', () => {
  const deleted = async () => {
    const started = await open({ ui: { toast: () => false } })
    await started.host.edit('value', ['status'], 'shipped')
    started.fake.before = () => started.fake.change('orders', '4801', undefined, null)
    const before = stored(started.fake)
    await started.host.press('save')
    await started.host.tick(500)
    expect(stored(started.fake)).toEqual({ status: 'shipped' })
    expect(started.host.prop('notice', 'headline')).toBe('It was deleted while it was being saved')
    return { ...started, before }
  }

  it('can be written whole', async () => {
    const { host, fake, before } = await deleted()
    expect(value(host)).toEqual({ ...before, status: 'shipped' })
    await host.press('write-whole')
    expect(stored(fake)).toEqual({ ...before, status: 'shipped' })
    expect([host.findAll('notice').length, host.findAll('save').length]).toEqual([0, 0])
  })

  it('can be removed', async () => {
    const { host, fake } = await deleted()
    await host.press('remove')
    expect(stored(fake)).toBeUndefined()
    expect(host.findAll('save')).toHaveLength(0)
  })

  it('is told whatever order its events come in', async () => {
    const { host, fake } = await open({ ui: { toast: () => false } })
    const before = stored(fake)
    await host.edit('value', ['status'], 'shipped')
    let gone: Any = {}
    fake.before = () => {
      gone = fake.change('orders', '4801', undefined, null)
    }
    await host.press('save')
    const made = { ...gone, event_type: 'state:created', old_value: null, new_value: { status: 'shipped' } }
    for (const event of [made, gone]) await fake.tell(event)
    await host.tick(500)
    expect(host.prop('notice', 'headline')).toBe('It was deleted while it was being saved')
    expect(value(host)).toEqual({ ...before, status: 'shipped' })
  })

  it('by a switch of the board: its page opens on it', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'checkout-v2']) })
    fake.before = () => fake.change('feature-flags', 'checkout-v2', undefined, null)
    await host.toggle('pin-switch')
    expect(fake.get('feature-flags', 'checkout-v2')).toEqual({ enabled: false })
    expect(host.toasts.at(-1)?.text).toMatch(/^checkout-v2 was deleted while you changed it, and holds only/)
    expect(host.prop('unsaved', 'text')).toBe('Changes to checkout-v2 are not saved')
    await host.press('pin-flag')
    await host.tick(500)
    expect(host.prop('notice', 'headline')).toBe('It was deleted while it was being saved')
    await host.press('write-whole')
    expect(fake.get('feature-flags', 'checkout-v2')).toEqual({ enabled: false, rollout: 25 })
  })
})

it('half a JSON is still there after going back', async () => {
  const { host, fake } = await start({ page: 'scope', params: { scope: 'sessions' } })
  await host.itemPress('keys', 'u_19be')
  await host.select('as', 1)
  const half = '{ "user": "ana", "roles": ["admin", "ops"'
  await host.type('json-edit', half)
  // The fields do not write over it.
  await host.select('as', 0)
  expect(host.prop('value', 'editable')).not.toBe(true)
  expect(host.findAll('unread')).toHaveLength(1)
  await host.back()
  await host.itemPress('keys', 'u_19be')
  expect(host.prop('json-edit', 'value')).toBe(half)
  expect([host.prop('changes-count', 'text'), host.prop('save', 'enabled')]).toEqual(['Not JSON yet', false])
  await host.type('json-edit', `${half}] }`)
  await host.press('save')
  expect(fake.get('sessions', 'u_19be')).toEqual({ user: 'ana', roles: ['admin', 'ops'] })
})

describe('within the time of a step', () => {
  it('finds a key among 20,000 scopes', async () => {
    const fake = new FakeState()
    for (let i = 0; i < 20_000; i++) {
      const hash = ((i * 2654435761) % 2 ** 32).toString(16).padStart(8, '0')
      fake.put(`session-${hash}-${i % 7 ? 'turn' : 'run'}-${i}`, { a: 1 })
    }
    const { host } = await start({ fake })
    await host.press('search')
    await host.tick(3000)
    expect(host.prop('searched', 'text')).toBe(
      'Searched 300 keys in 300 scopes. 19,700 scopes not searched: open one to search it.',
    )
    await host.type('search-text', 'session')
    await host.tick(1000)
    expect(host.items('found')).toHaveLength(200)
  })

  it('a value of as many fields as it shows is edited and saved, and one of more is not shown', async () => {
    const wide = (n: number) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`f${i}`, i]))
    const fake = new FakeState().put('s', { wide: wide(2900), wider: wide(30_000) })
    const { host } = await open({ fake, params: { scope: 's', key: 'wide' } })
    await host.edit('value', ['f7'], 8)
    await host.press('save')
    await host.tick(500)
    expect((fake.get('s', 'wide') as Any).f7).toBe(8)
    expect(host.toasts.at(-1)?.text).toBe('Saved')
    const wider = await open({ fake, params: { scope: 's', key: 'wider' } })
    expect(words(wider.host, 'nothing')[0]).toBe('Too large to show here')
    // A change of it does not stop the app either.
    await fake.write('s', 'wider', wide(30_001))
  })
})

describe('a search says what it did not look at', () => {
  it('finds numbers, and texts however deep', async () => {
    const { host } = await start({ page: 'scope', params: { scope: 'orders' }, env: WIDE })
    const find = async (text: string) => {
      await host.type('table-search', text)
      await host.tick(500)
      return host.keys('table')
    }
    expect(await find('57.5')).toEqual(['4801'])
    expect(await find('c17@example')).toEqual(['4817'])
    expect(await find('nothing like it')).toEqual([])
    expect(words(host, 'table-none')).toEqual(['No key matches'])
  })

  it('counts the values too large to search, and does not say it is not there', async () => {
    const fake = new FakeState().put('docs', { big: `${'x'.repeat(250_000)}needle`, ...many(15, () => 'hay') })
    const { host } = await start({ fake, page: 'scope', params: { scope: 'docs' } })
    await host.type('keys-search', 'needle')
    await host.tick(500)
    expect(words(host, 'keys-none')).toEqual(['Nothing with “needle” in what was searched'])
    expect(words(host, 'rest')).toEqual(['0 of 16 keys. 1 value too large to search.'])
    await host.type('keys-search', 'k10003')
    await host.tick(500)
    expect(host.keys('keys')).toEqual(['k10003'])
  })

  it('asks the worker for what is past the keys it keeps', async () => {
    const fake = new FakeState().put(
      'events',
      many(3000, (i) => ({ n: i, kind: i % 2 ? 'a' : 'b' })),
    )
    const { host } = await start({ fake, page: 'scope', params: { scope: 'events' }, env: WIDE })
    await host.type('table-search', 'k12999')
    await host.tick(2000)
    expect(host.keys('table')).toEqual(['k12999'])
    expect(fake.calls('entries').at(-1)).toMatchObject({ prefix: 'k12999' })
    expect(words(host, 'rest')).toEqual([
      'Only the first 2,000 of 3,000 keys were searched, and the ones that begin with “k12999”.',
    ])
    await fake.write('events', 'k12999', undefined)
    await host.tick(1500)
    expect(host.keys('table')).toEqual([])
    expect(words(host, 'table-none')).toEqual(['No key matches in what was searched'])
  })

  it('goes to a key of a scope too large to read the names of', async () => {
    const fake = acme()
    fake.put(
      'events',
      many(50_001, () => 1),
    )
    const { host } = await start({ fake, page: 'search' })
    await host.type('search-text', 'k59999')
    await host.tick(1000)
    expect((host.items('found') as Any[]).map((row) => [row.scope, row.key])).toEqual([['events', 'k59999']])
    expect(host.prop('searched', 'text')).toMatch(/\. In events, only keys that begin with it\.$/)
    await host.type('search-text', '59999')
    await host.tick(1000)
    expect(words(host, 'found-none')).toEqual(['Not found in what was searched'])
  })
})

it('the rest is the keys read, when there are more', async () => {
  const fake = new FakeState().put(
    'orders',
    many(1000, (i) => ({ status: 'paid', total: i === 997 ? 900 : 100 })),
  )
  const { host } = await start({ fake, page: 'scope', params: { scope: 'orders' }, env: WIDE })
  // The page has the greatest keys.
  await host.select('table', 'k10997')
  await host.tick(500)
  expect(words(host)).toContain(
    'total is 8.3 times the average of 108 in the 100 keys read so far. None of the 100 keys read so far is larger.',
  )
})

it('once nothing is changed, the screen is the store again', async () => {
  const { host, fake } = await open()
  await host.edit('value', ['status'], 'shipped')
  await fake.write('orders', '4801', { ...stored(fake), total: 7777 })
  expect(value(host).total).toBe(57.5)
  await host.edit('value', ['status'], 'paid')
  expect(value(host).total).toBe(7777)
  // A space typed in the JSON is not a change, and stays.
  await host.select('as', 1)
  const spaced = `${host.prop('json-edit', 'value')}  `
  await host.type('json-edit', spaced)
  expect(host.prop('json-edit', 'value')).toBe(spaced)
})

describe('the notice says who did what', () => {
  it('names who wrote the field, not who wrote last', async () => {
    const { host, fake } = await open()
    await host.edit('value', ['status'], 'shipped')
    await fake.write('orders', '4801', { ...stored(fake), status: 'cancelled' }, 'shop::cancel')
    await fake.write('orders', '4801', { ...stored(fake), note: 'x' }, 'audit::stamp')
    expect(host.prop('notice', 'headline')).toBe('shop::cancel just changed status')
  })

  it('tells the same change made by somebody else', async () => {
    const { host, fake } = await open()
    await host.edit('value', ['status'], 'shipped')
    await fake.write('orders', '4801', { ...stored(fake), status: 'shipped' }, 'warehouse::ship')
    expect(host.find('notice').props).toMatchObject({
      headline: 'warehouse::ship just made the same change to status',
      detail: 'It already holds what you wrote.',
    })
    await host.edit('value', ['total'], 1)
    await fake.write('orders', '4801', { ...stored(fake), note: 'x' }, 'audit::stamp')
    expect(host.prop('notice', 'detail')).toBe(
      'The rest of your changes is kept. audit::stamp also wrote note, and that stays.',
    )
  })
})

it('a small number keeps the digits that count', async () => {
  const fake = new FakeState().put('rates', { error: 0.0042 })
  const { host } = await start({ fake, storage: pins(['rates', 'error']) })
  expect(host.prop('pin-figure', 'text')).toBe('0.0042')
  await fake.write('rates', 'error', 0.0011)
  expect([host.prop('pin-figure', 'text'), host.prop('pin-delta', 'text')]).toEqual(['0.0011', '-0.0031'])
})

it('a value that is no row says what it is, and no size it does not know', async () => {
  const fake = acme().put('orders', { '4803': 'moved to the archive', '4804': 'x'.repeat(300_000) })
  const { host } = await start({ fake, page: 'scope', params: { scope: 'orders' }, env: WIDE })
  const cells = (key: string) => (host.items('table') as Any[]).find((row) => row.key === key)?.cells
  expect(cells('4802')[0]).toBe('4802')
  expect(cells('4803')[0]).toBe('4803 · moved to the archive')
  expect(cells('4804')[0]).toBe('4804 · Over 300 KB: shown on its page')
  await host.select('table', '4803')
  expect(host.prop('panel-title', 'text')).toBe('4803')
})

it('a key deleted before it was read is no longer counted', async () => {
  const fake = new FakeState().put('orders', many(300, order))
  const { host } = await start({ fake, page: 'scope', params: { scope: 'orders' } })
  for (let i = 0; i < 4; i++) await fake.write('orders', `z${i}`, 1)
  for (let i = 0; i < 4; i++) await fake.write('orders', `z${i}`, undefined)
  // Deleting what is not there is told too.
  await fake.tell({ event_type: 'state:deleted', scope: 'orders', key: 'zz', old_value: null, new_value: null })
  await host.tick(1500)
  expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('The first 100 of 300 keys')
})

it('a page that is not live says so', async () => {
  for (const [page, line] of [
    ['key', 'orders'],
    ['scope', '30 keys, 6 fields in common'],
  ]) {
    const { host } = await open({ page })
    const subtitle = () => host.findAll({ type: 'Page' }).at(-1)?.props?.subtitle
    expect(subtitle()).toBe(line)
    await host.env({ online: false })
    expect(subtitle()).toBe(`${line} · offline`)
    await host.env({ online: true })
    expect(subtitle()).toBe(line)
  }
})

it('a function the worker does not have is an older worker', async () => {
  const fake = acme()
  fake.overrides.scopes = () => {
    throw new HostError('function_not_found', 'state::scopes')
  }
  const { host } = await start({ fake })
  expect(words(host, 'failed')).toContain('This needs a newer state worker on the engine.')
})

it('an object goes by its name, in the table and in the list', async () => {
  const { host } = await start({ page: 'scope', params: { scope: 'orders' }, env: WIDE })
  const columns = host.prop('table', 'columns') as Any[]
  const at = columns.findIndex((column) => column.id === 'field:customer')
  expect(columns[at]).toMatchObject({ detail: 'name', summary: { kind: 'text', text: '30 different' } })
  const names = () => (host.items('table') as Any[]).map((row) => row.cells[at])
  // The greatest key first: 4829.
  expect(names()[0]).toBe('Customer 29')
  await host.sort('table', 'field:customer')
  await host.sort('table', 'field:customer')
  expect(names()[0]).toBe('Customer 9')
})

it('a wide window exports with a button', async () => {
  const { host } = await start({ page: 'scope', params: { scope: 'orders' }, env: WIDE })
  await host.press('export')
  expect(host.toasts.at(-1)?.text).toMatch(/^Saved to /)
})

it('a new key does not take the place of a stored null', async () => {
  const fake = new FakeState().put('s', { reserved: null })
  const { host } = await start({ fake, page: 'new', params: { scope: 's' } })
  await host.type('new-key', 'reserved')
  await host.type('new-value', 'mine')
  await host.press('create')
  expect(host.prop('problem', 'detail')).toBe('s already has a key reserved.')
  expect(fake.get('s', 'reserved')).toBeNull()
})

it('a widget keeps its key when another one is unpinned, and no pin gets a number used before', async () => {
  const ui = { actionMenu: menu('Unpin') }
  const { host } = await start({ storage: pins(['counters', 'signups-today'], ['feature-flags', 'maintenance']), ui })
  const inst = await host.mountWidget('pin', { pin: 2 }, { size: 'S', w: 170, h: 170 })
  await host.tick(500)
  expect(host.prop('widget-key', 'text')).toBe('maintenance')
  await host.press('pins-edit')
  await host.itemPress('pins', host.keys('pins')[0])
  expect(host.prop('widget-key', 'text')).toBe('maintenance')
  // The last one goes too, and the next one is another.
  await host.itemPress('pins', host.keys('pins')[0])
  expect(words(host, 'hint')).toEqual([
    "Key 2 was removed from the pinned keys. Choose another one in the widget's settings.",
  ])
  await host.unmountWidget(inst)
  expect(host.storage.get('pins')).toEqual({ pins: [], last: 2 })
})

describe('changes made together are heard in any order', () => {
  /** Writes each value (undefined: deletes), and tells them in the order given. */
  const burst = async (fake: FakeState, scope: string, key: string, values: (Json | undefined)[], as: number[]) => {
    const events = values.map((value) => fake.change(scope, key, value, 'shop::worker'))
    for (const i of as) await fake.tell(events[i])
  }
  const ORDERS = [
    [2, 1, 0],
    [2, 0, 1],
    [1, 2, 0],
    [0, 2, 1],
  ]

  it('a key, and a figure of the board, end as the store', async () => {
    for (const as of ORDERS) {
      const { host, fake } = await open()
      const now = { ...stored(fake), status: 'cancelled' }
      await burst(fake, 'orders', '4801', [{ a: 1 }, undefined, now], as)
      await host.tick(1000)
      expect(value(host)).toEqual(now)

      const board = await start({ storage: pins(['counters', 'signups-today']) })
      await burst(board.fake, 'counters', 'signups-today', [129, 130, 131], as)
      await board.host.tick(1000)
      expect(board.host.prop('pin-figure', 'text')).toBe('131')
    }
  })

  it('a switch turned off and on by others in an instant stays as it is', async () => {
    const { host, fake } = await start({ storage: pins(['feature-flags', 'checkout-v2']) })
    const on = fake.get('feature-flags', 'checkout-v2') as Any
    await burst(fake, 'feature-flags', 'checkout-v2', [{ ...on, enabled: false }, on], [1, 0])
    await host.tick(1000)
    expect(host.prop('pin-switch', 'checked')).toBe(true)
  })

  it('a list and its count end as the store', async () => {
    for (const as of ORDERS) {
      const { host, fake } = await start({
        fake: new FakeState().put('runs', many(900, order)),
        page: 'scope',
        params: { scope: 'runs' },
      })
      const row = (key: string) => (host.items('table') as Any[]).find((item) => item.key === key)?.cells[0]
      // The page has the greatest keys.
      await burst(fake, 'runs', 'k10896', ['a', undefined, 'b'], as)
      await burst(fake, 'runs', 'k10897', [undefined, 'a', undefined], as)
      // One not read yet.
      await burst(fake, 'runs', 'k10003', [undefined, 'a', undefined], as)
      await host.tick(2000)
      expect([row('k10896'), row('k10897')]).toEqual(['k10896 · b', undefined])
      expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('The first 99 of 898 keys')
    }
  })

  it('a steady stream asks the store for nothing', async () => {
    const { host, fake } = await start({ page: 'scope', params: { scope: 'orders' } })
    const before = fake.calls('entries').length
    for (let i = 0; i < 20; i++) {
      await fake.write('orders', `48${10 + (i % 5)}`, { n: i })
      await host.tick(100)
    }
    expect(fake.calls('entries')).toHaveLength(before)
  })
})

describe('besides', () => {
  it('a choice called like a method of objects has a colour of its own', async () => {
    const fake = new FakeState().put(
      'ast',
      many(12, (i) => ({ kind: ['method', 'constructor'][i % 2], line: i * 3 })),
    )
    const { host } = await start({ fake, page: 'scope', params: { scope: 'ast' }, env: WIDE })
    const [, kind] = host.prop('table', 'columns') as Any[]
    expect(kind.options.map((option: Any) => typeof option.hue)).toEqual(['string', 'string'])
  })

  it('a text is not cut in the middle of an emoji', async () => {
    const fake = new FakeState().put('notes', { n: `${'b'.repeat(118)}😀😀😀` })
    const { host } = await start({ fake, page: 'scope', params: { scope: 'notes' } })
    expect((host.items('keys') as Any[])[0].preview).toBe(`${'b'.repeat(118)}…`)
  })
})
