/** The first page: what gave up, what to do about it, and the rest in a few lines. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { MINUTE } from '../src/model/time'
import { LETTERS, LETTERS_OF, NOW, old, queues, RULES, STILL, STOCK } from './data'
import { app, called, has, idsOf, inside, letAlone, only, read, takeAway, world } from './fake'

let host: TestHost
afterEach(() => {
  expect(host.exceptions).toEqual([])
  expect(host.violations).toEqual([])
})
const ids = (fn: string) => idsOf(host, fn)

describe('what needs you', () => {
  it('names each queue where some gave up, the quickest to settle first', async () => {
    host = await app(world())
    expect(read(host, 'headline')).toBe('44 messages gave up in 2 queues. The rest is moving.')
    const said = read(host)
    expect(said.indexOf('card-inventory.sync')).toBe(-1)
    expect(said.indexOf('inventory.sync')).toBeLessThan(said.indexOf('emails'))
    expect(read(host, 'card-inventory.sync')).toContain('guarulhos\ncampinas\nrecife')
    expect(host.prop('card-inventory.sync-text', 'text')).toBe(
      'Sent at 11:30, 3 tries each. Since 12:38, 21 others went through, so it works again.',
    )
    expect(host.prop('card-emails-text', 'text')).toBe(
      'Sent from 13:11 to 13:41, 5 tries each. The 6 password-reset ones have expired.',
    )
    expect(host.prop('kinds-emails', 'values')).toEqual([25, 10, 6])
    expect(read(host, 'said-emails')).toContain('40 of 41 said\n421 4.7.0 too many connections')
    // Reading it changes nothing.
    expect(
      new Set(host.requests.filter((r) => r.method === 'call').map((r) => r.args.fn ?? r.args.functionId)),
    ).toEqual(new Set(['queue::overview', 'queue::dead']))
  })

  it('says the rest in two lines, and each queue on a tap', async () => {
    host = await app(world())
    expect(read(host, 'rest')).toContain('8,419 done since 12:38')
    expect(read(host, 'line-emails')).toBe('emails is catching up\n312 wait, 27 fewer each minute\nclear at 14:38')
    expect(host.prop('others', 'title')).toBe('5 queues move, no wait')
    expect(has(host, 'other-thumbnails')).toBe(false)
    await host.press('others')
    expect(read(host, 'other-thumbnails')).toBe('thumbnails\nNo wait · 22 a minute')
    await host.press('other-thumbnails')
    expect(host.deck.at(-1)).toMatchObject({ name: 'queue', params: { queue: 'thumbnails' } })
  })

  it('in a worker’s first half minute what waits is said, and the pace is not made up', async () => {
    const w = world()
    for (const q of w.queues) {
      const r = q.recent as { arrived: number[]; done: number[]; gave_up: number[] }
      for (const key of ['arrived', 'done', 'gave_up'] as const) r[key] = r[key].slice(-2)
    }
    host = await app(w)
    expect(read(host, 'line-emails')).toBe('emails has a line\n312 wait')
    expect(host.prop('others', 'title')).toBe('5 queues have no wait')
  })

  it('says that nothing needs you', async () => {
    host = await app(only(['thumbnails', 'search.index']))
    expect(read(host, 'headline')).toBe('Nothing needs you. All 2 queues are moving.')
    expect(read(host, 'rest')).toContain('THE QUEUES')
  })

  it('does not call moving what stands still', async () => {
    const w = only(['emails', 'thumbnails'])
    w.queues[0] = {
      ...w.queues[0],
      dlq_depth: 0,
      recent: { ...(queues()[0].recent as object), done: Array(30).fill(0) },
    }
    host = await app(w)
    expect(read(host, 'headline')).toBe('emails stands still. Nothing gave up.')
    expect(read(host, 'line-emails')).toContain('312 wait, 5 run, none done in the last 5 min')
  })

  it('from a worker that kept no error says nothing of it', async () => {
    host = await app(world({ dead: { emails: LETTERS.map(old), 'inventory.sync': STOCK.map(old) } }))
    expect(has(host, 'said-emails')).toBe(false)
    expect(host.prop('card-emails-text', 'text')).toContain('Sent from 13:11 to 13:41')
  })
})

describe('a queue with few', () => {
  it('tries one, tells what became of it, then puts back the rest', async () => {
    host = await app(world({ fate: 'running' }))
    await host.press('try-inventory.sync')
    await host.settle()
    expect(ids('queue::redrive-messages')).toEqual(['s-1'])
    await host.tick(800)
    expect(host.prop('card-inventory.sync-text', 'text')).toBe('guarulhos is on its way.')
    expect(host.prop('try-inventory.sync', 'loading')).toBe(true)
    expect(read(host, 'names-inventory.sync')).toBe('guarulhos\ncampinas\nrecife')
  })

  it('says that it was handled, and in how long at most', async () => {
    host = await app(world())
    await host.press('try-inventory.sync')
    await host.tick(1100)
    expect(host.prop('card-inventory.sync-text', 'text')).toMatch(
      /^guarulhos was handled in under [12] s\. The other 2 can go\.$/,
    )
    expect(host.prop('back-inventory.sync', 'text')).toBe('Put back the other 2')
    await host.press('back-inventory.sync')
    await host.settle()
    expect(ids('queue::redrive-messages')).toEqual(['s-1', 's-2', 's-3'])
    await host.tick(100)
    expect(has(host, 'card-inventory.sync')).toBe(false)
    expect(read(host, 'headline')).toContain('41 messages gave up in 1 queue')
  })

  it('says that it failed once more, and when the next try is', async () => {
    host = await app(world({ fate: 'again' }))
    await host.press('try-inventory.sync')
    await host.tick(1100)
    expect(host.prop('card-inventory.sync-text', 'text')).toMatch(
      /^guarulhos failed once more\. It is tried again at 14:26:5\d\.$/,
    )
  })

  it('says why one could not go back, and keeps it', async () => {
    const w = world({ broken: { 'queue::redrive-messages': new HostError('queue_error', 'the store is read-only') } })
    host = await app(w)
    await host.press('try-inventory.sync')
    await host.settle()
    expect(host.toasts.at(-1)).toMatchObject({
      text: 'guarulhos didn’t go back: the store is read-only',
      kind: 'error',
    })
    expect(read(host, 'names-inventory.sync')).toBe('guarulhos\ncampinas\nrecife')
  })
})

describe('a queue with many', () => {
  const sheet = () => read(host, 'put-back-lines')

  it('says what will happen, leaves the expired out, and goes when the toast does', async () => {
    let undo: (tapped: boolean) => void = () => undefined
    host = await app(world(), { ui: { toast: () => new Promise((resolve) => (undo = resolve)) } })
    expect(host.prop('back-emails', 'text')).toBe('Put back 35')
    await host.press('back-emails')
    expect(sheet()).toBe(
      'They go to the end of the line, behind the 312 that wait now.\nThe last one leaves at about 14:36, at the 36 a minute it does now.\nEach one gets its 5 tries again.',
    )
    expect(host.prop('leave-expired', 'label')).toBe('Leave out 6 that expired')
    await host.press('put-back-go')
    await host.settle()
    expect(host.toasts.at(-1)).toMatchObject({ text: '35 messages go back in line', action: 'Undo' })
    // They leave the screen at once, and the engine when nobody took it back.
    expect(ids('queue::redrive-messages')).toEqual([])
    expect(read(host, 'headline')).toContain('9 messages gave up in 2 queues')
    undo(false)
    await host.tick(100)
    expect(ids('queue::redrive-messages')).toHaveLength(35)
    expect(host.prop('card-emails-text', 'text')).toBe('35 went back. Only the 6 that expired are left.')
    expect(host.prop('throw-emails', 'text')).toBe('Throw away 6')
  })

  it('comes back with Undo, and nothing was asked', async () => {
    host = await app(world(), { ui: { toast: () => true } })
    await host.press('back-emails')
    await host.press('put-back-go')
    await host.settle()
    expect(ids('queue::redrive-messages')).toEqual([])
    expect(read(host, 'headline')).toContain('44 messages')
  })

  it('goes at once when the app leaves the screen', async () => {
    host = await app(world(), { ui: { toast: () => new Promise(() => undefined) } })
    await host.press('back-emails')
    await host.press('put-back-go')
    await host.settle()
    await host.env({ visible: false })
    await host.settle()
    // All of them in the one call: the system may stop the app before a second one.
    expect(called(host, 'queue::redrive-messages')).toHaveLength(1)
    expect(ids('queue::redrive-messages')).toHaveLength(35)
  })

  it('takes the expired ones too when asked', async () => {
    host = await app(world())
    await host.press('back-emails')
    await host.toggle('leave-expired')
    expect(host.prop('put-back-go', 'text')).toBe('Put back 41')
    await host.press('put-back-go')
    await host.tick(100)
    expect(ids('queue::redrive-messages')).toHaveLength(41)
  })

  it('says that they did not go when the worker refuses, and keeps them', async () => {
    host = await app(world({ broken: { 'queue::redrive-messages': new HostError('queue_error', 'busy') } }))
    await host.press('back-emails')
    await host.press('put-back-go')
    await host.tick(100)
    expect(host.toasts.at(-1)?.text).toBe('They didn’t go back: busy')
    expect(host.prop('card-emails-dead', 'text')).toBe('41 gave up')
  })

  it('goes in one call, in the order they gave up in', async () => {
    host = await app(world())
    await host.press('back-emails')
    await host.press('put-back-go')
    await host.tick(100)
    const [call, ...others] = called(host, 'queue::redrive-messages')
    expect(others).toEqual([])
    const order = LETTERS.map((l) => l.id).filter((id) => (call.message_ids as unknown[]).includes(id))
    expect(call.message_ids).toEqual(order)
    expect(order).toHaveLength(35)
  })

  it('counts only the ones that were there', async () => {
    const w = world()
    host = await app(w)
    await host.press('back-emails')
    // Someone else puts the first two back while the sheet is open.
    takeAway(w, 'emails', [LETTERS[0].id, LETTERS[1].id])
    await host.press('put-back-go')
    await host.tick(100)
    expect(host.toasts.at(-1)?.text).toBe('33 went back, 2 were already gone')
    expect(host.prop('card-emails-text', 'text')).toBe('33 went back. Only the 6 that expired are left.')
  })

  it('says so when none was there any more', async () => {
    const w = world()
    host = await app(w)
    await host.press('back-emails')
    takeAway(
      w,
      'emails',
      LETTERS.map((l) => l.id),
    )
    await host.press('put-back-go')
    await host.tick(100)
    expect(host.toasts.at(-1)?.text).toBe('None of the 35 was there any more')
    expect(read(host)).not.toContain('went back')
  })

  it('asks before throwing away, and says how many', async () => {
    const w = only(['emails'])
    w.dead.emails = LETTERS_OF.emails.filter((l) => JSON.stringify(l).includes('expires_at'))
    w.queues[0].dlq_depth = 6
    let asked: unknown
    host = await app(w, {
      ui: {
        confirm: (args) => {
          asked = args
          return true
        },
      },
    })
    expect(host.prop('card-emails-text', 'text')).toBe('Sent from 13:14 to 13:40, 5 tries each. All 6 have expired.')
    await host.press('throw-emails')
    await host.tick(100)
    expect(asked).toMatchObject({ title: 'Throw away 6 messages?', confirm: 'Throw away 6', destructive: true })
    expect(ids('queue::discard-messages')).toHaveLength(6)
    expect(read(host, 'headline')).toContain('Nothing needs you.')
  })

  it('past what the app reads, puts back all of them in one call', async () => {
    const w = only(['emails'])
    w.dead.emails = Array.from({ length: 420 }, (_, i) => ({ ...LETTERS[i % 41], id: `x${i}` }))
    w.queues[0].dlq_depth = 420
    host = await app(w, { ui: { confirm: () => true } })
    expect(host.prop('card-emails-text', 'text')).toContain('These are the first 300.')
    expect(host.prop('back-emails', 'text')).toBe('Put back 420')
    await host.press('back-emails')
    await host.tick(100)
    expect(called(host, 'queue::redrive')).toEqual([{ queue: 'emails' }])
    expect(host.toasts.at(-1)?.text).toBe('420 messages went back in line')
  })
})

describe('where RabbitMQ lets nobody look for half an hour', () => {
  const SAID =
    'RabbitMQ takes no messages back here, so a look could lose one. The next look is in 30 min. Putting all back still works.'

  it('says so whole, and all can still go back', async () => {
    const w = letAlone(only(['emails', 'thumbnails']), 'emails')
    host = await app(w, { ui: { confirm: () => true } })
    expect(read(host, 'card-emails')).toContain(`Couldn’t read them: ${SAID}`)
    expect(has(host, 'reread-emails')).toBe(true)
    expect(host.prop('back-emails', 'text')).toBe('Put back all 41')
    await host.press('back-emails')
    await host.settle()
    expect(called(host, 'queue::redrive')).toEqual([{ queue: 'emails' }])
    expect(host.toasts.at(-1)?.text).toBe('41 messages went back in line')
  })

  it('on the page of what gave up too, with no count of none', async () => {
    host = await app(letAlone(world(), 'emails'), { stay: true, ui: { confirm: () => true } })
    await host.mount('gave-up', { queue: 'emails' })
    await host.settle()
    expect(read(host, 'none-read')).toContain(SAID)
    expect(read(host)).not.toContain('first 0')
    expect(host.prop('back-all', 'text')).toBe('Put back all 41')
    await host.press('back-all')
    await host.settle()
    expect(called(host, 'queue::redrive')).toEqual([{ queue: 'emails' }])
  })

  it('puts back all of the ones it read before, as none goes by itself', async () => {
    const w = only(['emails', 'inventory.sync'])
    host = await app(w, { stay: true, ui: { confirm: () => true } })
    await host.mount('gave-up', { queue: 'inventory.sync' })
    await host.settle()
    letAlone(w, 'inventory.sync')
    await host.press('put-back')
    await host.press('put-back-go')
    await host.settle()
    await host.tick(6000)
    await host.settle()
    expect(host.toasts.at(-1)?.text).toContain('RabbitMQ takes no messages back here')
    // They are still there to read, and the button does what can be done.
    expect(host.prop('put-back', 'text')).toBe('Put back 3')
    expect(read(host)).not.toContain('These are')
    await host.press('put-back')
    await host.settle()
    expect(called(host, 'queue::redrive')).toEqual([{ queue: 'inventory.sync' }])
  })

  it('another failure is said as before, with nothing but another try', async () => {
    const w = only(['emails'], { broken: { 'queue::dead': new HostError('queue_error', 'the disk is full') } })
    host = await app(w)
    expect(read(host, 'card-emails')).toContain('Couldn’t read them: the disk is full')
    expect(has(host, 'back-emails')).toBe(false)
  })
})

describe('without the engine, or without queues', () => {
  it('says why there is nothing to read, and tries again', async () => {
    const w = world({ broken: { 'queue::overview': new HostError('function_not_found', 'no such function') } })
    host = await app(w)
    expect(read(host, 'error')).toContain('Couldn’t read the queues\nno such function')
    w.broken = {}
    await host.press('retry')
    await host.settle()
    expect(read(host, 'headline')).toContain('44 messages')
  })

  it('keeps what it read, says it may be old, and offers nothing it can’t do', async () => {
    host = await app(world())
    await host.env({ online: false })
    expect(read(host, 'notice')).toBe('This may be out of date\nThe engine is not connected.')
    expect(host.prop('try-inventory.sync', 'enabled')).toBe(false)
    expect(host.prop('back-emails', 'enabled')).toBe(false)
  })

  it('says what Redis can’t tell', async () => {
    host = await app(
      world({ adapter: 'redis', queues: [], can: { dead: false, totals: false, waiting: false, replace: false } }),
    )
    expect(read(host, 'empty')).toContain('Redis keeps no queues')
    expect(called(host, 'queue::dead')).toEqual([])
  })

  it('on RabbitMQ says what it knows and no pace', async () => {
    const blank = { running: null, delivered: null, failed: null, recent: undefined }
    const [emails, stock] = queues()
    host = await app(
      world({
        adapter: 'rabbitmq',
        can: { dead: true, totals: false, waiting: false, replace: false },
        queues: [
          { ...emails, ...blank },
          { ...stock, ...blank, config: RULES },
        ],
      }),
    )
    expect(read(host, 'headline')).toContain('44 messages gave up in 2 queues')
    expect(host.prop('card-inventory.sync-text', 'text')).toBe('Sent at 11:30, 3 tries each.')
    await host.press('try-inventory.sync')
    await host.tick(1100)
    expect(host.prop('card-inventory.sync-text', 'text')).toBe(
      'guarulhos went back, and nothing here says what became of it. The other 2 are still here.',
    )
  })

  it('does not say that queues move when nothing was counted', async () => {
    const blank = { running: null, delivered: null, failed: null, recent: undefined }
    const [, stock, orders, payments] = queues()
    const topics = [stock, orders, payments].map((q) => ({ ...q, ...blank, depth: null, dlq_depth: null }))
    const w = world({
      adapter: 'rabbitmq',
      can: { dead: true, totals: false, waiting: false, replace: false },
      queues: topics,
      dead: {},
    })
    host = await app(w)
    expect(read(host, 'headline')).toBe(
      'RabbitMQ doesn’t say what gave up. RabbitMQ doesn’t say what waits in the 3 queues.',
    )
    expect(read(host, 'rest')).toContain('RabbitMQ doesn’t say how 3 queues do')
    expect(read(host)).not.toMatch(/moving|quiet|Nothing needs/)
    host.dispose()
    // It tells what waits, and not how fast it goes.
    const named = { ...queues()[0], ...blank, depth: 0, dlq_depth: 0 }
    host = await app({ ...w, queues: [named] })
    expect(read(host, 'headline')).toBe('Nothing needs you. Nothing waits in the queue.')
  })

  it('on Redis says that it tells nothing of a queue', async () => {
    const blank = { running: null, depth: null, dlq_depth: null, delivered: null, failed: null, recent: undefined }
    host = await app(
      world({
        adapter: 'redis',
        can: { dead: false, totals: false, waiting: false, replace: false },
        queues: [{ ...queues()[1], ...blank }],
      }),
    )
    expect(read(host, 'headline')).toBe('Redis doesn’t say what gave up. Redis doesn’t say what waits in the queue.')
  })

  it('with no queue yet, says when one shows up', async () => {
    host = await app(world({ queues: [] }))
    expect(read(host, 'empty')).toContain('No queues yet')
  })
})

describe('the queues inside other workers', () => {
  it('are after everything, in one line that opens, and in no count', async () => {
    host = await app(world())
    const alone = [read(host, 'headline'), read(host, 'rest'), host.prop('line-emails', 'hue')]
    host = await app(inside())
    expect([read(host, 'headline'), read(host, 'rest'), host.prop('line-emails', 'hue')]).toEqual(alone)
    expect(read(host)).toContain('7 queues · live')
    expect(read(host, 'insiders')).toBe('3 queues inside other workers\nharness and memory')
    expect(read(host).indexOf('3 queues inside')).toBeGreaterThan(read(host).indexOf('5 queues move'))
    expect(has(host, 'inside-harness-turn')).toBe(false)
    await host.press('insiders')
    expect(read(host, 'inside-harness-session-deletion')).toBe(
      'harness-session-deletion\nNo wait · none in the last 5 min',
    )
    await host.press('inside-harness-turn')
    expect(host.deck.at(-1)).toMatchObject({ name: 'queue', params: { queue: 'harness-turn' } })
  })

  it('of one worker have its name on the line', async () => {
    const w = inside()
    w.queues = w.queues.filter((q) => q.name !== 'memory-extraction')
    host = await app(w)
    expect(read(host, 'insiders')).toBe('2 queues inside harness\nharness-session-deletion and harness-turn')
  })

  it('are among the others while something in them needs a person', async () => {
    const w = inside(only(['thumbnails', 'search.index']))
    host = await app(w)
    expect(read(host, 'headline')).toBe('Nothing needs you. All 2 queues are moving.')
    const memory = w.queues.find((q) => q.name === 'memory-extraction') as (typeof w.queues)[number]
    Object.assign(memory, { dlq_depth: 3, failed: 3 })
    w.dead['memory-extraction'] = STOCK
    await host.tick(10_000)
    await host.settle()
    expect(read(host, 'headline')).toBe('3 messages gave up in 1 queue. The rest is moving.')
    expect(read(host, 'card-memory-extraction-name')).toBe('memory-extraction')
    expect(read(host, 'insiders')).toContain('2 queues inside harness')
  })

  it('stand still once their worker is away for a while, as a person’s own do', async () => {
    const world = (name: string, nobody_runs: string[], came: number) => {
      const w = inside(only(['emails', 'thumbnails']))
      w.queues[w.queues.findIndex((q) => q.name === 'emails')].dlq_depth = 0
      const recent = { ...(STILL() as object), arrived: Array.from({ length: 30 }, (_, i) => (i === came ? 4 : 0)) }
      Object.assign(w.queues.find((q) => q.name === name) as object, { depth: 4, running: 0, nobody_runs, recent })
      return w
    }
    for (const [name, runs] of [
      ['harness-turn', 'harness::turn'],
      ['emails', 'mailer::send'],
    ] as const) {
      // Sent hours ago, four wait for it.
      host = await app(world(name, [runs], -1))
      expect(read(host, 'headline')).toBe(`${name} stands still: nobody runs ${runs} now. Nothing gave up.`)
      expect(read(host, `line-${name}`)).toBe(`${name} stands still\n4 wait, and nobody runs ${runs} now`)
      await host.press(`line-${name}`)
      expect(read(host)).toContain(`4 wait, and nobody runs ${runs} now.`)
      host.dispose()
    }
    // Next to what gave up, it is no line with nothing to do.
    const both = world('harness-turn', ['harness::turn'], -1)
    Object.assign(both.queues.find((q) => q.name === 'emails') as object, { dlq_depth: 41 })
    host = await app(both)
    expect(read(host, 'headline')).toContain('harness-turn stands still: nobody runs harness::turn now.')
    expect(read(host, 'rest')).toContain('THE QUEUES')
    expect(read(host, 'rest')).not.toContain('NOTHING TO DO HERE')
    host.dispose()
    // Just sent, while the worker may only be starting again.
    host = await app(world('harness-turn', ['harness::turn'], 28))
    expect(read(host, 'headline')).toContain('Nothing needs you.')
    expect(read(host, 'insiders')).toContain('3 queues inside other workers')
    await host.press('insiders')
    expect(read(host, 'inside-harness-turn')).toBe('harness-turn\n4 wait, and nobody runs harness::turn now')
    host.dispose()
    const gone = world('emails', ['mailer::send'], 28)
    gone.queues = [...gone.queues, ...queues().filter((q) => q.name === 'inventory.sync')]
    host = await app(gone)
    expect(read(host, 'headline')).toBe('3 messages gave up in 1 queue.')
    host.dispose()
    host = await app(world('emails', ['mailer::send'], 28))
    expect(read(host, 'headline')).toBe('Nothing needs you. 4 messages wait in emails.')
    expect(read(host, 'line-emails')).toBe('emails has a line\n4 wait, and nobody runs mailer::send now')
  })

  it('don’t stand still while their worker only starts again, however long a step took before', async () => {
    const world = (name: string, runs: string, gone: number) => {
      const w = inside(only(['emails', 'thumbnails']))
      w.queues[w.queues.findIndex((q) => q.name === 'emails')].dlq_depth = 0
      const away = { depth: 1, running: 0, nobody_runs: [runs], nobody_runs_since: NOW - gone, recent: STILL() }
      Object.assign(w.queues.find((q) => q.name === name) as object, away)
      return w
    }
    host = await app(world('harness-turn', 'harness::turn', 2_000))
    expect(read(host, 'headline')).toContain('Nothing needs you.')
    await host.press('insiders')
    expect(read(host, 'inside-harness-turn')).toBe('harness-turn\n1 waits, and nobody runs harness::turn now')
    // It does not come back.
    await host.tick(MINUTE)
    await host.settle()
    expect(read(host, 'headline')).toBe('harness-turn stands still: nobody runs harness::turn now. Nothing gave up.')
    host.dispose()
    host = await app(world('emails', 'mailer::send', 2_000))
    expect(read(host, 'headline')).toBe('Nothing needs you. 1 message waits in emails.')
    expect(read(host, 'line-emails')).toBe('emails has a line\n1 waits, and nobody runs mailer::send now')
    await host.tick(MINUTE)
    await host.settle()
    expect(read(host, 'headline')).toBe('emails stands still: nobody runs mailer::send now. Nothing gave up.')
  })

  it('are among the others too while one stands still, or nobody can tell', async () => {
    for (const [change, title, said] of [
      [{ depth: 4, recent: STILL() }, 'harness-turn stands still', 'harness-turn stands still. Nothing gave up.'],
      [
        { depth: 1, running: 1, running_since: NOW - 31 * MINUTE, recent: STILL() },
        '1 waits, 1 runs, none done in the last 5 min',
        'harness-turn stands still. Nothing gave up.',
      ],
      [{ depth: 4, no_listener: true, recent: null }, 'has nobody listening', 'Nobody listens to harness-turn now.'],
      [{ dlq_depth: null }, null, 'iii doesn’t say what gave up in harness-turn.'],
    ] as const) {
      const w = inside(only(['thumbnails']))
      Object.assign(w.queues.find((q) => q.name === 'harness-turn') as object, change)
      host = await app(w)
      expect(read(host, 'headline')).toContain(said)
      expect(read(host, 'headline')).not.toContain('Nothing needs you')
      expect(read(host, 'insiders')).toBe('2 queues inside other workers\nharness and memory')
      if (title) expect(read(host, 'line-harness-turn')).toContain(title)
      expect(read(host)).toContain('2 queues · live')
    }
  })

  it('stay under the line while one of their steps takes long, and nothing alarms', async () => {
    for (const [turn, said] of [
      [{ depth: 0, running: 1 }, 'No wait, 1 runs · none in the last 5 min'],
      [{ depth: 0, running: 1, running_since: NOW - 40 * MINUTE }, 'No wait, 1 runs · none in the last 5 min'],
      [{ depth: 1, running: 1, running_since: NOW - 25 * MINUTE }, '1 waits, 1 runs · none in the last 5 min'],
      // A worker that doesn't tell since when.
      [{ depth: 1, running: 1 }, '1 waits, 1 runs · none in the last 5 min'],
    ] as const) {
      const w = inside(only(['thumbnails']))
      Object.assign(w.queues.find((q) => q.name === 'harness-turn') as object, { recent: STILL(), ...turn })
      host = await app(w)
      expect(read(host, 'headline')).toBe('Nothing needs you. The queue is moving.')
      expect(read(host, 'insiders')).toContain('3 queues inside other workers')
      await host.press('insiders')
      expect(read(host, 'inside-harness-turn')).toContain(said)
      host.dispose()
    }
    host = await app(inside())
  })

  it('are among the others for what a listener that is gone left, without an alarm', async () => {
    const w = inside(only(['thumbnails']))
    const left = { depth: 500, left_behind: { depth: 500, dlq_depth: 0 } }
    Object.assign(w.queues.find((q) => q.name === 'memory-extraction') as object, left)
    host = await app(w)
    expect(read(host, 'headline')).toContain('Nothing needs you.')
    expect(read(host, 'insiders')).toBe('2 queues inside harness\nharness-session-deletion and harness-turn')
    expect(read(host)).toContain('2 queues · live')
  })

  it('over RabbitMQ, which says neither how many run nor how fast, are not said to stand still', async () => {
    const w = inside(only(['thumbnails']))
    w.adapter = 'rabbitmq'
    w.can = { dead: true, totals: false, waiting: false, replace: false }
    for (const q of w.queues) Object.assign(q, { running: null, delivered: null, failed: null, recent: null })
    Object.assign(w.queues.find((q) => q.name === 'harness-turn') as object, { depth: 4 })
    host = await app(w)
    expect(read(host, 'headline')).toBe('Nothing needs you. 4 messages wait in harness-turn.')
    expect(read(host, 'line-harness-turn')).toContain('harness-turn has a line\n4 wait')
    expect(read(host)).not.toContain('still')
  })

  it('go back under the line once what gave up is on its way', async () => {
    const w = inside(only(['thumbnails']))
    const memory = w.queues.find((q) => q.name === 'memory-extraction') as (typeof w.queues)[number]
    Object.assign(memory, { dlq_depth: 3, failed: 3 })
    w.dead['memory-extraction'] = STOCK
    host = await app(w)
    await host.press('back-memory-extraction')
    await host.settle()
    expect(ids('queue::redrive-messages')).toHaveLength(3)
    const asked = called(host, 'queue::dead').length
    await host.tick(100)
    await host.settle()
    expect(has(host, 'card-memory-extraction')).toBe(false)
    expect(read(host, 'headline')).toBe('Nothing needs you. The queue is moving.')
    expect(read(host, 'insiders')).toBe('3 queues inside other workers\nharness and memory')
    // It is not read again and again as it comes and goes.
    expect(called(host, 'queue::dead').length - asked).toBeLessThanOrEqual(1)
  })

  it('don’t come and go while there is an Undo', async () => {
    const w = inside(only(['thumbnails']))
    const turns = w.queues.find((q) => q.name === 'harness-turn') as (typeof w.queues)[number]
    Object.assign(turns, { dlq_depth: 41, failed: 41 })
    w.dead['harness-turn'] = LETTERS
    host = await app(w, { ui: { toast: () => new Promise(() => undefined) } })
    await host.press('back-harness-turn')
    await host.toggle('leave-expired')
    await host.press('put-back-go')
    await host.settle()
    expect(ids('queue::redrive-messages')).toEqual([])
    const seen: string[] = []
    for (let i = 0; i < 60; i++) {
      // One more gives up meanwhile: it alone is told of.
      if (i === 30) {
        Object.assign(turns, { dlq_depth: 42, failed: 42 })
        w.dead['harness-turn'] = [...LETTERS, { ...LETTERS[0], id: 'later' }]
      }
      await host.tick(200)
      const badge = has(host, 'card-harness-turn') ? host.prop('card-harness-turn-dead', 'text') : 'no card'
      const now = `${badge}, ${host.prop('insiders', 'title')}`
      if (seen.at(-1) !== now) seen.push(now)
    }
    expect(seen).toEqual(['no card, 2 queues inside other workers', '1 gave up, 2 queues inside other workers'])
  })

  it('and no other are not called no queues at all', async () => {
    host = await app(inside(only([])))
    expect(read(host, 'empty')).toContain('No queues yet')
    expect(read(host, 'insiders')).toContain('3 queues inside other workers')
  })
})

describe('a queue whose worker is gone', () => {
  it('keeps what gave up on the page, and says that nobody listens', async () => {
    const w = only(['inventory.sync', 'orders.created'])
    host = await app(w)
    Object.assign(w.queues[0], {
      no_listener: true,
      left_behind: { depth: 0, dlq_depth: 3 },
      delivered: null,
      failed: null,
      recent: undefined,
    })
    await host.tick(6000)
    expect(read(host, 'headline')).toContain('3 messages gave up in 1 queue')
    expect(host.prop('card-inventory.sync-text', 'text')).toBe(
      'Sent at 11:30, 3 tries each. Nobody listens to inventory.sync now: what goes back waits until a worker does.',
    )
    // Trying one first tells nothing: nobody would take it.
    expect(has(host, 'try-inventory.sync')).toBe(false)
  })

  it('says what waits with nobody to take it', async () => {
    const w = only(['orders.created', 'thumbnails'])
    Object.assign(w.queues[0], {
      no_listener: true,
      left_behind: { depth: 12, dlq_depth: 0 },
      depth: 12,
      delivered: null,
      failed: null,
      recent: undefined,
    })
    host = await app(w)
    expect(read(host, 'headline')).toBe('Nobody listens to orders.created now. Nothing gave up.')
    expect(read(host, 'line-orders.created')).toBe('orders.created has nobody listening\n12 wait, and nobody listens')
  })
})

describe('a queue that finishes nothing', () => {
  it('is not called quiet', async () => {
    const w = only(['webhooks.out', 'thumbnails'])
    const none = Array(30).fill(0)
    const recent = { until: NOW, every_ms: 10_000, arrived: none, done: none, gave_up: none }
    Object.assign(w.queues[1], { running: 5, recent })
    host = await app(w)
    expect(read(host, 'headline')).toBe('In webhooks.out, 5 run, none done in the last 5 min. Nothing gave up.')
    expect(read(host, 'line-webhooks.out')).toBe('webhooks.out finishes none\n5 run, none done in the last 5 min')
  })
})

describe('a device whose clock is wrong', () => {
  it('asks the worker what time it is', async () => {
    const w = only(['emails'])
    w.dead.emails = LETTERS_OF.emails.filter((l) => JSON.stringify(l).includes('expires_at'))
    w.queues[0].dlq_depth = 6
    // An hour behind this device: at 13:26:48 only the first of them had expired... none of them had.
    w.ahead = -3_600_000
    host = await app(w)
    expect(host.prop('card-emails-text', 'text')).toBe('Sent from 13:14 to 13:40, 5 tries each.')
    expect(has(host, 'throw-emails')).toBe(false)
    expect(host.prop('back-emails', 'text')).toBe('Put back 6')
  })
})

describe('the reading', () => {
  it('is asked for again every few seconds, and only while someone looks', async () => {
    host = await app(world())
    const n = () => called(host, 'queue::overview').length
    const before = n()
    await host.tick(12_000)
    expect(n() - before).toBeGreaterThanOrEqual(2)
    // The letters only when their number changes.
    expect(called(host, 'queue::dead')).toHaveLength(2)
    await host.env({ visible: false })
    const then = n()
    await host.tick(60_000)
    expect(n()).toBe(then)
  })
})
