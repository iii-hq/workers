import { expect, it, vi } from 'vitest'
import {
  onPendingWorkerSearch,
  setPendingWorkerSearch,
  takePendingWorkerSearch,
} from './pending-selection'

it('is taken once', () => {
  setPendingWorkerSearch(' github ', { add: true })
  expect(takePendingWorkerSearch()).toEqual({ term: 'github', add: true })
  expect(takePendingWorkerSearch()).toBeNull()
  setPendingWorkerSearch('ide')
  expect(takePendingWorkerSearch()).toEqual({ term: 'ide', add: false })
})

it('reaches a page that is open already', () => {
  const seen = vi.fn()
  const off = onPendingWorkerSearch(() => seen(takePendingWorkerSearch()))
  setPendingWorkerSearch('github', { add: true })
  expect(seen).toHaveBeenCalledWith({ term: 'github', add: true })
  off()
  setPendingWorkerSearch('ide')
  expect(seen).toHaveBeenCalledTimes(1)
  takePendingWorkerSearch()
})
