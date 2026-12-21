/** Catalogue 5 (time and data) in the SDK and the test host; its flows on the wire are in conformance. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createTestHost, VmFailure } from '../src/testing/index.mjs'
import type { JsonValue } from '../src/types'
import { valueAt, withValueAt } from '../src/value'
import { fixture, mounted, opsSince, pkg } from './helpers'

const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
const OP = { set: 2, listSplice: 8 }
const step = (h: Awaited<ReturnType<typeof mounted>>, name: string) => h.emitObserved('demo::on-step', name)
const log = (h: Awaited<ReturnType<typeof mounted>>) => h.prop('log', 'text') ?? ''

describe('the version an app declares', () => {
  it('names what catalogue 5 added: types, props, slots and events', async () => {
    const h = await mounted('undeclared5')
    const warned = h.logs.filter((l) => l.level === 'warn').map((l) => l.message.split(' is catalogue 5')[0])
    expect(warned.sort()).toEqual(
      ['Countdown', 'ListRow.time', 'Divider.now', 'Stat.control', 'Chart.live', 'Meter.onSelect']
        .map((name) => `native-ui: ${name}`)
        .sort(),
    )
  })

  it('keeps an app of catalogue 5 off a host of catalogue 4', async () => {
    const bundle = await fixture('time-data')
    const failure = createTestHost({ bundle, catalog: 4 })
    await expect(failure).rejects.toThrow(VmFailure)
    await expect(failure).rejects.toThrow(/needs catalog 5; this host renders 4/)
  })
})

describe('what the catalogue says', () => {
  const added = catalog.types.filter((t: { doc?: string }) => t.doc?.startsWith('Catalogue 5'))

  it('documents every new type, and every prop but the plain ones', () => {
    expect(added.map((t: { name: string }) => t.name).sort()).toEqual(
      [
        'Countdown',
        'DataGrid',
        'Dial',
        'Diff',
        'Flow',
        'HeatGrid',
        'Sentence',
        'Slider',
        'TimePicker',
        'Timeline',
        'Treemap',
        'ValueView',
      ].sort(),
    )
    const plain = added.flatMap((t: { name: string; props: { name: string; doc?: string }[] }) =>
      t.props.filter((p) => !p.doc).map((p) => `${t.name}.${p.name}`),
    )
    expect(plain).toEqual(['Slider.min', 'TimePicker.kind', 'TimePicker.enabled'])
  })

  it('names only limits, enums and rules that exist', () => {
    const text = JSON.stringify(catalog)
    for (const [, name] of text.matchAll(/limits\.(\w+)/g)) expect(catalog.limits, name).toHaveProperty(name)
    for (const [, name] of text.matchAll(/enums\.(\w+)/g)) expect(catalog.enums, name).toHaveProperty(name)
    for (const [, name] of text.matchAll(/timeAndData\.(\w+)/g)) expect(catalog.timeAndData, name).toHaveProperty(name)
  })

  it('keeps every event in the 32 bits of the mask', () => {
    for (const e of catalog.events) expect(e.tag, e.name).toBeLessThan(31)
  })
})

describe('Slider and Dial', () => {
  it('send change while they move and commit once, at the end', async () => {
    const h = await mounted('time-data')
    await h.slide('both', [20, 30])
    await h.slide('dial', [605, 610])
    expect(log(h)).toBe('change 20, change 30, commit 30, dial 605, dial 610')
  })

  it('go back to the value the app kept, when the finger lifts', async () => {
    const h = await mounted('time-data')
    await h.slide('change-only', 40)
    expect(h.prop('change-only', 'value')).toBe(10)
    expect(h.prop('change-only', 'events')).toEqual(['change', 'commit'])
    await h.slide('dial', 615)
    expect(h.prop('dial', 'value')).toBe(600)
  })

  it('subscribe to nothing when the app does not listen', async () => {
    const h = await mounted('time-data')
    expect(h.prop('level', 'events')).toBeUndefined()
    await expect(h.slide('level', 20)).rejects.toThrow(/neither change nor commit/)
  })

  it('stop only where the host would', async () => {
    const h = await mounted('time-data')
    await expect(h.slide('both', 101)).rejects.toThrow(/can't stop at 101/)
    await expect(h.slide('dial', 612)).rejects.toThrow(/can't stop at 612/)
  })
})

describe('TimePicker', () => {
  it('sends the wall clock as text and goes back when the app keeps its value', async () => {
    const h = await mounted('time-data')
    await h.pick('picker', '09:30')
    expect(log(h)).toBe('09:30')
    expect(h.prop('picker', 'value')).toBe('09:00')
    await expect(h.pick('picker', '09:45')).rejects.toThrow(/off the step/)
    await expect(h.pick('picker', '07:30')).rejects.toThrow(/out of 08:00..18:00/)
    await expect(h.pick('picker', '9:30')).rejects.toThrow(/is not a time/)
  })
})

describe('a value in its box', () => {
  it('tells not set from the JSON null, and data from a binding', async () => {
    const h = await mounted('time-data')
    expect(h.prop('value', 'value')).toBeUndefined()
    await step(h, 'value-null')
    expect(h.prop('value', 'value')).toEqual([null])
    await step(h, 'value-object')
    expect(h.prop('value', 'value')).toEqual([{ $item: 'x', list: [1, [2]] }])
    const from = h.messages.length
    await step(h, 'value-unset')
    expect(opsSince(h, from)).toEqual([[OP.set, h.find('value').id, 16, null]])
  })

  it('follows a store changed in place', async () => {
    const h = await mounted('time-data')
    await step(h, 'store')
    expect(h.prop('store', 'after')).toEqual([{ status: 'paid', customer: { name: 'Bia' } }])
  })

  it('says when a template reads inside a field that goes whole', async () => {
    const h = await mounted('time-data')
    await h.mount('conflict')
    expect(h.items('list')).toEqual([{ id: 'a', value: [{ status: 'x' }] }])
    expect(h.logs.filter((l) => l.level === 'warn').map((l) => l.message)).toEqual([
      "native-ui: List: the item field value goes to a ValueView or a Diff whole, so value.status can't be read by another prop: give that one a field of its own",
    ])
  })
})

describe('DataGrid', () => {
  it('projects the rows into scalar cells, in the order of the columns', async () => {
    const h = await mounted('time-data')
    const x = `${'x'.repeat(catalog.limits.maxGridCellChars)}…`
    expect(h.items('grid')).toEqual([
      { key: 'r1', cells: [1, 2, 'x', '{ deep }', 10, null] },
      { key: 'r2', cells: [2, 4, 'xx', '{ deep }', 20, null] },
      { key: 'r301', cells: [301, 602, x, '{ deep }', 3010, null] },
    ])
    expect(h.prop('grid', 'columns')).not.toContainEqual(expect.objectContaining({ value: expect.anything() }))
  })

  it('goes over one row when one row changes', async () => {
    const h = await mounted('time-data')
    const from = h.messages.length
    await step(h, 'row')
    expect(opsSince(h, from)).toEqual([
      [OP.listSplice, h.find('grid').id, 1, 1, [{ key: 'r2', cells: [3, 6, 'xx', '{ deep }', 20, null] }]],
    ])
    await step(h, 'projected')
    expect(log(h)).toBe('projected 1')
  })

  it('sends only the rows a new accessor changes, and no columns', async () => {
    const h = await mounted('time-data')
    const from = h.messages.length
    await step(h, 'four')
    expect(opsSince(h, from).map((o) => [o[0], o[2], o[3], (o[4] as { key: string }[]).map((r) => r.key)])).toEqual([
      [OP.listSplice, 0, 1, ['r1']],
      [OP.listSplice, 2, 1, ['r301']],
    ])
  })

  it('has no header to sort by in a compact window', async () => {
    const h = await mounted('time-data')
    await expect(h.sort('grid', 'n')).rejects.toThrow(/no header in a compact window/)
    await h.env({ windowClass: 'wide' })
    await expect(h.sort('grid', 'none')).rejects.toThrow(/has no column "none"/)
    await expect(h.sort('grid', 'n')).rejects.toThrow(/not subscribed to sort/)
  })
})

describe('Countdown', () => {
  it('ends once per until, by the host clock', async () => {
    const h = await mounted('time-data')
    await h.tick(4999)
    expect(log(h)).toBe('')
    await h.tick(1)
    await h.tick(60_000)
    expect(log(h)).toBe('end')
  })

  it('ends again for another until, unless that one is past already', async () => {
    const h = await mounted('time-data')
    await h.tick(6000)
    await step(h, 'until')
    await h.tick(14_000)
    expect(log(h)).toBe('end, end')
    const late = await mounted('time-data', { now: 5000 })
    await late.tick(1000)
    expect(log(late)).toBe('')
    await step(late, 'no-until')
    await late.tick(60_000)
    expect(log(late)).toBe('')
  })

  it('waits for the app to be in front', async () => {
    const h = await mounted('time-data')
    await h.env({ visible: false })
    await h.tick(10_000)
    expect(log(h)).toBe('')
    await h.env({ visible: true })
    expect(log(h)).toBe('end')
  })
})

describe('env.timeZone', () => {
  it('reaches a host of catalogue 5, and an older one is not sent the key', async () => {
    const bundle = await fixture('widgets')
    const now = await createTestHost({ bundle, env: { timeZone: 'America/Sao_Paulo' } })
    expect(now.initInfo()).toMatchObject({ env: { timeZone: 'America/Sao_Paulo' } })
    const older = await createTestHost({ bundle, catalog: 4, env: { timeZone: 'America/Sao_Paulo' } })
    expect((older.initInfo() as { env: object }).env).not.toHaveProperty('timeZone')
  })
})

describe('env.width and env.height', () => {
  it('reach a host of catalogue 5, and an older one is not sent the keys', async () => {
    const bundle = await fixture('widgets')
    const now = await createTestHost({ bundle, env: { width: 981, height: 818 } })
    expect(now.initInfo()).toMatchObject({ env: { width: 981, height: 818 } })
    const older = await createTestHost({ bundle, catalog: 4, env: { width: 981 } })
    const env = (older.initInfo() as { env: object }).env
    expect(env).not.toHaveProperty('width')
    expect(env).not.toHaveProperty('height')
  })
})

describe('valueAt and withValueAt', () => {
  const order: JsonValue = { status: 'paid', 'tax.rate': 0.17, items: [{ qty: 1 }, { qty: 2 }], note: null }

  it('reads a place, null and all', () => {
    expect(valueAt(order, [])).toBe(order)
    expect(valueAt(order, ['items', 1, 'qty'])).toBe(2)
    expect(valueAt(order, ['tax.rate'])).toBe(0.17)
    expect(valueAt(order, ['note'])).toBeNull()
    for (const path of [['nope'], ['items', 2], ['items', -1], ['items', '1'], ['status', 'length'], ['toString']]) {
      expect(valueAt(order, path), JSON.stringify(path)).toBeUndefined()
    }
  })

  it('writes a place in a copy, keeping the rest and the order of the keys', () => {
    const next = withValueAt(order, ['items', 0, 'qty'], 5) as { items: JsonValue[] }
    expect(JSON.stringify(next)).toBe('{"status":"paid","tax.rate":0.17,"items":[{"qty":5},{"qty":2}],"note":null}')
    expect(next.items[1]).toBe((order as { items: JsonValue[] }).items[1])
    expect(valueAt(order, ['items', 0, 'qty'])).toBe(1)
    expect(withValueAt(order, [], 'all')).toBe('all')
  })

  it('adds a key or the next item, and leaves a path to nowhere alone', () => {
    expect(withValueAt({ a: 1 }, ['b'], 2)).toEqual({ a: 1, b: 2 })
    expect(withValueAt([1], [1], 2)).toEqual([1, 2])
    expect(JSON.stringify(withValueAt({}, ['__proto__'], 1))).toBe('{"__proto__":1}')
    for (const path of [
      ['b', 'c'],
      ['items', 5],
      ['items', 'x'],
      ['status', 'x'],
      ['items', 2, 'qty'],
    ]) {
      expect(withValueAt(order, path, 1), JSON.stringify(path)).toBe(order)
    }
    expect(withValueAt(order, ['status'], 'paid')).toBe(order)
  })
})
