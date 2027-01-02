import { describe, expect, it, vi } from 'vitest'
import type { Phase } from './api'
import { createQueue } from './queue'

describe('createQueue', () => {
  it('sends one call at a time, only the newest move that waits, and lifts last', async () => {
    const sent: [Phase, number][] = []
    let next = () => {}
    const touch = (phase: Phase, x: number) => {
      sent.push([phase, x])
      return new Promise<void>((done) => {
        next = done
      })
    }
    const queue = createQueue(touch, () => {})
    queue.touch('down', 0, 0)
    queue.touch('move', 0.1, 0)
    queue.touch('move', 0.2, 0)
    queue.touch('move', 0.3, 0)
    queue.touch('up', 0.3, 0)
    expect(sent).toEqual([['down', 0]])
    next()
    await vi.waitFor(() => expect(sent).toHaveLength(2))
    next()
    await vi.waitFor(() => expect(sent).toHaveLength(3))
    expect(sent).toEqual([
      ['down', 0],
      ['move', 0.3],
      ['up', 0.3],
    ])
  })

  it('goes on after a call that failed', async () => {
    const failed = vi.fn()
    const queue = createQueue(() => Promise.resolve(), failed)
    const after = vi.fn(() => Promise.resolve())
    queue.run(() => Promise.reject(new Error('no')))
    queue.run(after)
    await vi.waitFor(() => expect(after).toHaveBeenCalled())
    expect(failed).toHaveBeenCalledOnce()
  })
})
