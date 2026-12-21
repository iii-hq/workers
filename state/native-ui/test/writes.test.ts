/** One key's writes go one after the other, and what was asked before a newer answer never comes back over it. */

import { describe, expect, it } from 'vitest'
import { exportRows } from '../src/export'
import { FakeState, type Json, start, WIDE, words } from './fake'

type Any = Record<string, any>
type Host = Awaited<ReturnType<typeof start>>['host']
const open = (options: Parameters<typeof start>[0] = {}) =>
  start({ page: 'key', params: { scope: 'orders', key: '4801' }, ...options })
const value = (host: Host) => (host.findAll('value').at(-1)?.props?.value as [Json])[0] as Any
/** Answers the menu with the action of that name. */
const menu = (label: string) => ({
  actionMenu: (args: Json) => (args as Any).actions.findIndex((a: Any) => a.label === label),
})

describe('a key deleted', () => {
  it('while a save of it is on its way stays deleted', async () => {
    const { host, fake } = await open({ ui: { ...menu('Delete'), confirm: () => true } })
    fake.hold('update')
    await host.edit('value', ['status'], 'shipped')
    await host.press('save')
    await host.press('more')
    expect(host.dialogs).toHaveLength(1)
    // Not before the save is over.
    expect(fake.calls('delete')).toHaveLength(0)
    await fake.release('update')
    await host.tick(500)
    expect(fake.calls('delete')).toHaveLength(1)
    expect(fake.get('orders', '4801')).toBeUndefined()
  })

  it('is not made again by a save pressed before it was gone', async () => {
    const { host, fake } = await open({ ui: { ...menu('Delete'), confirm: () => true } })
    fake.hold('delete')
    await host.edit('value', ['status'], 'shipped')
    await host.press('more')
    await host.press('save')
    await fake.release('delete')
    await host.tick(500)
    expect(fake.calls('update')).toHaveLength(0)
    expect(fake.get('orders', '4801')).toBeUndefined()
  })
})

describe('a key written again after somebody deleted it', () => {
  it('is busy until it is written, and leaves what was typed since alone', async () => {
    const { host, fake } = await start()
    const orders = (host.items('scopes') as Any[]).find((row) => row.title === 'orders')
    await host.itemPress('scopes', orders?.key)
    await host.select('table', '4801')
    await host.edit('value', ['status'], 'shipped')
    await fake.write('orders', '4801', undefined)
    fake.hold('compare-and-set')
    await host.press('restore')
    expect(host.findAll('save').at(-1)?.props?.loading).toBe(true)
    // The page is left while it is written, and opened again.
    const leave = async () => {
      await host.back()
      await host.back()
      await host.tick(500)
    }
    await leave()
    await host.press(host.findAll({ type: 'Card' })[0].id)
    expect(host.deck.at(-1)).toMatchObject({ name: 'key', params: { key: '4801' } })
    await host.edit('value', ['status'], 'cancelled')
    await fake.release('compare-and-set')
    await host.tick(1000)
    expect(fake.get('orders', '4801')).toMatchObject({ status: 'shipped' })
    expect(value(host).status).toBe('cancelled')
    while (host.deck.length > 1) await host.back()
    await host.tick(500)
    expect(words(host, 'unsaved')).toEqual(['Changes to 4801 are not saved'])
  })
})

describe('a new key', () => {
  it('does not replace a null somebody wrote at the same moment', async () => {
    const { host, fake } = await start({ page: 'new', params: { scope: 'counters' } })
    await host.type('new-key', 'logins')
    await host.type('new-value', 'mine')
    fake.hold('compare-and-set')
    await host.press('create')
    await fake.write('counters', 'logins', null)
    await fake.release('compare-and-set')
    expect(fake.get('counters', 'logins')).toBeNull()
    expect(host.prop('problem', 'detail')).toBe('counters already has a key logins.')
  })

  it('opens the one that was written, whatever was typed since', async () => {
    const { host, fake } = await start({ page: 'new', params: { scope: 'counters' } })
    await host.type('new-key', 'a')
    fake.hold('compare-and-set')
    await host.press('create')
    await host.type('new-key', 'b')
    await fake.release('compare-and-set')
    expect(fake.get('counters', 'a')).toBe('')
    expect(host.deck.at(-1)).toMatchObject({ name: 'key', params: { scope: 'counters', key: 'a' } })
  })
})

it('an answer about one key does not come back over a list read whole since', async () => {
  const fake = new FakeState().put('s', { a: 'A', b: 1 })
  const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
  // Asked of `a` by its name, the store answers as it is now, a long time later.
  let answer = () => {}
  fake.overrides.entries = (p) => {
    const now = fake.own('entries', p)
    if (!p.keys) return now
    return new Promise((resolve) => {
      answer = () => resolve(now)
    })
  }
  const [there, back] = ['B', 'A'].map((next) => fake.change('s', 'a', next, null))
  await fake.tell(back)
  await fake.tell(there)
  await host.tick(1000)
  expect(fake.reads('a')).toHaveLength(1)
  // Changed while nothing was heard, and read with the rest.
  await host.env({ online: false })
  fake.change('s', 'a', 'C', null)
  await host.env({ online: true })
  await host.tick(1000)
  const shown = () => (host.items('keys') as Any[]).find((row) => row.key === 'a')?.preview
  expect(shown()).toBe('C')
  delete fake.overrides.entries
  answer()
  await host.settle()
  await host.tick(500)
  expect(shown()).toBe('C')
  // The slow answer cost the store a rest; then `a` is asked for again.
  await host.tick(30_000)
  expect([shown(), host.prop({ type: 'Page' }, 'subtitle')]).toEqual(['C', '2 keys'])
})

it('a null deleted past the keys read is counted, and deleting nothing counts nothing', async () => {
  const keys = Object.fromEntries(Array.from({ length: 100 }, (_, i) => [`k${100 + i}`, i]))
  const fake = new FakeState().put('s', { ...keys, a: null, b: 1 })
  const { host } = await start({ fake, page: 'scope', params: { scope: 's' }, env: WIDE })
  const total = () => host.prop({ type: 'Page' }, 'subtitle')
  expect(total()).toBe('102 keys')
  await fake.write('s', 'nope', undefined)
  await host.tick(3000)
  expect(total()).toBe('102 keys')
  await fake.write('s', 'a', undefined)
  await host.tick(3000)
  expect(total()).toBe('101 keys')
})

describe('an export', () => {
  const pause = async () => {}
  const rows = (n: number, text: string) => Array.from({ length: n }, (_, i) => ({ key: `k${i}`, value: text }))
  it('is refused by what the host would be sent, not by its letters', async () => {
    // Three bytes a letter: 2.4 million of them are 9.6 MB in base64.
    expect(await exportRows(rows(1200, '界'.repeat(2000)), pause)).toBeNull()
    const fits = await exportRows(rows(1000, '界'.repeat(2000)), pause)
    expect(fits?.data.length).toBeGreaterThan(8_000_000)
    expect(fits?.data.length).toBeLessThan(8 * 1024 * 1024 - 1024)
    // The end of the file counts too.
    expect(await exportRows(rows(1, 'x'.repeat(6_291_456)), pause)).toBeNull()
  })
})
