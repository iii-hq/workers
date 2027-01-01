import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { oneRead } from './one-read'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

/** Reads that answer when the test says so. */
function reads() {
  const answers: { ok: (value: string) => void; fail: () => void }[] = []
  const read = vi.fn(
    () =>
      new Promise<string>((ok, fail) =>
        answers.push({ ok, fail: () => fail(new Error('gone')) }),
      ),
  )
  return { read, answers, ask: oneRead(read) }
}

it('reads once for everybody who asks in the same moment', async () => {
  const { read, answers, ask } = reads()
  const all = [ask(), ask(), ask()]
  await vi.advanceTimersByTimeAsync(0)
  expect(read).toHaveBeenCalledOnce()
  answers[0].ok('two workers')
  expect(await Promise.all(all)).toEqual(Array(3).fill('two workers'))
})

it('waits for the rest of a burst', async () => {
  const { read, ask } = reads()
  void ask(250)
  await vi.advanceTimersByTimeAsync(200)
  void ask(250)
  expect(read).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(50)
  expect(read).toHaveBeenCalledOnce()
  await vi.advanceTimersByTimeAsync(1_000)
  expect(read).toHaveBeenCalledOnce()
})

it('reads again for who asks while one is on its way, after it', async () => {
  const { read, answers, ask } = reads()
  const first = ask()
  await vi.advanceTimersByTimeAsync(0)
  const second = ask()
  await vi.advanceTimersByTimeAsync(0)
  expect(read).toHaveBeenCalledOnce()
  answers[0].ok('old')
  await vi.advanceTimersByTimeAsync(0)
  expect(read).toHaveBeenCalledTimes(2)
  answers[1].ok('new')
  expect([await first, await second]).toEqual(['old', 'new'])
})

it('goes on after a read that failed', async () => {
  const { answers, ask } = reads()
  const first = ask()
  const failed = expect(first).rejects.toThrow('gone')
  await vi.advanceTimersByTimeAsync(0)
  const second = ask()
  answers[0].fail()
  await failed
  await vi.advanceTimersByTimeAsync(0)
  answers[1].ok('back')
  expect(await second).toBe('back')
})
