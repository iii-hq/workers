import { afterEach, expect, it, vi } from 'vitest'
import {
  armFreshSession,
  freshSessionState,
  resetFreshSessionsForTests,
  sendInOrder,
} from './fresh-session'

afterEach(resetFreshSessionsForTests)

/** Sends a message that goes out as soon as it may; answers what it was told. */
async function send(clear: () => Promise<unknown>, chat = 'c', out = () => {}) {
  let fresh = false
  await sendInOrder(chat, true, async (order) => {
    fresh = order.startsFresh
    if (fresh) await order.start(clear)
    out()
  })
  return fresh
}
function later() {
  let answer = () => {}
  const promise = new Promise<void>((resolve) => {
    answer = resolve
  })
  return { promise, answer }
}
const soon = () => new Promise((resolve) => setTimeout(resolve))

// Prevents: a fresh session nobody asked for, or one of another chat.
it('starts one only in the chat that waits for it, and once', async () => {
  const clear = vi.fn(async () => {})
  armFreshSession('c')
  expect(await send(clear, 'other')).toBe(false)
  expect(await send(clear)).toBe(true)
  expect(await send(clear)).toBe(false)
  expect(clear).toHaveBeenCalledTimes(1)
})

// Prevents: a refused one that the next message knows nothing of.
it('waits for the next message again after a failure', async () => {
  armFreshSession('c')
  await expect(send(() => Promise.reject(new Error('no')))).rejects.toThrow(
    'no',
  )
  expect(freshSessionState('c')).toBe('armed')
})

// Prevents: two of them for two messages sent at the same moment.
it('is shared by messages that are sent while it starts', async () => {
  const { promise, answer } = later()
  const clear = vi.fn(() => promise)
  armFreshSession('c')
  const both = [send(clear), send(clear)]
  expect(freshSessionState('c')).toBe('starting')
  answer()
  expect(await Promise.all(both)).toEqual([true, true])
  expect(clear).toHaveBeenCalledTimes(1)
  expect(freshSessionState('c')).toBeNull()
})

// Prevents: the second message in the session of the first, because its own
// `/clear` was forgotten or overtook the first message.
it('starts a second one after the message that started the first', async () => {
  const went: string[] = []
  const first = later()
  armFreshSession('c')
  const sends = [
    send(
      () => {
        went.push('/clear')
        return first.promise
      },
      'c',
      () => went.push('M1'),
    ),
  ]
  armFreshSession('c')
  sends.push(
    send(
      async () => void went.push('/clear'),
      'c',
      () => went.push('M2'),
    ),
  )
  await soon()
  expect(went).toEqual(['/clear'])
  first.answer()
  await Promise.all(sends)
  expect(went).toEqual(['/clear', 'M1', '/clear', 'M2'])
})

// Prevents: a message in the old session without a word, because it joined a
// `/clear` that a Stop held back.
it('is not joined when it started none after all', async () => {
  const went: string[] = []
  const first = later()
  armFreshSession('c')
  const held = send(async () => {
    await first.promise
    return false
  }, 'c')
  const next = send(
    async () => void went.push('/clear'),
    'c',
    () => went.push('M2'),
  )
  await soon()
  first.answer()
  await Promise.all([held, next])
  expect(went).toEqual(['/clear', 'M2'])
  expect(freshSessionState('c')).toBeNull()
})

// Prevents: messages that wait for each other for ever, or go to the old
// session, when the one before them was turned away.
it('is taken over from a message that was turned away', async () => {
  const went: string[] = []
  const clear = async () => void went.push('/clear')
  const [first, ready] = [later(), later()]
  armFreshSession('c')
  const turnedAway = sendInOrder('c', true, () => first.promise)
  // The second gets ready slower than the third.
  const second = sendInOrder('c', true, async (order) => {
    await ready.promise
    await order.start(clear)
    went.push('M2')
  })
  const third = send(clear, 'c', () => went.push('M3'))
  first.answer()
  await turnedAway
  await soon()
  ready.answer()
  await Promise.all([second, third])
  expect(went).toEqual(['/clear', 'M2', 'M3'])
  expect(freshSessionState('c')).toBeNull()
})
