import { describe, expect, it, vi } from 'vitest'
import type { Bytes } from './api'
import { play, wait } from './video'

/** A signal's end, and how many wait for it. */
function counted() {
  const stop = new AbortController()
  const waiting = new Set<unknown>()
  const { signal } = stop
  const add = signal.addEventListener.bind(signal)
  const remove = signal.removeEventListener.bind(signal)
  signal.addEventListener = (type: string, listener: EventListenerOrEventListenerObject) => {
    waiting.add(listener)
    add(type, listener)
  }
  signal.removeEventListener = (type: string, listener: EventListenerOrEventListenerObject) => {
    waiting.delete(listener)
    remove(type, listener)
  }
  return { stop, signal, waiting }
}

/** A stream that says nothing until it is cancelled. */
function silent() {
  let end = (_: IteratorResult<Uint8Array>) => {}
  const next = vi.fn(
    () =>
      new Promise<IteratorResult<Uint8Array>>((done) => {
        end = done
      }),
  )
  const cancel = vi.fn(() => end({ done: true, value: undefined }))
  const picture: Bytes = { [Symbol.asyncIterator]: () => ({ next }), cancel }
  return { picture, next, cancel }
}

describe('wait', () => {
  it('leaves nothing behind on the signal', async () => {
    const { signal, waiting } = counted()
    for (let i = 0; i < 5; i++) await wait(0, signal)
    expect(waiting.size).toBe(0)
  })

  it('ends at once when nobody looks any more, or did not to begin with', async () => {
    const { stop, signal, waiting } = counted()
    const waited = wait(60_000, signal)
    stop.abort()
    await waited
    expect(waiting.size).toBe(0)
    await wait(60_000, signal)
  })
})

describe('play', () => {
  it('cancels a stream that came too late, without waiting for its first bytes', async () => {
    const { stop, signal } = counted()
    const { picture, next, cancel } = silent()
    stop.abort()
    await play(picture, () => {}, signal)
    expect(cancel).toHaveBeenCalledOnce()
    expect(next).not.toHaveBeenCalled()
  })

  it('cancels a running one as soon as nobody looks', async () => {
    const { stop, signal } = counted()
    const { picture, cancel } = silent()
    const played = play(picture, () => {}, signal).catch(() => {})
    stop.abort()
    await played
    expect(cancel).toHaveBeenCalledOnce()
  })

  it('leaves nothing behind when it broke off', async () => {
    const { signal, waiting } = counted()
    const { picture, cancel } = silent()
    const played = play(picture, () => {}, signal)
    expect(waiting.size).toBe(1)
    cancel()
    await expect(played).rejects.toThrow('broke off')
    expect(waiting.size).toBe(0)
  })
})
