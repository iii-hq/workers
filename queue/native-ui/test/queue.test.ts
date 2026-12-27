/** One queue, its rules, all of them, and a message sent by hand. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { MINUTE } from '../src/model/time'
import { at, NOW, queues, RULES, STILL, STOCK } from './data'
import { app, called, has, idsOf, inside, only, read, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  expect(host.exceptions).toEqual([])
  expect(host.violations).toEqual([])
})
const open = async (page: string, params: object, w: World = world(), options = {}) => {
  host = await app(w, { stay: true, ...options })
  await host.mount(page, params as never)
  await host.settle()
}
const ids = (fn: string) => idsOf(host, fn)

describe('a queue', () => {
  it('says how its line does, its last minutes, and when what gave up was sent', async () => {
    await open('queue', { queue: 'emails' })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('calls mailer::send · live')
    expect(read(host, 'headline')).toBe('312 wait, 27 fewer each minute. Clear at 14:38')
    expect(host.prop('pace-emails', 'legend')).toEqual(['arrive 9 a minute', 'done 36 a minute'])
    expect(read(host, 'wait-now')).toBe('One sent now is handled in about 9 min')
    expect(read(host, 'when-sent')).toContain('1 in 71\n12:38\n13:11\n13:41\nnow')
    expect(host.prop('rules-row', 'title')).toBe('Tries 5 times, waits 10 s and doubles it')
    expect(host.prop('from-code', 'text')).toBe(
      'Messages get here from code: a worker calls mailer::send through this queue.',
    )
    expect(has(host, 'by-hand')).toBe(false)
    await host.press('see-dead')
    expect(host.deck.at(-1)).toMatchObject({ name: 'gave-up', params: { queue: 'emails' } })
  })

  it('says when what gave up was counted, where the queue can’t tell now', async () => {
    const w = world({ adapter: 'rabbitmq', can: { dead: true, totals: false, waiting: false, replace: true } })
    for (const row of w.queues) Object.assign(row, { failed: null, delivered: null })
    await open('queue', { queue: 'emails' }, w)
    expect(read(host, 'untold')).not.toContain('counted')
    Object.assign(w.queues[0], { dlq_counted_at: at(14, 20) })
    await host.tick(6000)
    expect(read(host, 'untold')).toMatch(
      /^What gave up was counted at 14:20:00: it is being gone through now\. RabbitMQ/,
    )
    // None was ever counted: not a number, and not none.
    Object.assign(w.queues[0], { dlq_counted_at: undefined, dlq_depth: null })
    w.dead.emails = []
    await host.tick(6000)
    expect(read(host)).not.toContain('Nothing gave up')
  })

  it('a moment of the chart is said over it', async () => {
    await open('queue', { queue: 'emails' })
    expect(host.prop('last-minutes-aside', 'text')).toBe('14:21 to now')
    await host.select('pace-emails', 7)
    expect(host.prop('last-minutes-aside', 'text')).toBe('14:22:56, 4 arrived, 5 done')
    await host.select('pace-emails', 7)
    expect(host.prop('last-minutes-aside', 'text')).toBe('14:21 to now')
  })

  it('shows what failed and waits for another try', async () => {
    const w = world()
    w.line.emails = [
      { id: 'a', sent_at: at(14, 20), tries: 2, next_at: NOW + 14_000, payload: { to: 'ana@reis.example' } },
      { id: 'b', sent_at: at(14, 24), tries: 0, next_at: 0, payload: { to: 'leo@pinto.example' } },
    ]
    await open('queue', { queue: 'emails' }, w)
    expect(read(host, 'retrying')).toBe(
      'WAITING FOR THEIR NEXT TRY\n1 message\nana@reis.example\ntry 3 of 5, sent at 14:20',
    )
    // What is in one is asked for once, and only for the ones that are named.
    await host.tick(12_000)
    const asked = called(host, 'queue::waiting')
    expect(asked.length).toBeGreaterThan(3)
    expect(asked.filter((p) => p.payloads)).toEqual([
      { queue: 'emails', message_ids: ['a'], payloads: true, shorten: true },
    ])
  })

  it('with few that gave up, tries one of them and then the rest', async () => {
    await open('queue', { queue: 'inventory.sync' })
    expect(read(host, 'headline')).toBe('3 gave up. Since 12:38, 21 others went through, so it works again.')
    expect(read(host, 'few')).toContain('SENT AT 11:30, 3 TRIES EACH\n3 left')
    await host.press('one-s-1')
    await host.tick(1000)
    expect(ids('queue::redrive-messages')).toEqual(['s-1'])
    expect(host.prop('trial', 'subtitle')).toMatch(/^Was handled in under \d s$/)
    expect(host.prop('few-hint', 'text')).toBe('It works. The others can go together.')
    await host.press('put-back-rest')
    await host.tick(100)
    expect(ids('queue::redrive-messages')).toEqual(['s-1', 's-2', 's-3'])
    expect(has(host, 'few')).toBe(false)
  })

  it('of a topic says where its rules are, and sends one like the last', async () => {
    const w = world()
    await open('queue', { queue: 'inventory.sync' }, w)
    expect(host.prop('no-rules', 'text')).toContain('in the code of whoever listens to this topic')
    await host.edit('send-fields', ['warehouse'], 'santos')
    expect(host.prop('send-go', 'text')).toBe('Send to inventory.sync')
    await host.press('send-go')
    await host.settle()
    expect(w.published).toEqual([
      { topic: 'inventory.sync', data: { warehouse: 'santos', since: '2026-12-18T14:15:00.000Z', full: false } },
    ])
    expect(read(host, 'sent-steps')).toBe(
      'Sent santos: To everyone who listens. | 14:26:48\n1 more done since you sent it: None gave up. The queue counts them all together: it doesn’t say which one.',
    )
  })

  it('nobody listens to says so, keeps what gave up, and sends nothing to no one', async () => {
    const w = world()
    Object.assign(w.queues[1], {
      no_listener: true,
      left_behind: { depth: 2, dlq_depth: 3 },
      depth: 2,
      delivered: null,
      failed: null,
      recent: undefined,
    })
    await open('queue', { queue: 'inventory.sync' }, w)
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('nobody listens now · live')
    expect(read(host, 'headline')).toBe('2 wait, and nobody listens.')
    expect(host.prop('untold', 'text')).toBe(
      'Nobody listens to inventory.sync now: what goes back waits until a worker does.',
    )
    expect(host.prop('few-hint', 'text')).toContain('Nobody listens')
    expect([has(host, 'by-hand'), has(host, 'rules')]).toEqual([false, false])
    // One that goes back only waits: it is not said to work.
    await host.press('one-s-1')
    await host.tick(1500)
    expect(host.prop('trial', 'subtitle')).toContain('Went back')
    expect(read(host, 'few')).not.toContain('It works')
  })

  it('with what another listener left says that it does not move', async () => {
    const w = world()
    Object.assign(w.queues[1], { left_behind: { depth: 2, dlq_depth: 1 }, depth: 2 })
    await open('queue', { queue: 'inventory.sync' }, w)
    expect(host.prop('untold', 'text')).toBe(
      '2 more wait and 1 of what gave up was for a listener that is gone: they stay until it is back.',
    )
  })

  it('does not send a number it cannot write to the last digit', async () => {
    const w = world()
    await open('queue', { queue: 'thumbnails' }, w)
    await host.type('send-json', '{ "account_id": 1234567890123456789 }')
    expect(host.prop('digits', 'text')).toBe(
      'account_id is a number with more digits than this app can send. Nothing goes until it is shorter.',
    )
    expect(host.prop('send-go', 'enabled')).toBe(false)
    await host.type('send-json', '{ "account_id": "1234567890123456789" }')
    expect(host.prop('send-go', 'enabled')).toBe(true)
  })

  it('sends JSON as it is typed, once it is JSON', async () => {
    const w = world()
    await open('queue', { queue: 'thumbnails' }, w)
    expect(host.prop('send-go', 'enabled')).toBe(false)
    await host.type('send-json', '{ "sku": ')
    expect(host.prop('send-json', 'error')).toBe('This is not JSON yet')
    await host.type('send-json', '{ "sku": "LUM-20" }')
    await host.press('send-go')
    await host.settle()
    expect(w.published).toEqual([{ topic: 'thumbnails', data: { sku: 'LUM-20' } }])
  })

  it('that could not be sent keeps what was typed', async () => {
    await open(
      'queue',
      { queue: 'thumbnails' },
      world({ broken: { 'queue::publish': new HostError('x', 'too large') } }),
    )
    await host.type('send-json', '[1]')
    await host.press('send-go')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t send it: too large')
    expect(host.prop('send-json', 'value')).toBe('[1]')
  })

  it('has its rules, its name and its place in a menu', async () => {
    host = await app(world(), { stay: true, ui: { actionMenu: () => 2 } })
    await host.mount('queue', { queue: 'emails' })
    await host.settle()
    await host.press('more')
    await host.settle()
    expect((host.menus[0] as { actions: { label: string }[] }).actions.map((a) => a.label)).toEqual([
      'Change the rules',
      'Copy the name',
      'Keep it on top',
    ])
    expect(host.storage.get('pin')).toBe('emails')
  })

  it('says what isn’t told of a topic', async () => {
    const [, stock] = queues()
    const blank = { depth: null, running: null, dlq_depth: null, delivered: null, failed: null, recent: undefined }
    await open(
      'queue',
      { queue: 'inventory.sync' },
      world({
        adapter: 'rabbitmq',
        can: { dead: true, totals: false, waiting: false, replace: false },
        queues: [{ ...stock, ...blank }],
        dead: {},
      }),
    )
    expect(read(host, 'untold')).toBe('RabbitMQ doesn’t say how many wait here, or how many were handled.')
    expect(has(host, 'last-minutes')).toBe(false)
    expect(called(host, 'queue::waiting')).toEqual([])
  })

  it('that is not there is said so', async () => {
    await open('queue', { queue: 'nope' })
    expect(read(host, 'no-queue')).toBe(
      'nope is not here\nNo worker listens to it now, and nothing waits or gave up in it.',
    )
  })
})

describe('its rules', () => {
  const rules = (w?: World, more = {}) => open('rules', { queue: 'emails' }, w, more)

  it('are a sentence whose words change, and the tries move with them', async () => {
    await rules()
    expect(read(host, 'sentence')).toBe(
      'Try 5 times, wait 10 s and double it. 5 at a time, in any order, up to 30 min each.',
    )
    // A slot stays on one line.
    const slots = host.prop('sentence', 'parts') as (string | { text: string })[]
    expect(slots.flatMap((p) => (typeof p === 'string' ? [] : [p.text]))).toContain('5\u00a0at\u00a0a\u00a0time')
    expect(host.prop('gives-up-at', 'text')).toBe('gives up at 2 min 30 s')
    expect(read(host, 'at-this-pace')).toBe(
      'At 5 at a time it does 36 a minute, and the 312 that wait are gone at about 14:38.',
    )
    await host.press('outlast-15 min')
    expect(read(host, 'sentence')).toContain('Try 8 times')
    expect(host.prop('gives-up-at', 'text')).toBe('gives up at 21 min')
    expect(host.prop('failing-text', 'text')).toContain('Whatever is down for 15 min is back before the last try.')
    await host.select('sentence', 'wait')
    await host.press('wait-60000')
    await host.select('sentence', 'order')
    expect(has(host, 'order-to')).toBe(true)
    await host.press('order-to')
    expect(host.prop('changes-count', 'text')).toBe('3 changes')
    await host.press('diff-toggle')
    expect(host.prop('diff', 'before')).toEqual([RULES])
  })

  it('are saved whole, say what they don’t change, and have a way back', async () => {
    const w = world()
    let undo: (v: boolean) => void = () => undefined
    await rules(w, { ui: { toast: () => new Promise((r) => (undo = r)) } })
    await host.select('sentence', 'wait')
    await host.press('wait-60000')
    await host.press('save')
    await host.settle()
    expect(w.defined).toEqual([{ queue: 'emails', config: { ...RULES, backoff_ms: 60_000 } }])
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Saved. The 312 that wait keep their old wait', action: 'Undo' })
    expect(host.prop('changes-count', 'text')).toBe('No change yet')
    expect(host.prop('save', 'enabled')).toBe(false)
    undo(true)
    await host.settle()
    expect(w.defined.at(-1)).toEqual({ queue: 'emails', config: RULES })
    expect(read(host, 'sentence')).toContain('wait 10 s')
  })

  it('that were not saved stay on the screen', async () => {
    await rules(world({ broken: { 'queue::define': new HostError('x', 'read-only') } }))
    await host.slide('tries', [6, 7])
    await host.press('save')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t save the rules: read-only')
    expect(host.prop('changes-count', 'text')).toBe('1 change')
    await host.press('discard')
    expect(read(host, 'sentence')).toContain('Try 5 times')
  })

  it('changed by someone else are followed, unless touched', async () => {
    const w = world()
    await rules(w)
    w.queues[0].config = { ...RULES, max_retries: 9 }
    await host.tick(6000)
    expect(read(host, 'sentence')).toContain('Try 10 times')
    await host.slide('tries', 3)
    w.queues[0].config = { ...RULES, max_retries: 6 }
    await host.tick(6000)
    expect(read(host, 'sentence')).toContain('Try 3 times')
  })

  it('of a topic are not here', async () => {
    await open('rules', { queue: 'thumbnails' })
    expect(host.prop('no-rules', 'text')).toBe(
      'thumbnails is a topic: its rules are in the code of whoever listens to it.',
    )
  })
})

describe('all of them', () => {
  it('opens on the longest wait, and a tap brings another up', async () => {
    await open('all', {})
    expect(read(host, 'alert')).toBe('44 messages gave up, 41 in emails')
    expect([host.prop('top-title', 'text'), host.prop('top-wait', 'text')]).toEqual(['LONGEST WAIT NOW', '9'])
    await host.press('queue-thumbnails')
    expect(host.prop('top-name', 'text')).toBe('thumbnails')
    expect([host.prop('top-title', 'text'), host.prop('top-wait', 'text')]).toEqual(['WAIT NOW, THUMBNAILS', 'none'])
    await host.press('top-open')
    expect(host.deck.at(-1)).toMatchObject({ name: 'queue', params: { queue: 'thumbnails' } })
  })

  it('finds one by name', async () => {
    await open('all', {})
    await host.press('search')
    await host.type('search-field', 'ORD')
    expect(host.prop('others-title', 'text')).toBe('1 FOUND')
    await host.press('queue-orders.created')
    expect(host.deck.at(-1)).toMatchObject({ params: { queue: 'orders.created' } })
    await host.back()
    await host.type('search-field', 'zzz')
    expect(read(host, 'none-found')).toBe('No queue called zzz\nThere are 7 on this engine.')
  })

  it('has the ones inside other workers after them, and finds those too', async () => {
    await open('all', {}, inside())
    expect(host.prop('others-title', 'text')).toBe('THE OTHER 6')
    await host.press('insiders')
    await host.press('inside-harness-turn')
    expect(host.prop('top-name', 'text')).toBe('harness-turn')
    await host.press('search')
    await host.type('search-field', 'harness')
    expect(host.prop('others-title', 'text')).toBe('2 FOUND')
    expect(has(host, 'insiders')).toBe(false)
    await host.type('search-field', 'zzz')
    expect(read(host, 'none-found')).toBe('No queue called zzz\nThere are 10 on this engine.')
  })

  it('on a computer has them under one line, on the same scale once it is open', async () => {
    host = await app(inside(), { env: { windowClass: 'wide', width: 1360, height: 840 } })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('7 queues · live · 8,419 done and 41 gave up since 12:38')
    expect(host.findAll({ type: 'Chart' })).toHaveLength(7)
    const alone = host.prop('pace-emails', 'max')
    for (let i = 0; i < 7; i++) await host.shortcut('arrowdown')
    expect(host.prop('panel-name', 'text')).toBe('webhooks.out')
    await host.press('insiders')
    const charts = host.findAll({ type: 'Chart' })
    expect(charts).toHaveLength(10)
    expect(new Set(charts.map((c) => c.props?.max)).size).toBe(1)
    expect(host.prop('pace-emails', 'max')).not.toBe(alone)
    await host.shortcut('arrowdown')
    expect(host.prop('panel-name', 'text')).toBe('harness-session-deletion')
    await host.press('insiders')
    expect(host.findAll({ type: 'Chart' })).toHaveLength(7)
    expect(host.prop('panel-name', 'text')).toBe('harness-session-deletion')
    await host.type('search-field', 'memory')
    expect(has(host, 'desk-memory-extraction')).toBe(true)
  })

  describe('beside a queue whose function nobody runs', () => {
    const wide = (width = 1360) => ({ env: { windowClass: 'wide' as const, width, height: 840 } })
    /** `thumbnails` with four that wait since long, their function missing for `gone` ms, and `dead` that gave up. */
    const away = (gone: number | null, dead = 0) => {
      const w = world()
      const missing = gone === null ? {} : { nobody_runs: ['media::shrink'], nobody_runs_since: NOW - gone }
      const row = { depth: 4, running: 0, recent: STILL(), dlq_depth: dead, ...missing }
      Object.assign(w.queues.find((q) => q.name === 'thumbnails') as object, row)
      if (dead) w.dead.thumbnails = STOCK.slice(0, dead)
      return w
    }
    const badge = (what: 'still' | 'dead', name = 'thumbnails') => {
      const { visible, text, variant } = host.find(`desk-${name}-${what}`).props ?? {}
      return visible === false ? null : [text, variant]
    }
    const under = () => [host.prop('desk-thumbnails', 'subtitle'), host.prop('desk-thumbnails', 'subtitleTone')]
    const strong = () =>
      (host.prop('panel-headline', 'parts') as (string | { text: string })[]).flatMap((p) =>
        typeof p === 'string' ? [] : p.text,
      )

    it('says it quietly for a minute, then as loudly as what gave up', async () => {
      host = await app(away(2_000), wide())
      await host.press('desk-thumbnails')
      expect([badge('still'), badge('dead')]).toEqual([null, null])
      expect(under()).toEqual(['nobody runs media::shrink now', undefined])
      expect(read(host, 'panel-headline')).toBe('4 wait, and nobody runs media::shrink now.')
      expect(strong()).toEqual(['4 wait,'])

      await host.tick(MINUTE)
      await host.settle()
      expect([badge('still'), badge('dead')]).toEqual([['stands still', 'warn'], null])
      expect(under()).toEqual(['nobody runs media::shrink now', 'secondary'])
      expect(read(host, 'panel-headline')).toBe('4 wait, and nobody runs media::shrink now.')
      expect(strong()).toEqual(['nobody runs media::shrink'])
      // The others are as they were.
      expect([badge('still', 'emails'), badge('dead', 'emails')]).toEqual([null, ['41 gave up', 'alert']])
      expect(read(host, 'desk-search.index')).toContain('nothing gave up')
    })

    it('has both badges when some gave up too', async () => {
      host = await app(away(5 * MINUTE, 3), wide())
      expect([badge('still'), badge('dead')]).toEqual([
        ['stands still', 'warn'],
        ['3 gave up', 'alert'],
      ])
      expect(under()).toEqual(['nobody runs media::shrink now', 'secondary'])
    })

    it('says that it stands still with its worker there too', async () => {
      host = await app(away(null), wide())
      expect(badge('still')).toEqual(['stands still', 'warn'])
      expect(under()).toEqual(['nothing gave up', undefined])
    })

    it.each([640, 711, 754, 800, 940])('%i dp wide says it under the name, the graver first', async (width) => {
      host = await app(away(2_000), wide(width))
      expect(under()).toEqual(['nobody runs media::shrink now', undefined])
      await host.tick(MINUTE)
      await host.settle()
      expect([badge('still'), badge('dead')]).toEqual([null, null])
      expect(under()).toEqual(['stands still: nobody runs media::shrink now', 'warning'])
      host.dispose()
      host = await app(away(5 * MINUTE, 3), wide(width))
      expect([badge('still'), badge('dead')]).toEqual([null, null])
      expect(under()).toEqual(['stands still, 3 gave up', 'danger'])
      host.dispose()
      host = await app(away(null), wide(width))
      expect(under()).toEqual(['stands still', 'warning'])
    })
  })

  it('more than a thousand that wait are one number', async () => {
    const w = world()
    Object.assign(w.queues.find((q) => q.name === 'thumbnails') as object, { depth: 1204 })
    host = await app(w, { env: { windowClass: 'wide', width: 1360, height: 840 } })
    await host.press('desk-thumbnails')
    expect(read(host, 'panel-headline')).toMatch(/^1,204 wait/)
    host.dispose()
    await open('all', {}, w)
    expect(host.prop('top-name', 'text')).toBe('thumbnails')
    expect(read(host, 'top')).toContain('1,204 wait')
  })

  it('more than a thousand in one stretch of the chart are one number too', async () => {
    const w = world()
    const r = w.queues[0].recent as { arrived: number[]; done: number[] }
    Object.assign(r, { arrived: r.arrived.map(() => 1204), done: r.done.map(() => 1310) })
    await open('queue', { queue: 'emails' }, w)
    await host.select('pace-emails', 7)
    expect(host.prop('last-minutes-aside', 'text')).toBe('14:22:56, 1,204 arrived, 1,310 done')
    host.dispose()
    host = await app(w, { env: { windowClass: 'wide', width: 1360, height: 840 } })
    await host.select('pace-emails', 7)
    expect(read(host, 'desk-emails')).toContain('1,204 arrived\n1,310 done')
  })

  it('a burst is cut short and said, and a young worker counts from its first moment', async () => {
    const w = world()
    for (const q of w.queues) {
      const r = q.recent as { arrived: number[]; done: number[]; gave_up: number[] }
      for (const key of ['arrived', 'done', 'gave_up'] as const) r[key] = r[key].slice(-12)
    }
    ;(w.queues[0].recent as { arrived: number[] }).arrived[3] = 130
    host = await app(w, { env: { windowClass: 'wide', width: 1360, height: 840 } })
    expect(host.prop('desk-since', 'text')).toBe('counted since 14:24')
    const { series, max, tones } = host.find('pace-emails').props as {
      series: number[][]
      max: number
      tones: (string | null)[][]
    }
    expect(series[0]).toHaveLength(12)
    expect(series[0][3]).toBe(130)
    expect(max).toBeLessThan(20)
    expect(tones[0].map((t, i) => (t === 'attention' ? i : -1)).filter((i) => i >= 0)).toEqual([3])
    expect(host.prop('cut', 'text')).toBe('The amber bar is cut short: 130 arrived in emails at 14:25:16.')
  })

  it('on a computer is one table on one scale, with a picked one beside it', async () => {
    host = await app(world(), { env: { windowClass: 'wide', width: 1360, height: 840 } })
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('7 queues · live · 8,419 done and 41 gave up since 12:38')
    expect(host.prop('panel-name', 'text')).toBe('emails')
    // One scale: they end at the same height above their line, and one message is as tall in each.
    const charts = host.findAll({ type: 'Chart' })
    expect(charts).toHaveLength(7)
    expect(new Set(charts.map((c) => c.props?.max)).size).toBe(1)
    const one = charts.map((c) => {
      const [, down] = c.props?.series as number[][]
      return (c.props?.height as number) / (Number(c.props?.max) + Math.max(...down))
    })
    expect(Math.max(...one) - Math.min(...one)).toBeLessThan(0.1)
    expect(host.prop('desk-since', 'text')).toBe('last 5 min')
    expect(has(host, 'cut')).toBe(false)
    await host.select('pace-emails', 7)
    expect(host.prop('desk-rate-title', 'text')).toBe('14:22:56')
    expect(read(host, 'desk-thumbnails')).toMatch(/\d arrived\n\d done/)
    await host.shortcut('arrowdown')
    expect(host.prop('panel-name', 'text')).toBe('inventory.sync')
    await host.shortcut('enter')
    expect(host.deck.at(-1)).toMatchObject({ name: 'gave-up', params: { queue: 'inventory.sync' } })
    await host.back()
    await host.press('desk-emails')
    await host.press('back-emails')
    await host.press('put-back-go')
    await host.tick(100)
    expect(ids('queue::redrive-messages')).toHaveLength(35)
  })

  // An unfolded phone and an upright tablet are wide windows too: 720 dp, less the rail.
  it.each(
    [640, 711, 754, 800, 940, 1000, 1080, 1114, 1180, 1360].flatMap((width) => [
      { width, still: false },
      { width, still: true },
    ]),
  )('$width dp wide leaves room for the names, one that stands still: $still', async ({ width, still }) => {
    const w = world()
    if (still) {
      const away = {
        depth: 4,
        running: 0,
        recent: STILL(),
        nobody_runs: ['mailer::send'],
        nobody_runs_since: NOW - 90_000,
      }
      Object.assign(w.queues.find((q) => q.name === 'emails') as object, away)
    }
    host = await app(w, { env: { windowClass: 'wide', width, height: 820 } })
    const wide = (target: Parameters<TestHost['prop']>[0]) => Number(host.prop(target, 'width'))
    const shown = (id: string) => host.findAll(id).some((n) => n.props?.visible !== false)
    const cells = ['desk-wait-title', 'desk-line-title', 'desk-rate-title'].filter((id) => shown(id))
    const badge = (shown('desk-emails-dead') ? 92 : 0) + (shown('desk-emails-still') ? 92 : 0)
    const chart = host.findAll('pace-emails').length ? Number(host.prop('pace-emails', 'width')) + 12 : 0
    const taken = cells.reduce((sum, id) => sum + wide(id) + 12, badge + chart)
    // `payments.captured`, in the row's face, with the stroke and the row's own padding.
    expect(width - wide('desk-panel') - taken - 60).toBeGreaterThanOrEqual(130)
    expect(shown('desk-wait-title')).toBe(true)
    // What gave up is said in the row at any width.
    expect(badge ? read(host, 'desk-emails') : host.prop('desk-emails', 'subtitle')).toContain('41 gave up')
  })

  // A Row centres what is shorter than it, and on Android a Scroll is only as tall as what it holds.
  it.each([
    ['root', 'desk', 'desk-panel'],
    ['gave-up', 'triage-panel'],
  ])('%s has its columns from the top, however short', async (page, ...columns) => {
    host = await app(world(), { stay: true, env: { windowClass: 'wide', width: 816, height: 820 } })
    await host.mount(page, page === 'root' ? {} : { queue: 'emails' })
    await host.settle()
    const beside = host.findAll({ type: 'Row' }).filter((r) => r.slots?.children?.some((c) => c.type === 'Scroll'))
    expect(beside.map((r) => r.props?.align)).toEqual(['stretch'])
    const tags = beside[0].slots?.children?.map((c) => c.props?.testTag)
    expect(tags).toEqual(expect.arrayContaining(columns))
    // None goes its own way.
    expect(beside[0].slots?.children?.filter((c) => c.props?.alignSelf || c.props?.height)).toEqual([])
  })

  it('without room for the charts leaves them out', async () => {
    host = await app(world(), { env: { windowClass: 'wide', width: 800, height: 600 } })
    expect(host.findAll('pace-emails')).toEqual([])
    expect(host.prop('desk-emails', 'title')).toBe('emails')
  })
})

describe('one by hand', () => {
  it('goes to a topic, and says why not to a queue with rules', async () => {
    await open('send', {})
    expect(has(host, 'topic-emails')).toBe(false)
    expect(host.prop('not-named', 'text')).toBe(
      'emails takes messages from code only: a worker calls a function through it.',
    )
    await host.press('topic-inventory.sync')
    expect(host.prop({ type: 'Page' }, 'subtitle')).toBe('inventory.sync')
    expect(host.prop('send-fields', 'value')).toBeTruthy()
  })

  it('goes to a topic nobody listens to yet, by name', async () => {
    const w = only([])
    await open('send', {}, w)
    expect(read(host, 'no-topics')).toContain('No topic is known here')
    await host.type('topic-name', 'orders.refunded')
    await host.submit('topic-name')
    await host.type('send-json', '{"order":4790}')
    await host.press('send-go')
    await host.settle()
    expect(w.published).toEqual([{ topic: 'orders.refunded', data: { order: 4790 } }])
    expect(read(host, 'sent-steps')).toBe('Sent: To everyone who listens. | 14:26:48')
  })
})
