import { describe, expect, it } from 'vitest'
import type { Json } from '../src/json'
import { Neighbours } from '../src/kinds'
import {
  comparison,
  type Entry,
  finds,
  passes,
  preview,
  sameFilter,
  shapeOf,
  sortRows,
  tableLine,
  tableOf,
} from '../src/shape'

const entries = (values: Json[]): Entry[] => values.map((value, i) => ({ key: `k${i}`, value }))
const table = (rows: Entry[], filter: Parameters<typeof tableOf>[3] = null) => {
  const n = new Neighbours()
  for (const r of rows) if (r.omitted === undefined) n.add(r.value, r.key)
  return { ...tableOf(rows, shapeOf(rows), n, filter, true), n }
}
const column = (rows: Entry[], field: string) => table(rows).columns.find((c) => c.field === field)

describe('a table or a list', () => {
  it('a table when four in five are objects that share their fields', () => {
    const order = { status: 'paid', total: 1, at: 2 }
    expect(shapeOf(entries([order, order, order, order, 7])).table).toBe(true)
    expect(shapeOf(entries([order, order, order, 'x', 7])).table).toBe(false)
    expect(
      shapeOf(
        entries([
          { a: 1, b: 1 },
          { c: 1, d: 1 },
          { e: 1, f: 1 },
        ]),
      ).table,
    ).toBe(false)
  })

  it('a field some lack keeps it a table; one value alone is not one', () => {
    expect(
      shapeOf(
        entries([
          { a: 1, b: 2, c: 3 },
          { a: 1, b: 2 },
          { a: 1, b: 2, d: 4 },
        ]),
      ).table,
    ).toBe(true)
    expect(shapeOf(entries([{ a: 1 }])).table).toBe(false)
    expect(shapeOf(entries([{}, {}])).table).toBe(false)
  })

  it('a value the worker left out says nothing either way', () => {
    const rows = entries([{ a: 1 }, { a: 1 }])
    expect(shapeOf([...rows, { key: 'z', value: null, omitted: 9e6 }]).table).toBe(true)
  })

  it('says how much of the scope it read', () => {
    const shape = shapeOf(
      entries([
        { a: 1, b: 1 },
        { a: 1, b: 1 },
      ]),
    )
    expect(tableLine(shape, 2, 2)).toBe('2 keys, 2 fields in common')
    expect(tableLine(shape, 2, 1204)).toBe('The first 2 of 1,204 keys')
  })
})

describe('what a column says', () => {
  it('a choice is split, and each part filters', () => {
    const rows = entries([{ s: 'paid' }, { s: 'paid' }, { s: 'paid' }, { s: 'lost' }, { s: 'lost' }])
    const c = column(rows, 's')
    expect(c?.grid).toMatchObject({ type: 'choice', summary: { kind: 'split', selected: null } })
    const summary = c?.grid.summary
    expect(summary?.kind === 'split' && summary.parts?.map((p) => [p.label, p.value])).toEqual([
      ['paid', 3],
      ['lost', 2],
    ])
    const filter = c?.bars[1].filter
    if (!filter) throw new Error('no filter')
    expect(rows.filter((r) => passes(r, filter)).map((r) => r.key)).toEqual(['k3', 'k4'])
    const again = table(rows, filter).columns.find((x) => x.field === 's')?.grid.summary
    expect(again?.kind === 'split' && again.selected).toBe(1)
  })

  it('numbers are bars that hold every one of them once', () => {
    const rows = entries(Array.from({ length: 50 }, (_, i) => ({ total: i * 3.7 })))
    const c = column(rows, 'total')
    expect(c?.bars).toHaveLength(10)
    const hits = c?.bars.map((b) => rows.filter((r) => passes(r, b.filter)).length) ?? []
    expect(hits.reduce((a, b) => a + b, 0)).toBe(50)
    expect(c?.bars.map((b) => b.part.value)).toEqual(hits)
    expect(c?.grid.decimals).toBe(1)
  })

  it('few whole numbers have a bar each; one alone has no bars', () => {
    expect(column(entries([{ n: 1 }, { n: 2 }, { n: 4 }]), 'n')?.bars.map((b) => [b.part.label, b.part.value])).toEqual(
      [
        ['1', 1],
        ['2', 1],
        ['3', 0],
        ['4', 1],
      ],
    )
    expect(column(entries([{ n: 5 }, { n: 5 }]), 'n')?.grid.summary).toEqual({ kind: 'text', text: 'all the same' })
  })

  it('a list counts its items, a time says its zone', () => {
    expect(column(entries([{ l: [1] }, { l: [1, 2] }]), 'l')?.bars.map((b) => b.part.value)).toEqual([1, 1])
    const at = Date.UTC(2026, 11, 1)
    const times = column(entries([{ at }, { at: at + 1e8 }]), 'at')
    expect(times?.grid.type).toBe('time')
    expect(times?.bars[0].part.label).toMatch(/^2026-12-01 00:00 to .* UTC$/)
  })

  it('yes and no, texts and mixed fields', () => {
    const c = (values: Json[]) => column(entries(values), 'x')?.grid.summary
    expect(c([{ x: true }, { x: false }, { x: false }, { x: false }])).toEqual({ kind: 'text', text: '25% yes' })
    expect(c([{ x: 'a' }, { x: 'b' }, { x: 'c' }])).toEqual({ kind: 'text', text: '3 different' })
    expect(c([{ x: 1 }, { x: 'b' }])).toBeUndefined()
    const one = [{ x: true }, ...Array.from({ length: 299 }, () => ({ x: false }))]
    expect(c(one)).toEqual({ kind: 'text', text: 'under 1% yes' })
  })

  it('never more than the grid takes, and says what it left out', () => {
    const wide = Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`f${i}`, i]))
    const t = table(entries([wide, wide]))
    expect(t.columns).toHaveLength(40)
    expect(t.hidden).toBe(21)
  })

  it('a field called key or __proto__ does not take the key column', () => {
    const value = JSON.parse('{"key":"mine","__proto__":1}')
    const t = table(entries([value, value]))
    expect(new Set(t.columns.map((c) => c.grid.id)).size).toBe(3)
    expect(t.columns.find((c) => c.field === 'key')?.grid.value?.({ key: 'k0', value })).toBe('mine')
  })
})

describe('order and search', () => {
  const rows = entries([{ n: 10 }, { n: null }, { n: 9 }, {}, { n: 100 }])
  it('compares numbers as numbers, with nothing last both ways', () => {
    expect(sortRows(rows, 'field:n', 'asc').map((r) => r.key)).toEqual(['k2', 'k0', 'k4', 'k1', 'k3'])
    expect(sortRows(rows, 'field:n', 'desc').map((r) => r.key)).toEqual(['k4', 'k0', 'k2', 'k1', 'k3'])
    expect(sortRows(rows, 'key', 'desc')[0].key).toBe('k4')
  })
  it('finds in the key and in the first texts, with any characters', () => {
    const entry = { key: 'Ord/1', value: { name: 'Ana (a+)+', n: 5 } }
    expect(finds(entry, 'ord/')).toBe(true)
    expect(finds(entry, '(A+)+')).toBe(true)
    expect(finds(entry, 'bruno')).toBe(false)
  })
  it('a filter is told apart from another', () => {
    expect(sameFilter({ field: 's', is: 'a', label: 'a' }, { field: 's', is: 'a', label: 'a' })).toBe(true)
    expect(sameFilter({ field: 's', is: 'a', label: 'a' }, null)).toBe(false)
  })
})

it('one line for a key', () => {
  const line = (value: Json, omitted?: number) => preview({ key: 'k', value, omitted })
  expect(line({ id: 1, status: 'paid', customer: { name: 'Ana' }, total: 189.9 })).toBe('1 · paid · 189.9')
  expect(line({ gift: true })).toBe('gift: yes')
  expect(line({ a: {}, b: [] })).toBe('{ a, b }')
  expect(line({})).toBe('Empty object')
  expect(line([1, 2])).toBe('2 items')
  expect(line('')).toBe('Empty text')
  expect(line(false)).toBe('no')
  expect(line(null)).toBe('null')
  expect(line(null, 9_400_000)).toBe('Too large to show (9.4 MB)')
})

it('compares a row with the rest', () => {
  const rows = entries([10, 10, 10, 10, 60].map((total) => ({ total })))
  const t = table(rows)
  expect(comparison(rows[4], rows, t.n, t)).toBe('total is 3 times the average of 20. None is larger.')
  expect(comparison(rows[0], rows, t.n, t)).toBe('total is 50% of the average of 20. None is smaller.')
  expect(comparison(rows[0], rows.slice(0, 4), t.n, t)).toBeNull()
})

it('a full table is worked out well within one step of the VM', () => {
  const rows = entries(
    Array.from({ length: 5000 }, (_, i) => ({
      id: `o${i}`,
      s: i % 3 ? 'a' : 'b',
      n: i * 1.5,
      at: 1.7e12 + i,
      x: { y: i },
    })),
  )
  const start = performance.now()
  const t = table(rows)
  sortRows(rows, 'field:n', 'desc')
  expect(t.columns).toHaveLength(6)
  expect(performance.now() - start).toBeLessThan(250)
})
