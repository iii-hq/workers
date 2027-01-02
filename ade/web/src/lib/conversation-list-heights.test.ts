import { describe, expect, it } from 'vitest'
import { listItemSlotPx } from './conversation-list-heights'

const wide = { first: false, narrow: false }

describe('listItemSlotPx', () => {
  it('adds the list’s gap to a row, and a stacked row’s margin', () => {
    const row = { kind: 'row', height: 64 } as const
    expect(listItemSlotPx({ ...row, stacked: false }, wide)).toBe(65)
    expect(listItemSlotPx({ ...row, stacked: true }, wide)).toBe(66)
  })

  it('leaves out the space above the first header', () => {
    const header = { kind: 'header', project: true, group: {} } as const
    expect(listItemSlotPx(header, wide)).toBe(41)
    expect(listItemSlotPx(header, { ...wide, first: true })).toBe(33)
  })
})
