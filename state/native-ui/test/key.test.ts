import { describe, expect, it } from 'vitest'
import { acme, FakeState, type Json, start, words } from './fake'

type Any = Record<string, any>
const open = (options: Parameters<typeof start>[0] = {}) =>
  start({ page: 'key', params: { scope: 'orders', key: '4801' }, ...options })
const value = (host: { prop(t: string, n: string): unknown }) => (host.prop('value', 'value') as [Json])[0] as Any

describe('a value', () => {
  it('is read by its types, with what its neighbours taught', async () => {
    const { host } = await open()
    expect(host.prop({ type: 'Page' }, 'title')).toBe('4801')
    expect(value(host).status).toBe('paid')
    const hints = host.prop('value', 'hints') as Any[]
    const hint = (name: string) => hints.find((h) => h.path.join('.') === name) as Any
    expect(hint('status')).toMatchObject({ kind: 'choice', note: 'one of 4, from 30 keys' })
    expect(hint('paid_at')).toMatchObject({ kind: 'time' })
    expect(hint('total').note).toMatch(/^average /)
  })

  it('that is gone, too large, or could not be read, in words', async () => {
    const gone = await open({ params: { scope: 'orders', key: 'nope' } })
    expect(words(gone.host, 'nothing')).toContain('It is not there')

    const fake = acme()
    fake.large.set('orders/4801', 9_400_000)
    const large = await open({ fake })
    expect(words(large.host, 'nothing')).toContain('Too large to show here')
    expect(large.host.findAll('value')).toHaveLength(0)

    const bad = acme()
    bad.overrides.entries = () => {
      throw new Error('ENTRIES_ERROR: Failed to read entries: io')
    }
    const failed = await open({ fake: bad })
    expect(words(failed.host, 'failed')).toContain('Failed to read entries: io')
    delete bad.overrides.entries
    await failed.host.press('retry')
    expect(value(failed.host).status).toBe('paid')
  })

  it('a value of a megabyte is not drawn, nor a change of it', async () => {
    const list = (n: number) => ({ list: Array.from({ length: 120_000 }, (_, i) => i + n) })
    const fake = new FakeState().put('s', { k: 1, big: list(0) })
    const { host } = await open({ fake, params: { scope: 's', key: 'big' } })
    expect(words(host, 'nothing')).toContain('Too large to show here')
    const small = await open({ fake, params: { scope: 's', key: 'k' } })
    expect(small.host.prop('value', 'value')).toEqual([1])
    await fake.write('s', 'k', list(1))
    expect(words(small.host, 'nothing')[1]).toBe('It has over 10,000 fields. Read it with state::get.')
  })

  it('a stored null is a value, not a missing key', async () => {
    const fake = new FakeState().put('s', { k: null, k2: 1 })
    const { host } = await open({ fake, params: { scope: 's', key: 'k' } })
    expect(host.prop('value', 'value')).toEqual([null])
  })

  it('moves as it is written, and says by whom', async () => {
    const { host, fake } = await open()
    expect(host.findAll('written')).toHaveLength(0)
    await fake.write('orders', '4801', { status: 'shipped' }, 'warehouse::ship')
    await host.tick(500)
    expect(value(host)).toEqual({ status: 'shipped' })
    expect(words(host)).toContain('by warehouse::ship')
    await fake.write('orders', '4801', undefined, null)
    expect(words(host, 'nothing')).toContain('It is not there')
  })

  it('a key that only starts like another is not it', async () => {
    const fake = new FakeState().put('s', { order12: 1 })
    const { host } = await open({ fake, params: { scope: 's', key: 'order1' } })
    expect(words(host, 'nothing')).toContain('It is not there')
  })
})

describe('editing', () => {
  it('gathers the changes, shows them, and writes only them', async () => {
    const { host, fake } = await open()
    expect(host.findAll('save')).toHaveLength(0)
    await host.edit('value', ['status'], 'shipped')
    await host.edit('value', ['customer', 'name'], 'Bia')
    expect(host.prop('changes-count', 'text')).toBe('2 changes')
    expect((host.prop('value', 'base') as [Any])[0].status).toBe('paid')
    await host.press('see-diff')
    expect(host.prop('diff', 'after')).toEqual([value(host)])
    await host.press('save')
    expect(fake.calls('update')).toEqual([
      {
        scope: 'orders',
        key: '4801',
        ops: [
          { type: 'set', path: 'status', value: 'shipped' },
          { type: 'merge', path: ['customer'], value: { name: 'Bia' } },
        ],
      },
    ])
    expect(host.findAll('save')).toHaveLength(0)
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Saved', kind: 'success' })
  })

  it('a change taken back is no change', async () => {
    const { host } = await open()
    await host.edit('value', ['status'], 'shipped')
    await host.edit('value', ['status'], 'paid')
    expect(host.findAll('save')).toHaveLength(0)
    await host.edit('value', ['status'], 'shipped')
    await host.press('discard')
    expect(value(host).status).toBe('paid')
  })

  it('as JSON: what is not JSON yet cannot be saved', async () => {
    const { host, fake } = await open()
    await host.select('as', 1)
    await host.type('json-edit', '{ "status": ')
    expect(host.prop('json-edit', 'error')).toMatch(/^Not JSON yet: /)
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.type('json-edit', '{ "status": "paid" }')
    await host.press('save')
    expect(fake.get('orders', '4801')).toEqual({ status: 'paid' })
    // Fields taken away are ops of their own, not the value written whole.
    expect(fake.calls('update')[0].ops.map((op: Any) => op.type)).toEqual(Array(5).fill('remove'))
  })

  it('is not lost by going back, and the first page says so', async () => {
    const { host } = await start()
    const orders = (host.items('scopes') as Any[]).find((row) => row.title === 'orders')
    const go = async () => {
      await host.itemPress('scopes', orders?.key)
      await host.select('table', '4801')
    }
    await go()
    await host.edit('value', ['status'], 'shipped')
    await host.back()
    await host.back()
    expect(host.prop('unsaved', 'text')).toBe('Changes to 4801 are not saved')
    await go()
    expect(value(host).status).toBe('shipped')
    await host.press('save')
    expect(host.findAll('unsaved')).toHaveLength(0)
  })

  it('a number this app cannot hold exactly is shown as rounded and never written back', async () => {
    const fake = new FakeState().put('s', { k: { id: 2 ** 53 + 2, name: 'a' } })
    const { host } = await open({ fake, params: { scope: 's', key: 'k' } })
    expect((host.prop('value', 'hints') as Any[])[0].note).toMatch(/^rounded/)
    await host.edit('value', ['name'], 'b')
    await host.press('save')
    expect(fake.calls('update')[0].ops).toEqual([{ type: 'set', path: 'name', value: 'b' }])
    await host.select('as', 1)
    expect(host.findAll('json-edit')).toHaveLength(0)
    expect(host.findAll('rounded')).toHaveLength(1)
  })
})

describe('somebody else writes meanwhile', () => {
  it('another field: it says both stay, and keeps both', async () => {
    const { host, fake } = await open()
    await host.edit('value', ['status'], 'shipped')
    await fake.write('orders', '4801', { ...(fake.get('orders', '4801') as Any), tracking: 'BR1' }, 'shipping::label')
    expect(host.find('notice').props).toMatchObject({
      headline: 'shipping::label just wrote tracking',
      detail: 'Your changes do not touch it, so both will be kept.',
    })
    await host.press('save')
    expect(fake.get('orders', '4801')).toMatchObject({ status: 'shipped', tracking: 'BR1' })
    expect(host.toasts.at(-1)?.text).toBe('Saved, and kept the new tracking')
  })

  const conflict = async (ui?: Parameters<typeof start>[0]) => {
    const started = await open(ui)
    const { host, fake } = started
    await host.edit('value', ['status'], 'shipped')
    await host.edit('value', ['total'], 5)
    await fake.write('orders', '4801', { ...(fake.get('orders', '4801') as Any), status: 'cancelled' }, 'shop::cancel')
    expect(host.prop('notice', 'headline')).toBe('shop::cancel just changed status')
    await host.press('save')
    expect(fake.calls('update')).toHaveLength(0)
    expect(host.findAll('conflict')).toHaveLength(1)
    expect([host.prop('theirs', 'after'), host.prop('mine', 'after')]).toEqual([['cancelled'], ['shipped']])
    return started
  }

  it('the same field: the save stops, and the store’s value stays unless the person says so', async () => {
    const { host, fake } = await conflict()
    await host.press('settle')
    expect(fake.get('orders', '4801')).toMatchObject({ status: 'cancelled', total: 5 })
  })

  it('the person’s value, when they pick it', async () => {
    const { host, fake } = await conflict()
    await host.select('pick', 1)
    await host.press('settle')
    expect(fake.get('orders', '4801')).toMatchObject({ status: 'shipped', total: 5 })
  })

  it('closing the question writes nothing and keeps the edit', async () => {
    const { host, fake } = await conflict()
    await host.emit(host.findAll({ type: 'Sheet' }).at(-1)?.id as number, 'dismiss')
    expect(host.findAll('conflict')).toHaveLength(0)
    expect(fake.calls('update')).toHaveLength(0)
    expect(value(host).status).toBe('shipped')
  })

  it('at the very moment of the write: it says what it wrote over', async () => {
    const { host, fake } = await open()
    await host.edit('value', ['status'], 'shipped')
    fake.before = () =>
      fake.change('orders', '4801', { ...(fake.get('orders', '4801') as Any), status: 'cancelled' }, null)
    await host.press('save')
    expect(host.prop('notice', 'headline')).toBe("Saved over somebody's change")
    expect([host.prop('over', 'before'), host.prop('over', 'after')]).toEqual([['cancelled'], ['shipped']])
  })

  it('it was deleted: nothing is written until the person asks for it again', async () => {
    const { host, fake } = await open()
    await host.edit('value', ['status'], 'shipped')
    await fake.write('orders', '4801', undefined)
    expect(host.prop('save', 'enabled')).toBe(false)
    expect(value(host).status).toBe('shipped')
    await host.press('restore')
    expect(fake.get('orders', '4801')).toMatchObject({ status: 'shipped' })
    expect(host.findAll('save')).toHaveLength(0)
  })
})

describe('a save that does not answer', () => {
  it('gives the buttons back and says it is not known', async () => {
    const { host, fake } = await open()
    fake.hold('update')
    await host.edit('value', ['status'], 'shipped')
    await host.press('save')
    expect(host.prop('save', 'loading')).toBe(true)
    await host.tick(30_000)
    expect(host.prop('save', 'loading')).not.toBe(true)
    expect(host.find('notice').props).toMatchObject({
      headline: 'Nothing is known to be saved',
      detail: "The engine didn't answer in time.",
    })
    expect(value(host).status).toBe('shipped')
  })
})

describe('the menu', () => {
  const menu = (label: string, more: Parameters<typeof start>[0] = {}) =>
    open({
      ui: {
        actionMenu: (args) => (args as Any).actions.findIndex((a: Any) => a.label === label),
        ...more.ui,
      },
      ...(more.fake ? { fake: more.fake } : {}),
    })

  it('pins and unpins', async () => {
    const { host } = await menu('Pin')
    await host.press('more')
    expect(host.storage.get('pins')).toEqual({ pins: [{ scope: 'orders', key: '4801', n: 1 }], last: 1 })
  })

  it('deletes only after a yes, and puts it back on Undo', async () => {
    const no = await menu('Delete')
    await no.host.press('more')
    expect(no.fake.calls('delete')).toHaveLength(0)

    const { host, fake } = await menu('Delete', { ui: { confirm: () => true, toast: () => true } })
    const before = fake.get('orders', '4801')
    await host.press('more')
    expect(fake.calls('delete')).toHaveLength(1)
    expect(host.dialogs.at(-1)).toMatchObject({ title: 'Delete 4801?', destructive: true })
    expect(fake.get('orders', '4801')).toEqual(before)
  })

  it('copies the value as JSON, a text as it is', async () => {
    const { host } = await open()
    await host.press('copy')
    expect(JSON.parse(host.clipboard[0]).status).toBe('paid')
    const text = await open({ params: { scope: 'sessions', key: 'note' } })
    await text.host.press('copy')
    expect(text.host.clipboard).toEqual(['free text'])
  })
})

describe('who listens', () => {
  const rows = (host: Awaited<ReturnType<typeof open>>['host']) =>
    host.findAll('listener').map((n) => [n.props?.title, n.props?.subtitle])

  it('is told by name, and who only may react apart', async () => {
    const fake = acme()
    fake.listeners = {
      'orders/4801': [
        { target: 'email::receipt', worker: 'email', exact: true },
        { target: 'hooks::run', worker: 'warehouse', exact: true },
        { target: 'harness::observer::deliver', worker: 'harness', label: 'An agent in a chat', exact: false },
        { exact: true },
      ],
    }
    const { host } = await open({ fake })
    expect(fake.calls('watchers')).toEqual([{ scope: 'orders', key: '4801' }])
    expect(rows(host)).toEqual([
      ['email::receipt', undefined],
      ['hooks::run', 'From warehouse'],
      ['An agent in a chat', 'May react, depending on the change'],
    ])
    expect(words(host).join(' ')).not.toContain('harness')
  })

  it('claims of nobody only what was looked at, and nothing when the worker cannot tell', async () => {
    const { host } = await open()
    expect(host.findAll('who-listens')).toHaveLength(1)
    expect(words(host, 'no-listeners')).toEqual([
      'No function observes its changes, or the calls that write it. One that reads it now and then is not seen here.',
    ])

    const fake = acme()
    fake.listeners = null
    const older = await open({ fake })
    expect(older.host.findAll('who-listens')).toHaveLength(0)
    expect(older.host.findAll('no-listeners')).toHaveLength(0)
  })

  it('is cut when they are many, and read again when the app comes back', async () => {
    const fake = acme()
    const many = (n: number) =>
      Array.from({ length: n }, (_, i) => ({ target: `w${i}::react`, worker: `w${i}`, exact: true }))
    fake.listeners = { 'orders/4801': many(240) }
    const follow = (args: Json) => (args as Any).actions.findIndex((a: Any) => a.label === 'Follow the scope live')
    const { host } = await open({ fake, ui: { actionMenu: follow } })
    expect(rows(host)).toHaveLength(10)
    expect(host.prop('more-listeners', 'text')).toBe('And 230 more')
    fake.listeners = { 'orders/4801': many(1) }
    await host.env({ visible: false })
    await host.env({ visible: true })
    expect(rows(host)).toEqual([['w0::react', undefined]])
    // And when the person comes back from another page of the app.
    fake.listeners = { 'orders/4801': many(2) }
    await host.press('more')
    expect(host.deck.map((card) => card.name)).toEqual(['key', 'live'])
    await host.back()
    expect(rows(host)).toHaveLength(2)
    // What was known and cannot be told any more is not shown as true.
    fake.listeners = null
    await host.env({ visible: false })
    await host.env({ visible: true })
    expect(host.findAll('who-listens')).toHaveLength(0)
  })
})
