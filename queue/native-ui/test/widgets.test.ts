/** What the queues put on Home, at each size the gallery offers. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { queues, STILL, STOCK } from './data'
import { app, called, has, idsOf, inside, only, read, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const CELLS = {
  S: { size: 'S', w: 170, h: 118 },
  M: { size: 'M', w: 352, h: 118 },
  L: { size: 'L', w: 352, h: 300 },
  XL: { size: 'XL', w: 716, h: 300 },
} as const
async function home(id: string, size: keyof typeof CELLS, params: object = {}, w: World = world(), options = {}) {
  host = await app(w, { stay: true, ...options })
  const inst = await host.mountWidget(id, params as never, CELLS[size])
  await host.settle()
  return inst
}
const frame = (id: string) => {
  const { title, badge, tone, open, openParams } = host.find(id).props as Record<string, unknown>
  return { title, badge, tone, open, openParams }
}
const ids = (fn: string) => idsOf(host, fn)

describe('every widget', () => {
  const SIZES = [
    ['needs', ['M', 'L']],
    ['gave-up', ['S']],
    ['wait', ['S']],
    ['live', ['M', 'L']],
    ['all', ['L', 'XL']],
    ['day', ['L']],
  ] as const
  for (const [id, sizes] of SIZES) {
    it(`${id} takes its sizes in place`, async () => {
      const inst = await home(id, sizes[0])
      for (const size of sizes) {
        await host.resizeWidget(inst, CELLS[size])
        expect(host.find(id).type).toBe('Widget')
        expect(has(host, 'widget-error'), size).toBe(false)
      }
      expect(called(host, 'queue::overview')).toHaveLength(1)
    })

    it(`${id} says why when the worker does not answer, and recovers`, async () => {
      const w = world({ broken: { 'queue::overview': new HostError('TIMEOUT', 'no answer') } })
      await home(id, sizes[0], {}, w)
      expect(host.prop('widget-error', 'text')).toBe('no answer')
      w.broken = {}
      await host.tick(6000)
      expect(host.findAll('widget-error')).toEqual([])
    })

    it(`${id} without any queue`, async () => {
      await home(id, sizes[0], {}, world({ queues: [] }))
      expect(host.findAll('widget-error')).toEqual([])
      expect(read(host, id)).toMatch(/No queues yet|nothing needs you/)
    })
  }

  it('several on one Home ask once', async () => {
    host = await app(world(), { stay: true })
    for (const [id, sizes] of SIZES) await host.mountWidget(id, {}, CELLS[sizes[0]])
    await host.settle()
    expect(called(host, 'queue::overview')).toHaveLength(1)
    // Only the one that shows some of them reads them; the others only count.
    expect(called(host, 'queue::dead').map((p) => p.topic)).toEqual(['inventory.sync'])
  })
})

describe('needs you', () => {
  it('at M is the quickest to settle, with the button that does', async () => {
    await home('needs', 'M')
    expect(frame('needs')).toEqual({
      title: 'inventory.sync',
      badge: '3 gave up',
      open: 'queue',
      openParams: { queue: 'inventory.sync' },
    })
    expect(host.prop('needs-text', 'text')).toBe('Since 12:38, 21 others went through, so it works again.')
    await host.press('try-inventory.sync')
    await host.tick(100)
    expect(ids('queue::redrive-messages')).toEqual(['s-1'])
    expect(host.prop('needs-text', 'text')).toMatch(/^guarulhos was handled in under/)
  })

  it('at L is where most gave up, by kind, and puts the good ones back with a way out', async () => {
    await home('needs', 'L')
    expect(read(host, 'needs')).toBe(
      `emails\nand 1 more queue\n41 gave up\n41 messages gave up\nSent from 13:11 to 13:41, 5 tries each. The 6 password-reset ones have expired.\nreceipt\n25\nshipped\n10\npassword-reset\nall expired\n6\nPut back 35\nLook first`.replace(
        'emails\nand 1 more queue\n41 gave up',
        ['emails', 'and 1 more queue', '41 gave up'].join('\n'),
      ),
    )
    await host.press('back-emails')
    await host.tick(100)
    expect(host.toasts[0]).toMatchObject({ text: '35 messages go back in line', action: 'Undo' })
    expect(ids('queue::redrive-messages')).toHaveLength(35)
  })

  it('says that nothing does', async () => {
    await home('needs', 'M', {}, only(['thumbnails']))
    expect(frame('needs')).toMatchObject({ title: 'Needs you', open: 'root' })
    expect(read(host, 'calm')).toMatch(/^Nothing needs you\n\d+ done in the last minutes\.$/)
  })
})

describe('the small ones', () => {
  it('count what gave up, and open where it did', async () => {
    await home('gave-up', 'S')
    expect(read(host, 'gave-up')).toContain('44\nin 2 queues')
    expect(frame('gave-up')).toMatchObject({ open: 'root' })
  })

  it('open the queue when it is the only one', async () => {
    await home('gave-up', 'S', {}, only(['emails']))
    expect(frame('gave-up')).toMatchObject({ open: 'gave-up', openParams: { queue: 'emails' } })
  })

  it('say how long one sent now waits, where it is longest or in the picked one', async () => {
    const inst = await home('wait', 'S')
    expect(read(host, 'wait')).toBe('emails\n9\nmin\nclear at 14:38')
    await host.setWidgetParams(inst, { queue: 'thumbnails' })
    expect(read(host, 'wait')).toBe('thumbnails\nnone\nnext in line')
    await host.setWidgetParams(inst, { queue: 'gone.away' })
    expect(host.prop('widget-empty', 'text')).toBe(
      'gone.away is not here any more. Pick another in this widget’s settings.',
    )
  })
})

describe('the larger ones', () => {
  it('live has the two bars of the last minutes', async () => {
    await home('live', 'M', { queue: 'emails' })
    expect(frame('live')).toMatchObject({ title: 'emails', badge: '312 wait', open: 'queue' })
    expect(host.prop('live-chart', 'legend')).toEqual(['arrive 9 a minute', 'done 36 a minute'])
    expect(host.prop('live-chart', 'stack')).toBe('opposed')
  })

  it('live says when there is nothing to count', async () => {
    const [emails] = queues()
    const w = world({
      adapter: 'rabbitmq',
      can: { dead: true, totals: false, waiting: false, replace: false },
      queues: [{ ...emails, running: null, delivered: null, failed: null, recent: undefined }],
    })
    await home('live', 'M', { queue: 'emails' }, w)
    expect(host.prop('widget-empty', 'text')).toBe(
      'RabbitMQ doesn’t say how many were handled, so there is no pace to show.',
    )
  })

  it('all lists what fits, what gave up first', async () => {
    await home('all', 'L')
    const names = read(host, 'all')
    expect(names.indexOf('emails')).toBeLessThan(names.indexOf('inventory.sync'))
    const rows = host.findAll({ type: 'Row' }).filter((r) => String(r.props?.testTag).startsWith('all-'))
    const more = has(host, 'all-more') ? Number(/\d+/.exec(String(host.prop('all-more', 'text')))?.[0]) : 0
    expect(rows.length + more).toBe(7)
  })

  it('leave out the queues inside other workers, until something in one needs a person', async () => {
    await home('all', 'XL', {}, inside(only(['thumbnails'])))
    expect(read(host, 'all')).toBe('last 5 min\nthumbnails')
    const w = inside(only(['thumbnails']))
    const memory = w.queues.find((q) => q.name === 'memory-extraction') as (typeof w.queues)[number]
    Object.assign(memory, { dlq_depth: 3, failed: 3 })
    w.dead['memory-extraction'] = STOCK
    await home('gave-up', 'S', {}, w)
    expect(read(host, 'gave-up')).toContain('3\nin memory-extraction')
    const still = inside(only(['thumbnails']))
    const turns = still.queues.find((q) => q.name === 'harness-turn') as object
    Object.assign(turns, { depth: 4, recent: STILL() })
    await home('all', 'XL', {}, still)
    expect(read(host, 'all')).toContain('harness-turn')
    expect(read(host, 'all')).not.toContain('memory-extraction')
  })

  it('say which function nobody runs while its queue stands still', async () => {
    const w = () => {
      const all = inside(only(['thumbnails', 'search.index']))
      const away = { depth: 4, running: 0, nobody_runs: ['harness::turn'], recent: STILL() }
      Object.assign(all.queues.find((q) => q.name === 'harness-turn') as object, away)
      return all
    }
    for (const [id, size, said] of [
      ['needs', 'M', 'harness-turn stands still: nobody runs harness::turn now.'],
      ['wait', 'S', 'nobody runs them'],
    ] as const) {
      await home(id, size, {}, w())
      expect(read(host, id)).toContain(said)
      host.dispose()
    }
  })

  it('say nothing of a turn that takes long', async () => {
    const w = () => {
      const all = inside(only(['thumbnails', 'search.index']))
      const turn = { depth: 1, running: 1, recent: STILL() }
      Object.assign(all.queues.find((q) => q.name === 'harness-turn') as object, turn)
      return all
    }
    for (const [id, size, said] of [
      ['needs', 'M', 'Nothing needs you'],
      ['gave-up', 'S', 'nothing needs you'],
      ['wait', 'S', 'next in line'],
    ] as const) {
      await home(id, size, {}, w())
      expect(read(host, id)).toContain(said)
      expect(read(host, id)).not.toContain('harness-turn')
      host.dispose()
    }
    // Shown for something else in it, it is still not the longest wait.
    const dead = w()
    Object.assign(dead.queues.find((q) => q.name === 'harness-turn') as object, { dlq_depth: 3, failed: 3 })
    dead.dead['harness-turn'] = STOCK
    await home('wait', 'S', {}, dead)
    expect(read(host, 'wait')).not.toContain('harness-turn')
  })

  it('day counts since the last visit', async () => {
    await home('day', 'L', { queue: 'emails' })
    expect(host.prop('day', 'subtitle')).toBe('since 12:38')
    expect(read(host, 'day')).toContain('2,890\nhandled\ngave up\n41\nin line now\n312\nclear at about\n14:38')
  })
})
