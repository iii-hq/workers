import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createLimitGap } from './limit-gap'

let gap: ReturnType<typeof createLimitGap>
const open = () => [...gap.getSnapshot()]
const said = (listed: boolean, ...ids: string[]) => ({
  listed,
  chats: new Set(ids),
})
const observe = (
  limited: string[],
  others: string[],
  by: ReturnType<typeof said>,
) =>
  gap.observe(
    [
      ...limited.map((id) => ({ id, limited: true })),
      ...others.map((id) => ({ id, limited: false })),
    ],
    by,
  )

beforeEach(() => {
  vi.useFakeTimers()
  gap = createLimitGap()
})
afterEach(() => {
  vi.useRealTimers()
})

it('holds from the failure to the record, and no longer than the record takes', () => {
  const heard = vi.fn()
  observe([], ['a', 'b'], said(true))
  gap.subscribe(heard)
  observe(['a', 'b'], [], said(true))
  expect(open()).toEqual(['a', 'b'])
  // The record is in, and its end is no new gap.
  observe(['a', 'b'], [], said(true, 'a'))
  expect(open()).toEqual(['b'])
  observe(['a', 'b'], [], said(true))
  expect(open()).toEqual(['b'])
  vi.advanceTimersByTime(4_999)
  expect(open()).toEqual(['b'])
  vi.advanceTimersByTime(1)
  expect(open()).toEqual([])
  expect(heard).toHaveBeenCalledTimes(3)
  // Its failure stands, until it stops at a limit again.
  observe(['a', 'b'], [], said(true))
  expect(open()).toEqual([])
  observe(['a'], ['b'], said(true))
  observe(['a', 'b'], [], said(true))
  expect(open()).toEqual(['b'])
})

it('ends with the list for the chats that stood there when the tab opened', () => {
  observe(['old', 'off'], ['busy'], said(false))
  expect(open()).toEqual(['old', 'off'])
  // One that stops while the list is on its way may not be in it.
  observe(['old', 'off', 'busy'], [], said(false))
  observe(['old', 'off', 'busy'], [], said(true, 'off'))
  expect(open()).toEqual(['busy'])
  // Older chats that load later stood there as well.
  observe(['old', 'off', 'busy', 'older'], [], said(true, 'off'))
  expect(open()).toEqual(['busy'])
  // Without a list, no longer than ever.
  gap = createLimitGap()
  observe(['old'], [], said(false))
  vi.advanceTimersByTime(5_000)
  expect(open()).toEqual([])
})
