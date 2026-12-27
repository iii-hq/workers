import { afterEach, expect, it, vi } from 'vitest'
import {
  armFreshSession,
  resetFreshSessionsForTests,
  startFreshSession,
  startsFreshSession,
} from './fresh-session'

afterEach(resetFreshSessionsForTests)

// Prevents: a fresh session nobody asked for, or one of another chat.
it('starts one only in the chat that waits for it, and once', async () => {
  const clear = vi.fn(async () => {})
  armFreshSession('c')
  expect(await startFreshSession('other', clear)).toBe(false)
  expect(await startFreshSession('c', clear)).toBe(true)
  expect(await startFreshSession('c', clear)).toBe(false)
  expect(clear).toHaveBeenCalledTimes(1)
})

// Prevents: a refused one that the next message knows nothing of.
it('waits for the next message again after a failure', async () => {
  armFreshSession('c')
  const refused = startFreshSession('c', () => Promise.reject(new Error('no')))
  await expect(refused).rejects.toThrow('no')
  expect(startsFreshSession('c')).toBe(true)
})

// Prevents: `/clear` typed for the message after next, forgotten as the one
// before it is accepted.
it('keeps one that was asked for while another starts', async () => {
  armFreshSession('c')
  await startFreshSession('c', async () => armFreshSession('c'))
  expect(startsFreshSession('c')).toBe(true)
})

// Prevents: two of them for two messages sent at the same moment.
it('is shared by messages that are sent while it starts', async () => {
  let answer = () => {}
  const clear = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        answer = resolve
      }),
  )
  armFreshSession('c')
  const first = startFreshSession('c', clear)
  expect(startsFreshSession('c')).toBe(true)
  const second = startFreshSession('c', clear)
  answer()
  expect(await Promise.all([first, second])).toEqual([true, true])
  expect(clear).toHaveBeenCalledTimes(1)
  expect(startsFreshSession('c')).toBe(false)
})
