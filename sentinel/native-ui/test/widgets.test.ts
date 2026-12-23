/** What sentinel puts on Home, at each size the gallery offers. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { DAY, MINUTE } from '../src/model/time'
import { look, NOW, STATUS } from './data'
import { called, changed, read, slow, world } from './fake'
import { cell, home, on, type Size, shown } from './kit'

const frame = (host: TestHost, id: string) => {
  const { badge, tone, open, openParams } = host.find(id).props as Record<string, unknown>
  return { badge, tone, open, openParams }
}
const empty = () => world({ groups: {}, causes: {}, looks: [], moves: {} })
/** Everything closed: the last one four minutes ago. */
const quiet = () => {
  const w = world()
  for (const id of ['smtp', 'wh', 'stock', 'gave', 'reset']) w.groups[id].row.status = 'resolved'
  return w
}
const working = () => {
  const w = world()
  w.groups.smtp.row.status = 'investigating'
  w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW - 38_000, finished_ms: undefined }))
  return w
}

const WIDGETS: [string, Size[]][] = [
  ['need', ['S', 'L']],
  ['problem', ['S', 'M', 'L']],
  ['looking', ['S']],
  ['step', ['M']],
  ['hours', ['M']],
  ['silenced', ['M']],
  ['found', ['M']],
  ['today', ['M', 'L', 'XL']],
]

describe('every widget', () => {
  for (const [id, sizes] of WIDGETS) {
    it(`${id} takes its sizes in place`, async () => {
      const host = await home(id, sizes[0])
      const lists = called(host, 'sentinel::groups::list').length
      for (const size of sizes) {
        await host.resizeWidget(1, cell(size))
        expect(host.find(id).type).toBe('Widget')
        expect(shown(host, 'widget-error'), size).toBe(false)
      }
      expect(called(host, 'sentinel::groups::list')).toHaveLength(lists)
    })

    it(`${id} says why when the worker does not answer, and recovers`, async () => {
      const w = world({ broken: { 'sentinel::groups::list': new HostError('TIMEOUT', 'no answer') } })
      const host = await home(id, sizes[0], {}, w)
      expect(read(host, 'widget-error')).toHaveLength(1)
      w.broken = {}
      await changed(host, 'smtp')
      expect(shown(host, 'widget-error')).toBe(false)
    })

    it(`${id} with nothing ever seen, and with nothing open`, async () => {
      const host = await home(id, sizes.at(-1) as Size, {}, empty())
      expect(read(host, id).join(' ')).not.toMatch(/undefined|NaN|null|\b0 /)
      expect(shown(host, 'widget-error')).toBe(false)
    })
  }
})

describe('Need you', () => {
  it('counts, and says how they stand', async () => {
    const host = await home('need', 'S')
    expect(read(host, 'need').slice(-3)).toEqual(['2', '1 still going', '1 came back'])
  })

  it('leads to the page of the problem when there is a model to pick', async () => {
    const host = await home('need', 'L', {}, world({ offers: [{ model: 'm', provider: 'acme', name: 'M' }] }))
    await host.press('need-go:grp_smtp')
    expect(host.menus).toEqual([])
    expect(shown(host, 'problem')).toBe(true)
    expect(host.toasts.at(-1)?.text).toBe('No model is set yet: press Find out why on the problem’s page and pick one')
  })

  it('opens the page also when the agent takes long to start', async () => {
    for (const ms of [500, 4900, 5100, 9000]) {
      const w = world()
      const host = await home('need', 'L', {}, w)
      const { pass } = slow(w, ms)
      void host.press('need-go:grp_smtp')
      await pass(host, ms + 1000)
      expect(shown(host, 'problem'), `${ms}`).toBe(true)
      expect(called(host, 'sentinel::investigate')).toHaveLength(1)
      expect(host.requests.filter((r) => r.method === 'navPush')).toHaveLength(1)
    }
  })

  it('has for each what to do, and takes it back', async () => {
    const w = world()
    const host = await home('need', 'L', {}, w)
    expect(frame(host, 'need').badge).toBe('2')
    expect(read(host, 'need-go:grp_smtp')).toEqual(['Find out why'])
    expect(read(host, 'need-act:grp_wh')).toEqual(['Solved'])
    expect(read(host, 'need-foot')).toEqual(['2 more came with warehouse-api sent no reply, 1 is open with no cause'])
    await host.press('need-act:grp_smtp')
    expect(called(host, 'sentinel::groups::ignore')).toEqual([
      { group_id: 'grp_smtp', rule: { kind: 'occurrences', count: 50 } },
    ])
    await changed(host, 'smtp')
    expect(read(host, 'need-act:grp_smtp')).toEqual(['Undo'])
    await host.press('need-act:grp_smtp')
    expect(called(host, 'sentinel::groups::undo')).toEqual([{ group_id: 'grp_smtp' }])
  })

  it('says for how long it is quiet, and does not say it watches when it does not', async () => {
    const w = quiet()
    w.status = { ...w.status, enabled: false }
    const host = await home('need', 'S', {}, w)
    expect(read(host, 'widget-quiet')).toEqual(['What fails now is not read', 'Not watching'])
  })
})

describe('One problem', () => {
  it('is the first that needs a person until one is picked', async () => {
    const host = await home('problem', 'M')
    expect(frame(host, 'problem')).toMatchObject({
      badge: 'still going',
      tone: 'danger',
      open: 'problem',
      openParams: { id: 'grp_smtp' },
    })
  })

  it('has the days by hour when it has other days', async () => {
    const host = await home('problem', 'L', { problem: 'grp_wh' })
    expect(host.prop('problem-heat', 'rows')).toEqual(['27 Nov', '4 Dec', '11 Dec', 'Today'])
    expect(read(host, 'problem-says')[0]).toContain('the same hours as last Friday')
  })

  it('vouches for its own worker only from when that one is heard', async () => {
    const at = NOW - MINUTE
    const of = async (id: string, size: Size, heard: object) => {
      const w = world()
      w.groups.wh.times = w.groups.wh.times.filter((t) => t < NOW - DAY)
      w.status = { ...STATUS, ingest: { ...(STATUS.ingest as object), heard_since_ms: heard } }
      return home('problem', size, { problem: id }, w)
    }
    const bars = async (heard: object) => (await of('grp_smtp', 'M', heard)).prop('problem-bars', 'series')
    expect(await bars({ inventory: at })).not.toContain(null)
    expect(await bars({ mailer: at })).toContain(null)
    const day = async (heard: object) => read(await of('grp_wh', 'L', heard), 'problem').join(' ')
    expect(await day({ mailer: at })).toContain('None today, ')
    expect(await day({ inventory: at })).toContain('None known today, ')
  })

  it('that is not kept any more says so', async () => {
    const host = await home('problem', 'S', { problem: 'grp_gone' })
    expect(read(host, 'widget-empty')).toEqual(['This problem is not kept any more'])
    expect(frame(host, 'problem').open).toBe('root')
  })
})

describe('Next step', () => {
  it('starts an agent and stays on it, then goes on', async () => {
    const host = await home('step', 'M')
    expect(read(host, 'step-says')).toEqual(['New today, 9 errors. Nobody looked yet.'])
    await host.press('step-go')
    expect(called(host, 'sentinel::investigate')).toEqual([{ group_id: 'grp_smtp' }])
    await changed(host, 'smtp')
    // Stopping it can't be taken back: that is on its page.
    expect(read(host, 'step-go')).toEqual(['See how it goes'])
    await host.press('step-go')
    expect(called(host, 'sentinel::investigations::cancel')).toEqual([])
    expect(host.find('problem').props?.title).toBe('SMTP 421 too many connections')
    await host.press('step-next')
    expect(read(host, 'step-go')).toEqual(['See why and fix it'])
  })

  it('does not say that an agent did not look when one did', async () => {
    const w = world()
    w.looks.unshift(look('smtp', { status: 'failed', created_ms: NOW - 60_000, finished_ms: NOW - 1000 }))
    const host = await home('step', 'M', {}, w)
    expect(read(host, 'step-says')).toEqual(['New today, 9 errors. An agent began to look, and broke off.'])
  })

  it('opens the page in time when there is a model to pick, however long the worker takes to say so', async () => {
    for (const ms of [500, 3900, 5100, 9000]) {
      const w = world({ offers: [{ model: 'm', provider: 'acme', name: 'M' }] })
      const host = await home('step', 'M', {}, w)
      const { pass } = slow(w, ms)
      void host.press('step-go')
      await pass(host, 4500)
      expect(shown(host, 'problem'), `${ms}`).toBe(true)
      await pass(host, ms)
      expect(host.requests.filter((r) => r.method === 'navPush')).toHaveLength(1)
      expect(host.toasts.at(-1)?.text).toBe(
        'No model is set yet: press Find out why on the problem’s page and pick one',
      )
    }
  })

  it('stays on Home when an agent begins in time', async () => {
    const w = world()
    const host = await home('step', 'M', {}, w)
    const { pass } = slow(w, 3000)
    void host.press('step-go')
    await pass(host, 6000)
    expect(called(host, 'sentinel::investigate')).toHaveLength(1)
    expect(host.requests.filter((r) => r.method === 'navPush')).toEqual([])
  })

  it('offline starts nothing', async () => {
    const host = await home('step', 'M', {}, world(), { env: { online: false } })
    expect(host.prop('step-go', 'enabled')).toBe(false)
  })
})

describe('Looking into it', () => {
  it('counts while an agent works, and says how it ended', async () => {
    const host = await home('looking', 'S', {}, working())
    expect(host.prop('look-for', 'at')).toBe(NOW - 38_000)
    expect(frame(host, 'looking').openParams).toEqual({ id: 'grp_smtp' })
  })

  it('says what the last one found', async () => {
    const host = await home('looking', 'S')
    expect(read(host, 'looked')).toEqual(['Found it'])
  })
})

describe('the day', () => {
  it('by hour, the tallest first', async () => {
    const host = await home('hours', 'M')
    expect(frame(host, 'hours')).toMatchObject({ badge: '71 errors', open: 'today' })
    expect(read(host, 'hours-says')).toEqual(['11:00', 'warehouse-api sent no reply 40, 18 more'])
  })

  it('in lanes, with the silenced in one', async () => {
    const host = await home('today', 'L')
    const tracks = host.prop('today-lanes', 'tracks') as { label: string }[]
    expect(tracks).toHaveLength(6)
    expect(tracks.at(-1)?.label).toBe('Silenced')
    expect(read(host, 'today-says')).toEqual(['Three began together. Another one is still going.'])
  })

  it('without the hours of a newer worker does not say there were none', async () => {
    const w = world({
      broken: { 'sentinel::groups::activity': new HostError('function_not_found', 'function_not_found') },
    })
    for (const [id, size] of [
      ['hours', 'M'],
      ['today', 'L'],
    ] as const) {
      const host = await home(id, size, {}, w)
      expect(read(host, id).join(' '), id).not.toMatch(/No errors/)
      host.dispose()
    }
  })
})

describe('the others', () => {
  it('Silenced has the closest first, and what comes back next', async () => {
    const host = await home('silenced', 'M')
    expect(read(host, 'silenced')).toEqual(expect.arrayContaining(['Address not found', '43 of 50']))
    expect(read(host, 'silenced-next')).toEqual(['7 more and Address not found comes back'])
  })

  it('Silenced promises nothing of an ignored worker', async () => {
    const w = world()
    const said = async (...ignored: string[]) => {
      w.status = { ...STATUS, ignore_services: ignored }
      return home('silenced', 'M', {}, w)
    }
    // There is room for two: those that can come back are first.
    const some = await said('mailer')
    expect(read(some, 'silenced')).not.toContain('Address not found')
    expect(read(some, 'silenced-next')).toEqual(['288 more and Card declined by the bank comes back'])
    expect(read(await said('mailer', 'checkout'), 'silenced-next')).toEqual(['Their workers are ignored now'])
    w.groups.card.row.status = 'resolved'
    const mixed = await said('mailer')
    expect(read(mixed, 'silenced')).toEqual(expect.arrayContaining(['Address not found', 'its worker is ignored']))
    expect(read(mixed, 'silenced')).not.toContain('43 of 50')
    expect(read(mixed, 'silenced-next')).toEqual(['1 still counted, 1 of an ignored worker'])
  })

  it('Found has the last cause, and what it stands on', async () => {
    const host = await home('found', 'M')
    expect(frame(host, 'found')).toMatchObject({ badge: 'fairly sure', openParams: { id: 'grp_wh' } })
    expect(read(host, 'found-foot')[0]).toMatch(/pieces of evidence, a fix in 2 files/)
  })

  it('open what they show', async () => {
    // The pages the frames name exist.
    for (const page of ['root', 'today', 'day', 'quiet']) {
      const host = await on(page)
      expect(read(host).length, page).toBeGreaterThan(0)
      host.dispose()
    }
  })
})
