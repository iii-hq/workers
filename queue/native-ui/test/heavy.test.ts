/** Many messages that are all different, and long ones: the app has 250 ms for a step, and is stopped for good past it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { BUSY, LETTERS, NOW } from './data'
import { app, called, has, idsOf, only, read, type World } from './fake'

type Json = Record<string, unknown>
let host: TestHost
afterEach(() => host?.dispose())

const rows = (): number => (host.find('letters').items as unknown[]).length
const hex = (i: number, n: number) => ((i + 3) * 2654435761).toString(16).repeat(4).slice(0, n)

/** `n` of the emails queue, each with `data` in its envelope. */
function many(n: number, data: (i: number) => Json, more: (i: number) => Json = () => ({})): World {
  const w = only(['emails'])
  w.dead.emails = Array.from({ length: n }, (_, i) => {
    const payload = { ...(LETTERS[0].payload as Json), data: data(i) }
    const one = { ...LETTERS[0], id: `x${i}`, sent_at: NOW - (n - i) * 1000, payload, ...more(i) }
    return { ...one, size_bytes: JSON.stringify(payload).length }
  })
  w.queues[0].dlq_depth = n
  w.queues[0].failed = 1000 + n
  return w
}
const webhook = (i: number): Json => ({
  id: `evt_${hex(i, 24)}`,
  event: ['order.paid', 'order.sent'][i % 2],
  url: `https://acme.example/hooks/${hex(i, 8)}`,
  customer_id: `cus_${hex(i, 14)}`,
  order_id: `ord_${hex(i * 3, 14)}`,
})
const html = (i: number) => `<p>${i} ${'thanks for your order, it is on its way. '.repeat(500)}`

describe('a queue where many different messages gave up', () => {
  it.each([
    ['300 webhooks', 300, webhook],
    ['120 emails of 20 KB', 120, (i: number) => ({ to: `p${i}@acme.example`, subject: `Order ${i}`, html: html(i) })],
  ])('opens with %s', async (_, n, data) => {
    host = await app(many(n, data))
    expect(read(host, 'headline')).toContain(`${n} messages gave up`)
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(rows()).toBe(n)
    await host.press('search')
    await host.type('search-field', n === 300 ? hex(7, 24) : 'order 119')
    expect(rows()).toBe(1)
  })

  it('opens with errors of 20 KB in one word', async () => {
    host = await app(many(120, webhook, (i) => ({ error: `${'ab12'.repeat(5000)}${i}`, tries: [] })))
    expect(read(host, 'said-emails')).toContain('All 120 said')
  })

  it('on a wide window, with one of them being fixed', async () => {
    host = await app(many(300, webhook), { env: { windowClass: 'wide', width: 1440, height: 900 } })
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    await host.edit('inside-fields', ['url'], 'https://acme.example/hooks/new')
    expect(host.prop('beside-back', 'text')).toBe('Put back fixed')
  })
})

describe('reading what gave up', () => {
  const offsets = () => called(host, 'queue::dead').map((p) => p.offset)

  it('reads only the new one when one more gives up', async () => {
    const w = many(120, webhook)
    host = await app(w)
    expect(offsets()).toEqual([0, 100])
    w.dead.emails.push({ ...LETTERS[0], id: 'new', error: BUSY })
    w.queues[0].dlq_depth = 121
    w.queues[0].failed = 1121
    await host.tick(6000)
    expect(offsets()).toEqual([0, 100, 120])
    expect(read(host, 'headline')).toContain('121 messages gave up')
  })

  it('reads none again after what was done here, nor past what it shows', async () => {
    const w = many(420, webhook)
    host = await app(w)
    expect(offsets()).toEqual([0, 100, 200])
    w.dead.emails.push({ ...LETTERS[0], id: 'new' })
    w.queues[0].dlq_depth = 421
    w.queues[0].failed = 1421
    await host.tick(6000)
    expect(offsets()).toEqual([0, 100, 200])
    expect(read(host, 'headline')).toContain('421 messages gave up')
  })

  it('reads all again when some left without it', async () => {
    const w = many(120, webhook)
    host = await app(w)
    w.dead.emails = w.dead.emails.slice(20)
    w.queues[0].dlq_depth = 100
    await host.tick(6000)
    expect(offsets().slice(2)).toEqual([0])
    expect(read(host, 'headline')).toContain('100 messages gave up')
  })

  it('stops at a few megabytes, and says how many these are', async () => {
    host = await app(many(120, (i) => ({ to: `p${i}@acme.example`, html: html(i).repeat(3) })))
    const asked = called(host, 'queue::dead').map((p) => Number(p.max_bytes))
    expect(Math.max(...asked)).toBeLessThanOrEqual(1_000_000)
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    const shown = rows()
    expect(shown).toBeLessThan(120)
    expect(shown).toBeGreaterThan(30)
    expect(host.prop('partly', 'text')).toBe(`These are the first ${shown} of 120. The others show as these leave.`)
    expect(has(host, 'letters')).toBe(true)
    expect(idsOf(host, 'queue::redrive-messages')).toEqual([])
  })
})
