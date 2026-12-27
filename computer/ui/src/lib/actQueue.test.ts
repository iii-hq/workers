// Run: node --test src/lib/actQueue.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { createActQueue, mergeActs } from './actQueue.ts'
import type { ActPayload } from './computer.ts'

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** A fake worker: answers each act after `delayMs`, or fails it. */
function fakeWorker(delayMs = 5) {
  const sent: ActPayload[] = []
  let running = 0
  let most = 0
  let failNext = false
  return {
    sent,
    most: () => most,
    failNext() {
      failNext = true
    },
    async send(payload: ActPayload) {
      running++
      most = Math.max(most, running)
      try {
        await wait(delayMs)
        if (failNext) {
          failNext = false
          throw new Error('timed out')
        }
        sent.push(payload)
      } finally {
        running--
      }
    },
  }
}

describe('createActQueue', () => {
  it('sends acts one at a time, in the order they came', async () => {
    const worker = fakeWorker()
    const run = createActQueue(worker.send, () => {})
    run({ action: 'press', keys: ['backspace'] })
    run({ action: 'press', keys: ['backspace'] })
    run({ action: 'type', text: 'ão' })
    run({ action: 'press', keys: ['enter'] })
    await wait(60)
    assert.deepEqual(
      worker.sent.map((p) => p.keys?.toString() ?? p.text),
      ['backspace', 'backspace', 'ão', 'enter'],
    )
    assert.equal(worker.most(), 1)
  })

  it('merges scrolls and typed text that wait behind an act in flight', async () => {
    const worker = fakeWorker(20)
    const run = createActQueue(worker.send, () => {})
    run({ action: 'click', x: 1, y: 1 })
    run({ action: 'scroll', x: 5, y: 5, scroll_y: 1 })
    run({ action: 'scroll', x: 6, y: 6, scroll_y: 2 })
    run({ action: 'type', text: 'a' })
    run({ action: 'type', text: 'bc' })
    await wait(120)
    assert.deepEqual(worker.sent, [
      { action: 'click', x: 1, y: 1 },
      { action: 'scroll', x: 6, y: 6, scroll_y: 3 },
      { action: 'type', text: 'abc' },
    ])
  })

  it('drops what queued behind a failed act, and sends what comes after', async () => {
    const worker = fakeWorker(10)
    const errors: unknown[] = []
    const run = createActQueue(worker.send, (err) => errors.push(err))
    worker.failNext()
    run({ action: 'click', x: 1, y: 1 })
    run({ action: 'type', text: 'stale' })
    run({ action: 'press', keys: ['enter'] })
    await wait(50)
    assert.equal(errors.length, 1)
    assert.deepEqual(worker.sent, [])
    run({ action: 'type', text: 'fresh' })
    await wait(30)
    assert.deepEqual(worker.sent, [{ action: 'type', text: 'fresh' }])
  })
})

describe('mergeActs', () => {
  it('does not merge keys, clicks or a scroll with a horizontal part', () => {
    assert.equal(mergeActs({ action: 'press', keys: ['a'] }, { action: 'press', keys: ['a'] }), null)
    assert.equal(mergeActs({ action: 'click', x: 1, y: 1 }, { action: 'click', x: 1, y: 1 }), null)
    assert.equal(mergeActs({ action: 'scroll', scroll_y: 1, scroll_x: 2 }, { action: 'scroll', scroll_y: 1 }), null)
  })
})
