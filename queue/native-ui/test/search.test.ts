/**
 * A broker gives its messages from the first one on: to find some by their
 * ids it goes through all of them, and has so much time for it. What was not
 * found by then is not gone.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { HostError } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { LETTERS, NOW } from './data'
import { app, called, has, idsOf, only, read, type World } from './fake'

type Json = Record<string, unknown>
let host: TestHost
afterEach(() => {
  expect(host.exceptions).toEqual([])
  host.dispose()
})
const REDRIVE = 'queue::redrive-messages'
const DISCARD = 'queue::discard-messages'

/** `n` that gave up on RabbitMQ, of which a search looks at `reach` in ten seconds. */
function broker(n: number, reach: number | null = null): World {
  const w = only(['emails'], {
    adapter: 'rabbitmq',
    can: { dead: true, totals: false, waiting: false, replace: false },
    reach,
  })
  w.dead.emails = Array.from({ length: n }, (_, i) => ({
    ...LETTERS[0],
    id: `x${i}`,
    sent_at: undefined,
    failed_at: Math.floor(NOW / 1000) - n + i,
  }))
  Object.assign(w.queues[0], { dlq_depth: n, failed: null, delivered: null })
  return w
}
const open = async (page: string, params: Json, w: World, taps: boolean[] = []) => {
  host = await app(w, { stay: true, ui: { confirm: () => true, toast: () => taps.shift() ?? false } })
  await host.mount(page, params as never)
  await host.settle()
}
const said = () => host.toasts.map((t) => t.text)

describe('the page of a message that is not among the first ones', () => {
  it('says how far it was looked for, and looks further', async () => {
    await open('message', { queue: 'emails', id: 'x410' }, broker(420, 100))
    expect(read(host, 'message-not-yet')).toBe(
      'Not there yet\nLooked at 100 of about 420. It can take minutes.\nLook further',
    )
    expect(has(host, 'message-gone')).toBe(false)
    await host.press('look-further')
    expect(read(host, 'message-not-yet')).toContain('Looked at 300 of about 420.')
    await host.press('look-further')
    expect(has(host, 'message-not-yet')).toBe(false)
    expect(has(host, 'message')).toBe(true)
    const looks = called(host, 'queue::find').filter((p) => (p.message_ids as string[])[0] === 'x410')
    expect(looks.map((p) => p.max_ms)).toEqual([undefined, 30_000, 90_000])
    await host.press('put-back')
    await host.settle()
    expect(idsOf(host, REDRIVE)).toEqual(['x410'])
  })

  it('says that it is gone only when all were looked at', async () => {
    await open('message', { queue: 'emails', id: 'nope' }, broker(420, 300))
    expect(has(host, 'message-gone')).toBe(false)
    await host.press('look-further')
    expect(read(host, 'message-gone')).toContain('It isn’t in the line now')
  })

  it('says why when nobody could look', async () => {
    const w = broker(420)
    // Its list is read without it.
    w.adapter = 'builtin'
    w.broken['queue::find'] = new HostError('queue_error', 'the connection is down')
    await open('message', { queue: 'emails', id: 'x410' }, w)
    expect(read(host, 'message-not-yet')).toBe('Couldn’t look for it\nthe connection is down\nRetry')
    w.broken = {}
    await host.press('look-further')
    expect(has(host, 'message')).toBe(true)
  })
})

describe('what was not found in time', () => {
  it('stays in the list, and goes when it is looked for further', async () => {
    const w = broker(120)
    // Undo is not wanted, and then Look further is.
    await open('gave-up', { queue: 'emails' }, w, [false, true])
    w.reach = 60
    await host.tick(1500)
    await host.press('put-back')
    if (has(host, 'put-back-go')) await host.press('put-back-go')
    await host.settle()
    expect(said()).toEqual([
      '120 messages go back in line',
      '60 went back. Looked at 60 of about 120. 60 not there yet: it can take minutes. Putting all back doesn’t search',
    ])
    expect(host.toasts[1].action).toBe('Look further')
    expect(called(host, REDRIVE).map((p) => [(p.message_ids as string[]).length, p.max_ms])).toEqual([
      [120, undefined],
      [60, 30_000],
    ])
    expect(w.dead.emails).toEqual([])
  })

  it('goes too when that is tapped as soon as it is said', async () => {
    const w = broker(120)
    await open('gave-up', { queue: 'emails' }, w, [true])
    w.reach = 60
    await host.tick(1500)
    await host.press('throw')
    await host.tick(3000)
    expect(called(host, DISCARD).map((p) => [(p.message_ids as string[]).length, p.max_ms])).toEqual([
      [120, undefined],
      [60, 30_000],
    ])
    expect(w.dead.emails).toEqual([])
    expect(said().at(-1)).toBe('60 thrown away')
  })

  it('goes back too when that is tapped as soon as it is said', async () => {
    const w = broker(120)
    await open('message', { queue: 'emails', id: 'x100' }, w, [true])
    w.reach = 60
    await host.press('put-back')
    await host.tick(3000)
    expect(called(host, REDRIVE).map((p) => p.max_ms)).toEqual([undefined, 30_000])
    expect(w.dead.emails).toHaveLength(119)
  })

  it('is still there when nobody wants that', async () => {
    const w = broker(120)
    await open('gave-up', { queue: 'emails' }, w)
    w.reach = 60
    await host.tick(1500)
    await host.press('throw')
    await host.tick(8000)
    expect(said()).toEqual(['60 thrown away. Looked at 60 of about 120. 60 not there yet: it can take minutes'])
    expect(called(host, DISCARD)).toHaveLength(1)
    expect((host.find('letters').items as unknown[]).length).toBe(60)
    expect(host.prop('throw', 'enabled')).not.toBe(false)
  })

  it('does not end the page of the message, and nothing says it is gone', async () => {
    const w = broker(120)
    await open('message', { queue: 'emails', id: 'x100' }, w)
    w.reach = 60
    await host.press('put-back')
    await host.settle()
    expect(said()).toEqual(['Looked at 60 of about 120. Not there yet: it can take minutes'])
    expect(has(host, 'ended')).toBe(false)
    await host.tick(3000)
    expect(host.prop('put-back', 'enabled')).not.toBe(false)
    expect(w.dead.emails).toHaveLength(120)
  })

  it('is said of one that went back and was looked for', async () => {
    const w = broker(120)
    w.fate = 'line'
    await open('message', { queue: 'emails', id: 'x3' }, w)
    w.reach = 60
    await host.press('put-back')
    await host.tick(3000)
    expect(read(host, 'ended-steps')).toContain(
      'It left the list: Looked at 60 of about 119 that gave up: it is not there yet.',
    )
    // Once: it would find the same.
    const looks = called(host, 'queue::find').length
    await host.tick(30_000)
    expect(called(host, 'queue::find')).toHaveLength(looks)
  })
})

describe('a named queue on RabbitMQ', () => {
  it.each([
    {},
    { env: { windowClass: 'wide' as const, width: 1360, height: 840 } },
  ])('says when they gave up, as nothing there says when they were sent (%o)', async (options) => {
    host = await app(broker(20), { stay: true, ...options })
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    if (options.env) {
      const titles = (host.prop('letters', 'columns') as { title: string }[]).map((c) => c.title)
      expect(titles).not.toContain('sent')
      expect(titles).toContain('gave up')
    } else {
      expect(host.prop('order', 'text')).toBe('GAVE UP, OLDEST FIRST')
      expect((host.find('letters').items as { at: number }[])[0].at).toBe((Math.floor(NOW / 1000) - 20) * 1000)
    }
  })

  it('says the day of the ones that are not of today: a row has only the hour', async () => {
    const w = broker(300)
    w.dead.emails.forEach((letter, i) => {
      if (i < 299) letter.failed_at = (letter.failed_at as number) - (i < 150 ? 3 : 1) * 86_400
    })
    await open('gave-up', { queue: 'emails' }, w)
    const under = (host.find('letters').items as { under: string }[]).map((l) => l.under.split(' · ').slice(0, 2))
    expect([under[0], under[200], under[299]]).toEqual([
      ['Tue', 'order 4776'],
      ['yesterday', 'order 4776'],
      ['order 4776'],
    ])
    host.dispose()
    host = await app(w, { stay: true, env: { windowClass: 'wide', width: 1360, height: 840 } })
    await host.mount('root')
    await host.settle()
    expect(read(host, 'first-x0')).toContain('Tue')
  })

  it('has no title over nothing when it is the only queue', async () => {
    const w = broker(20)
    Object.assign(w.queues[0], { depth: 0, running: null })
    await open('root', {}, w)
    expect(has(host, 'card-emails-text')).toBe(true)
    expect(has(host, 'rest')).toBe(false)
  })

  it('shows the ones it had time to look at, and that there are more', async () => {
    const w = broker(120)
    await open('gave-up', { queue: 'emails' }, w)
    // Others are there now, and one more.
    w.reach = 60
    w.dead.emails = Array.from({ length: 121 }, (_, i) => ({ ...LETTERS[0], id: `y${i}`, sent_at: undefined }))
    w.queues[0].dlq_depth = 121
    await host.tick(6000)
    expect((host.find('letters').items as unknown[]).length).toBe(60)
    expect(host.prop('partly', 'text')).toContain('These are the first 60 of 121.')
    // What had no time is not looked for again at once: the next reading does.
    expect(called(host, 'queue::find')).toHaveLength(1)
  })
})

describe('put back all, when it stops midway', () => {
  const stops = async (error: string, left: number) => {
    const w = broker(420)
    w.broken['queue::redrive'] = new HostError('queue_error', error)
    host = await app(w, {
      stay: true,
      ui: {
        confirm: () => {
          w.dead.emails = w.dead.emails.slice(-left)
          w.queues[0].dlq_depth = left
          return true
        },
      },
    })
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    await host.press('put-back')
    await host.settle()
    return said().at(-1)
  }

  it('says how many went, and how many are still here', async () => {
    expect(await stops('378 went back before this: the broker didn’t confirm; it may still go back', 41)).toBe(
      '378 went back, then it stopped. 41 are still here, and one may still go back',
    )
  })

  it('and why it did', async () => {
    expect(await stops('378 went back before this: RabbitMQ takes no messages now', 42)).toBe(
      '378 went back, then it stopped. 42 are still here: RabbitMQ takes no messages now',
    )
  })

  it('or that none went', async () => {
    expect(await stops('RabbitMQ takes no messages now', 420)).toBe(
      'Couldn’t put them back: RabbitMQ takes no messages now',
    )
  })
})
