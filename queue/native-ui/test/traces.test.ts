/**
 * The engine keeps the answer of every call in its traces for weeks: a page
 * that stays open must not fill them with the same messages again and again.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { LETTERS, queues } from './data'
import { app, called, has, only, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  expect(host.exceptions).toEqual([])
  host.dispose()
})
const open = async (page: string, params: object = {}, w: World = world(), options = {}) => {
  host = await app(w, { stay: page !== 'root', ...options })
  if (page !== 'root') await host.mount(page, params as never)
  await host.settle()
}
/** The readings that brought what the messages hold: which queue, and from where or which ones. */
const bodies = () => [
  ...[...called(host, 'queue::dead'), ...called(host, 'queue::find')]
    .filter((p) => p.payloads !== false)
    .map((p) => `${p.topic} from ${p.message_ids ?? p.offset}`),
  ...called(host, 'queue::waiting')
    .filter((p) => p.payloads === true)
    .map((p) => `${p.queue} waits ${p.message_ids ?? 'first'}`),
]
const TWO_MINUTES = 120_000
const wide = { env: { windowClass: 'wide' as const, width: 1360, height: 840 } }
const again = (id: string) => ({
  id,
  sent_at: 1,
  tries: 1,
  next_at: 9e12,
  payload: { ...(LETTERS[0].payload as object) },
})

describe('what an open page asks for again and again', () => {
  it.each([
    ['root', {}, {}, ['emails from 0', 'inventory.sync from 0']],
    ['root', {}, wide, ['emails from 0']],
    ['gave-up', { queue: 'emails' }, {}, ['emails from 0']],
    ['gave-up', { queue: 'emails' }, wide, ['emails from 0']],
    ['message', { queue: 'emails', id: LETTERS[0].id }, {}, ['emails from 0']],
    ['queue', { queue: 'inventory.sync' }, {}, ['inventory.sync from 0']],
    // Many are not listed there: their times and reasons are enough.
    ['queue', { queue: 'emails' }, {}, []],
    ['all', {}, {}, []],
  ])('%s %o is not what the messages hold', async (page, params, options, once) => {
    await open(page, params, world(), options)
    await host.tick(TWO_MINUTES)
    expect(called(host, 'queue::overview').length).toBeGreaterThan(10)
    expect(bodies().sort()).toEqual(once)
  })

  it('nor of the ones that wait for another try, once they are named', async () => {
    const w = world({ line: { emails: [again('a'), again('b')] } })
    await open('queue', { queue: 'emails' }, w)
    await host.tick(TWO_MINUTES)
    expect(bodies()).toEqual(['emails waits a,b'])
    w.line.emails.push(again('c'))
    await host.tick(6000)
    expect(bodies()).toEqual(['emails waits a,b', 'emails waits c'])
  })

  it('nor of the last one, that a message sent by hand begins with', async () => {
    await open('send', { topic: 'orders.created' }, world({ line: { 'orders.created': [again('a')] } }))
    await host.tick(TWO_MINUTES)
    expect(bodies().length).toBeLessThanOrEqual(1)
  })

  it('nor of the one that is followed after it went back', async () => {
    await open('message', { queue: 'emails', id: LETTERS[0].id }, world({ fate: 'line' }))
    await host.press('put-back')
    await host.tick(TWO_MINUTES)
    expect(called(host, 'queue::waiting').length).toBeGreaterThan(10)
    expect(bodies()).toEqual(['emails from 0'])
  })

  it('nor asked for at all where the transport doesn’t tell of them', async () => {
    const blank = { running: null, delivered: null, failed: null, recent: undefined, depth: null, dlq_depth: null }
    const can = { dead: true, totals: false, waiting: false, replace: false }
    await open('root', {}, world({ adapter: 'rabbitmq', can, queues: [{ ...queues()[1], ...blank }] }))
    await host.tick(TWO_MINUTES)
    expect(called(host, 'queue::dead')).toEqual([])
  })

  it('and what they hold is read when a page comes that shows it', async () => {
    await open('queue', { queue: 'emails' })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('calls mailer::send · live')
    expect(bodies()).toEqual([])
    await host.press('see-dead')
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(bodies()).toEqual(['emails from 0'])
    expect(has(host, 'letters')).toBe(true)
  })
})

describe('the widgets', () => {
  it('that only count read none of the messages', async () => {
    host = await app(only(['emails', 'inventory.sync']), { stay: true })
    for (const id of ['gave-up', 'wait', 'live', 'all', 'day'])
      await host.mountWidget(id, {}, { size: 'L', w: 352, h: 300 })
    await host.tick(TWO_MINUTES)
    expect(called(host, 'queue::dead')).toEqual([])
    expect(bodies()).toEqual([])
  })
})
