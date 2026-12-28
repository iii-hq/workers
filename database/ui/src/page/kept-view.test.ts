import { describe, expect, it } from 'vitest'
import { rawFilter } from '../lib/rpc'
import { parsePageView, parseTableLook } from './kept-view'

describe('parsePageView', () => {
  it('comes back with the table and the panel it was left with', () => {
    const left = { db: 'shop', table: 'orders', mode: 'changes', drilled: true }
    expect(parsePageView(JSON.parse(JSON.stringify(left)))).toEqual(left)
  })

  it('starts afresh from nothing, or from what it cannot use', () => {
    const fresh = { db: undefined, table: null, mode: 'data', drilled: false }
    for (const kept of [null, 'x', [], {}, { db: 3, table: 'orders', mode: 'grid', drilled: 1 }])
      expect(parsePageView(kept)).toEqual(fresh)
  })
})

describe('parseTableLook', () => {
  const left = {
    db: 'shop',
    table: 'orders',
    filters: [{ column: 'total', op: 'gt', value: 100 }, rawFilter("status <> 'void'")],
    sort: { column: 'total', dir: 'desc' },
  }

  it('belongs to that table of that database only', () => {
    expect(parseTableLook(JSON.parse(JSON.stringify(left)), 'shop', 'orders')).toEqual(left)
    expect(parseTableLook(left, 'shop', 'customers')).toBeUndefined()
    expect(parseTableLook(left, 'archive', 'orders')).toBeUndefined()
    expect(parseTableLook(null, 'shop', 'orders')).toBeUndefined()
  })

  it('leaves out a filter or a sort it cannot use', () => {
    const kept = { ...left, filters: [null, { column: 'total' }, { column: 'id', op: 'in', values: 3 }], sort: 'total' }
    expect(parseTableLook(kept, 'shop', 'orders')).toEqual({ ...left, filters: [], sort: null })
    expect(parseTableLook({ ...left, filters: 'x' }, 'shop', 'orders')?.filters).toEqual([])
  })
})
