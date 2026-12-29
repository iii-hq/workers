import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { askWhetherArrived, cameBack, composerEmptied } from './kept-sends'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

const copy = () => ({ open: true, done: vi.fn() })

it('a copy goes once the draft is saved whole', async () => {
  const kept = copy()
  const save = vi.fn().mockRejectedValueOnce(new Error('down'))
  save.mockResolvedValueOnce(false).mockResolvedValue(true)
  void cameBack('s-1', kept, save)
  await vi.advanceTimersByTimeAsync(499)
  expect(kept.done).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(501)
  expect(kept.done).toHaveBeenCalledOnce()
})

// Prevents: a message that comes back after a reload although it was sent since.
it('one whose draft was never saved goes when the composer is empty', async () => {
  const [kept, other] = [copy(), copy()]
  void cameBack('s-1', kept, async () => false)
  void cameBack('s-2', other, async () => false)
  await vi.advanceTimersByTimeAsync(60_000)
  composerEmptied('s-1')
  expect(kept.done).toHaveBeenCalledOnce()
  expect(other.done).not.toHaveBeenCalled()
})

it('a send that ended without a word is asked for, and kept until it is there', async () => {
  const kept = copy()
  const arrived = vi.fn().mockResolvedValueOnce(undefined)
  arrived.mockResolvedValueOnce(false).mockResolvedValue(true)
  void askWhetherArrived(kept, arrived)
  await vi.advanceTimersByTimeAsync(13_000)
  expect(kept.done).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(30_000)
  expect(kept.done).toHaveBeenCalledOnce()
})
