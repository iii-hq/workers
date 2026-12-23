/** Many messages that are all different, and long ones: the app has 250 ms for a step, and is stopped for good past it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { BUSY, LETTERS, NOW, STOCK } from './data'
import { app, called, has, idsOf, only, pass, read, type World } from './fake'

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
    ['90 emails of 20 KB', 90, (i: number) => ({ to: `p${i}@acme.example`, subject: `Order ${i}`, html: html(i) })],
  ])('opens with %s', async (_, n, data) => {
    host = await app(many(n, data))
    expect(read(host, 'headline')).toContain(`${n} messages gave up`)
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(rows()).toBe(n)
    await host.press('search')
    await host.type('search-field', n === 300 ? hex(7, 24) : 'order 89')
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

describe('more than can be compared', () => {
  it('says so where the odd one would be, and only then', async () => {
    const long = (i: number) =>
      Object.fromEntries([1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((k) => [`to${k}`, `${'x'.repeat(300)}${i}@acme.example`]))
    host = await app(many(120, long), { stay: true })
    const page = await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(has(host, 'odd')).toBe(false)
    expect(has(host, 'not-compared')).toBe(true)
    expect(host.prop('not-compared', 'text')).toBe('Too much to compare here')
    await host.unmount(page)
    host.dispose()
    host = await app(many(120, long), { stay: true, env: { windowClass: 'wide', width: 1440, height: 900 } })
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(has(host, 'not-compared')).toBe(true)
    expect(host.prop('not-compared', 'text')).toBe('Too much to compare here')
    host.dispose()
    host = await app(many(120, webhook), { stay: true })
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(has(host, 'not-compared')).toBe(false)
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

  it('a search over a full list is made in parts, and no button acts before it is done', async () => {
    host = await app(
      many(120, (i) => ({ to: `p${i}@acme.example`, html: html(i) })),
      { stay: true },
    )
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    await host.press('search')
    const inner = host as unknown as { _turn: () => void }
    const turn = inner._turn.bind(host)
    const waits: unknown[] = []
    inner._turn = () => {
      turn()
      if (has(host, 'put-back')) waits.push(host.prop('put-back', 'enabled'))
    }
    await host.type('search-field', 'p7@acme')
    expect(waits.filter((enabled) => enabled === false).length).toBeGreaterThan(4)
    expect(waits.at(-1)).not.toBe(false)
    expect(rows()).toBe(1)
    expect(host.prop('put-back', 'text')).toBe('Put back 1')
  })

  it('a filter over a part of the queue is about what it shows, never about the rest', async () => {
    host = await app(
      many(420, (i) => ({ ...webhook(i), template: 'receipt' })),
      { stay: true, ui: { confirm: () => true } },
    )
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    expect(host.prop('put-back', 'text')).toBe('Put back 420')
    await host.press('search')
    await host.type('search-field', 'receipt')
    expect(rows()).toBe(300)
    expect(host.prop('put-back', 'text')).toBe('Put back 300')
    await host.press('put-back')
    await host.settle()
    expect(called(host, 'queue::redrive')).toEqual([])
  })

  it('stops at a few megabytes, and says how many these are', async () => {
    host = await app(many(120, (i) => ({ to: `p${i}@acme.example`, html: html(i).repeat(3) })))
    const asked = called(host, 'queue::dead').map((p) => Number(p.max_bytes))
    expect(Math.max(...asked)).toBeLessThanOrEqual(500_000)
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

describe('the list again', () => {
  /** The readings that brought what the messages hold. */
  const read300 = () =>
    ['queue::dead', 'queue::find'].flatMap((fn) => called(host, fn)).filter((p) => p.payloads !== false)
  /** RabbitMQ counts nothing of what was handled or gave up. */
  const rabbit = (n: number): World => {
    const w = many(n, webhook)
    w.adapter = 'rabbitmq'
    w.can = { dead: true, totals: false, waiting: false, replace: true }
    Object.assign(w.queues[0], { failed: null, delivered: null })
    return w
  }

  it('on RabbitMQ reads what the new one holds, and no other', async () => {
    const w = rabbit(120)
    host = await app(w)
    const before = read300().length
    w.dead.emails.push({ ...LETTERS[0], id: 'new', error: BUSY })
    w.queues[0].dlq_depth = 121
    await host.tick(6000)
    expect(read300().slice(before)).toMatchObject([{ topic: 'emails', message_ids: ['new'], shorten: true }])
    expect(read(host, 'headline')).toContain('121 messages gave up')
  })

  // It looks through all that come before a page, each time.
  it('on RabbitMQ comes in one piece, the first time too', async () => {
    host = await app(rabbit(150))
    expect(called(host, 'queue::dead')).toMatchObject([{ limit: 300, shorten: true }])
    expect(called(host, 'queue::find')).toEqual([])
    expect(read(host, 'headline')).toContain('150 messages gave up')
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(has(host, 'partly')).toBe(false)
    expect(rows()).toBe(150)
    expect(host.prop('put-back', 'text')).toBe('Put back 150')
  })

  const asked = () => called(host, 'queue::dead').length + called(host, 'queue::find').length
  const ids = () => (host.find('letters').items as { id: string }[]).map((l) => l.id)

  it('on RabbitMQ stays as it is where another look has others, and never says that these are the first', async () => {
    const w = rabbit(10_500)
    w.quorum = true
    host = await app(w, { ui: { confirm: () => true } })
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    expect(host.prop('partly', 'text')).toBe('These are 300 of 10,500. The others show as these leave.')
    const [shown, before] = [ids(), asked()]
    expect(shown).toHaveLength(300)
    w.dead.emails.push({ ...LETTERS[0], id: 'new' })
    w.queues[0].dlq_depth = 10_501
    await host.tick(12_000)
    expect(host.prop('partly', 'text')).toBe('These are 300 of 10,501. The others show as these leave.')
    expect([ids(), asked()]).toEqual([shown, before])
    await host.press('throw')
    await host.tick(8000)
    expect(host.toasts.at(-1)?.text).toBe('300 thrown away')
    expect(ids()).toHaveLength(300)
    expect(ids().filter((id) => shown.includes(id))).toEqual([])
    expect(host.prop('partly', 'text')).toBe('These are 300 of 10,201. The others show as these leave.')
    // None was looked for one by one: they are behind ten thousand others.
    expect(called(host, 'queue::find')).toEqual([])
  })

  it('on RabbitMQ says which part it shows on the card and under the table too', async () => {
    host = await app(rabbit(10_500))
    await host.mount('home')
    await host.tick(1500)
    expect(host.prop('card-emails-text', 'text')).toContain('These are 300 of the 10,500.')
    host.dispose()
    host = await app(rabbit(10_500), { env: { windowClass: 'wide', width: 1360, height: 840 } })
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    expect(host.prop('footer-count', 'text')).toBe('300 of 10,500 messages')
    expect(host.prop('footer-part', 'text')).toBe('The others show as these leave')
  })

  it('on RabbitMQ has one time what is there two times, and is not read again for it', async () => {
    const w = rabbit(50)
    w.dead.emails.splice(20, 0, { ...w.dead.emails[10] })
    w.queues[0].dlq_depth = 51
    host = await app(w)
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    expect(ids()).toEqual(Array.from({ length: 50 }, (_, i) => `x${i}`))
    const before = asked()
    await host.tick(20_000)
    expect(asked()).toBe(before)
  })

  it('gets one that a search has no time for with the next page, and does not search again', async () => {
    const w = rabbit(120)
    host = await app(w)
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    w.reach = 60
    w.dead.emails.push({ ...LETTERS[0], id: 'new' })
    w.queues[0].dlq_depth = 121
    await host.tick(12_000)
    expect(ids()).toHaveLength(121)
    const before = asked()
    await host.tick(20_000)
    expect(asked()).toBe(before)
    expect(called(host, 'queue::find')).toMatchObject([{ message_ids: ['new'] }])
  })

  it('reads what none holds when some left by another hand, and the order stays', async () => {
    const w = many(120, webhook)
    host = await app(w)
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    const before = read300().length
    w.dead.emails = w.dead.emails.filter((_, i) => i % 3)
    w.queues[0].dlq_depth = 80
    await host.tick(6000)
    expect(read300()).toHaveLength(before)
    expect((host.find('letters').items as { id: string }[]).map((l) => l.id)).toEqual(w.dead.emails.map((l) => l.id))
  })

  it('reads again one that was changed, went back and gave up again', async () => {
    const w = many(12, webhook)
    host = await app(w)
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    const [first, ...rest] = w.dead.emails
    const payload = { ...(first.payload as Json), data: { ...webhook(0), url: 'https://acme.example/fixed' } }
    w.dead.emails = [...rest, { ...first, payload, failed_at: NOW + 5000, tries: [] }]
    w.queues[0].failed = Number(w.queues[0].failed) + 1
    await host.tick(6000)
    await host.press('search')
    await host.type('search-field', 'fixed')
    expect(rows()).toBe(1)
  })

  it('never shows again what was thrown away while it was being read', async () => {
    const w = many(20, webhook)
    host = await app(w, { stay: true, ui: { confirm: () => true } })
    await host.mount('gave-up', { queue: 'emails' })
    await host.tick(1500)
    // One more came, so the list is read. Each reading tells what was there when it began, 1.9 s before: another
    // one goes while it is on its way, and while each one after it is.
    w.late = 1900
    w.dead.emails.push({ ...LETTERS[0], id: 'new' })
    w.queues[0].dlq_depth = 21
    const n = 10
    const shown = () => (host.find('letters').items as { id: string }[]).map((l) => l.id)
    const back = new Set<string>()
    const look = async (ms: number, thrown: number) => {
      for (let t = 0; t < ms; t += 100) {
        await pass(host, w, 100)
        for (const id of shown()) if (Number(id.slice(1)) < thrown) back.add(id)
      }
    }
    for (let i = 0; i < n; i++) {
      const page = await host.mount('message', { queue: 'emails', id: `x${i}` })
      await host.press(host.findAll('throw').at(-1)?.id as number)
      await look(1300, i + 1)
      await host.unmount(page)
    }
    await look(10_000, n)
    expect([...back]).toEqual([])
    expect(shown()).toHaveLength(21 - n)
  })
})

describe('five queues where hundreds of messages hold as much as one may', () => {
  const NAMES = ['a', 'b', 'c', 'd', 'e']
  // This engine counts less for the same messages than a phone's: there they were past its 64 MiB.
  const memoryLimit = 12 << 20
  const lines = Array.from({ length: 660 }, (_, i) => ({ s: i, q: i % 9 }))
  // Two thousand values of one letter: many times their bytes.
  const codes = { codes: Array.from({ length: 1990 }, (_, i) => 'ABCDEFG'[i % 7]) }
  const five = (own = false, short = false): World => {
    const w = only(['inventory.sync'])
    const [row] = w.queues
    w.queues = NAMES.map((name) => ({ ...row, name, dlq_depth: 300, failed: 300 }))
    w.dead = Object.fromEntries(
      NAMES.map((name) => [
        name,
        Array.from({ length: 300 }, (_, i) => {
          // Nineteen hundred fields, no two with one name: names are what takes most.
          const payload = own
            ? Object.fromEntries(lines.concat(lines, lines.slice(0, 580)).map((_, k) => [`${name}${i}_${k}`, k]))
            : { warehouse: `${name}-${i}`, ...(short ? codes : { rows: lines }) }
          const size_bytes = JSON.stringify(payload).length
          return { ...STOCK[0], id: `${name}${i}`, sent_at: NOW - (300 - i) * 1000, payload, size_bytes }
        }),
      ]),
    )
    return w
  }
  const has300 = () => {
    expect(has(host, 'letters')).toBe(true)
    expect(host.prop('put-back', 'text')).toBe('Put back 300')
    return rows()
  }

  it('shares its room among the ones on the screen', async () => {
    host = await app(five(), { memoryLimit })
    for (const name of NAMES) expect(read(host, `card-${name}`)).toContain('300 gave up')
    // One by itself has all the room, and shows more.
    await host.mount('gave-up', { queue: 'c' })
    await host.tick(6000)
    expect(has300()).toBeGreaterThan(60)
  })

  it('has room for messages whose fields all have names of their own', async () => {
    host = await app(five(true), { stay: true, memoryLimit })
    for (const name of NAMES) {
      const page = await host.mount('gave-up', { queue: name })
      await host.tick(6000)
      expect(has300()).toBeGreaterThan(5)
      expect(host.prop('not-compared', 'text')).toBe('Too much to compare here')
      expect(has(host, 'not-compared')).toBe(true)
      await host.unmount(page)
    }
  })

  it('has room for messages of many small values', async () => {
    host = await app(five(false, true), { stay: true, memoryLimit: 8 << 20 })
    for (const name of NAMES) {
      const page = await host.mount('gave-up', { queue: name })
      await host.tick(6000)
      expect(has300()).toBeGreaterThan(5)
      await host.unmount(page)
    }
  })

  it('forgets the ones that are not on the screen for the one that is', async () => {
    host = await app(five(), { stay: true, memoryLimit })
    for (const name of [...NAMES, 'a']) {
      const page = await host.mount('gave-up', { queue: name })
      await host.tick(6000)
      expect(has300()).toBeGreaterThan(60)
      await host.unmount(page)
    }
  })
})

describe('one message that holds a lot', () => {
  const rowsOf = (n: number) =>
    Array.from({ length: n }, (_, i) => ({ sku: `SKU-${i}`, warehouse: 'lisbon', quantity: i % 90 }))
  /** Twelve emails, the first with `data` more in it. */
  const heavy = (data: Json, more: Partial<World> = {}): World => {
    const w = only(['emails'], more)
    const payload = { ...(LETTERS[0].payload as Json), data: { to: 'mira@acme.example', ...data } }
    const big = { ...LETTERS[0], id: 'big', payload, size_bytes: JSON.stringify(payload).length }
    w.dead.emails = [big, ...LETTERS.slice(1, 12)]
    w.queues[0].dlq_depth = 12
    return w
  }
  const wide = { windowClass: 'wide' as const, width: 1440, height: 900 }
  const arrives = async (w: World) => {
    w.dead.emails.push({ ...LETTERS[20], id: 'new' })
    Object.assign(w.queues[0], { dlq_depth: 13, failed: Number(w.queues[0].failed) + 1 })
    await host.tick(6000)
  }

  it.each([
    ['3,000 rows', 3000],
    ['10,000 rows', 10_000],
    ['80,000 rows', 80_000],
  ])('opens with %s, is fixed, and another one gives up', async (said, n) => {
    const w = heavy({ rows: rowsOf(n) })
    host = await app(w, { stay: true })
    await host.mount('message', { queue: 'emails', id: 'big' })
    await host.settle()
    expect(host.prop({ type: 'Page' }, 'title')).toBe('mira@acme.example')
    expect(read(host, 'cut-rows')).toContain(`rows\nThe first 200 of ${said}`)
    const text = String(host.prop('cut-rows-text', 'text'))
    expect(text.split('\n')).toHaveLength(202)
    expect(text).toContain('{"sku":"SKU-199","warehouse":"lisbon","quantity":19}')
    expect(host.prop('inside-fields', 'value')).toEqual([{ to: 'mira@acme.example' }])
    for (const button of ['throw', 'fix', 'put-back']) expect(has(host, button)).toBe(true)
    await host.press('fix')
    await host.edit('inside-fields', ['to'], 'mira@acme.shop.example')
    await arrives(w)
    await host.press('put-back')
    await host.settle()
    // Only the change goes: the worker has the rows.
    expect(called(host, 'queue::replace')).toEqual([
      { queue: 'emails', message_id: 'big', changes: [{ path: ['to'], value: 'mira@acme.shop.example' }] },
    ])
  })

  it('opens by itself beside the table, and stays as it is when another one gives up', async () => {
    const w = heavy({ rows: rowsOf(10_000) })
    host = await app(w, { stay: true, env: wide })
    await host.mount('gave-up', { queue: 'emails', id: 'big' })
    await host.settle()
    expect(host.prop('letters', 'selected')).toBe('big')
    expect(read(host, 'cut-rows')).toContain('The first 200 of 10,000 rows')
    const sent = () => host.messages.filter((m) => m.includes('SKU-199')).length
    expect(sent()).toBe(1)
    await arrives(w)
    expect(rows()).toBe(13)
    // What did not change is neither arranged nor sent again.
    expect(sent()).toBe(1)
  })

  it('is asked for short wherever what is inside is read', async () => {
    const w = heavy({ rows: rowsOf(3000) })
    w.can.waiting = true
    w.line.emails = [{ id: 'again', sent_at: NOW, tries: 1, next_at: NOW + 9000, payload: w.dead.emails[0].payload }]
    host = await app(w)
    await host.mount('queue', { queue: 'emails' })
    await host.settle()
    const whole = ['queue::dead', 'queue::waiting']
      .flatMap((fn) => called(host, fn))
      .filter((p) => (p.payloads === undefined ? 'topic' in p : p.payloads))
    expect(whole.length).toBeGreaterThan(1)
    expect(whole.filter((p) => p.shorten !== true)).toEqual([])
  })

  it('says of a list or a text by itself how much of it shows, with nothing to fix', async () => {
    const w = only(['inventory.sync'])
    w.dead['inventory.sync'] = [
      { ...STOCK[0], id: 'list', payload: rowsOf(5000) },
      { ...STOCK[0], id: 'text', payload: 'a long day '.repeat(9000) },
    ]
    w.queues[0].dlq_depth = 2
    host = await app(w, { stay: true })
    const list = await host.mount('message', { queue: 'inventory.sync', id: 'list' })
    await host.settle()
    expect(read(host, 'cut')).toContain('The first 200 of 5,000 rows')
    expect(has(host, 'fix')).toBe(false)
    expect(has(host, 'inside-as')).toBe(false)
    expect(has(host, 'put-back')).toBe(true)
    await host.unmount(list)
    await host.mount('message', { queue: 'inventory.sync', id: 'text' })
    await host.settle()
    expect(read(host, 'cut')).toContain('The first 60,000 of 99,000 characters')
  })

  it('says that the search and a copy have only its start', async () => {
    host = await app(heavy({ rows: rowsOf(5000) }))
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    await host.press('search')
    await host.type('search-field', 'SKU-150')
    expect(rows()).toBe(1)
    expect(host.prop('searched-part', 'text')).toBe(
      'One message is too long to search whole: only its start was looked at.',
    )
    await host.type('search-field', 'SKU-4000')
    expect(read(host, 'nothing-found')).toContain('only its start was looked at')
    await host.press('search')
    expect(has(host, 'searched-part')).toBe(false)
    await host.mount('message', { queue: 'emails', id: 'big' })
    await host.settle()
    await host.press('copy')
    expect(host.toasts.at(-1)?.text).toBe('Copied the part that shows here')
  })

  it('is not taken as the example of what to send', async () => {
    const w = only(['inventory.sync'])
    w.dead['inventory.sync'] = [{ ...STOCK[0], id: 'big', payload: { warehouse: 'lisbon', rows: rowsOf(5000) } }]
    w.queues[0].dlq_depth = 1
    host = await app(w)
    await host.mount('send', { topic: 'inventory.sync' })
    await host.settle()
    expect(has(host, 'send-fields')).toBe(false)
    expect(host.prop('send-json', 'value') ?? '').toBe('')
  })
})
