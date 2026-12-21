// Run: node --test src/lib/serialQueue.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { createSerialQueue } from './serialQueue.ts'

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

describe('createSerialQueue', () => {
  it('runs tasks in the order they were queued, one at a time', async () => {
    const order: string[] = []
    let running = 0
    let most = 0
    const run = createSerialQueue(() => {})
    const task = (name: string, ms: number) => async () => {
      running++
      most = Math.max(most, running)
      await wait(ms)
      order.push(name)
      running--
    }
    run(task('backspace', 30))
    run(task('backspace', 5))
    run(task('type ão', 0))
    run(task('enter', 10))
    await wait(80)
    assert.deepEqual(order, ['backspace', 'backspace', 'type ão', 'enter'])
    assert.equal(most, 1)
  })

  it('reports a failed task and goes on with the next', async () => {
    const errors: unknown[] = []
    const done: string[] = []
    const run = createSerialQueue((err) => errors.push(err))
    run(async () => {
      throw new Error('session gone')
    })
    run(async () => {
      done.push('next')
    })
    await wait(10)
    assert.equal(errors.length, 1)
    assert.deepEqual(done, ['next'])
  })
})
