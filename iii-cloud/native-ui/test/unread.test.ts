/**
 * What wasn't read is said, by name and for good: it is no zero, no "none" and no "every", nothing turns for ever over
 * it, and what is read again and again is only what can tell.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, PHONE, paths, read, tagged, type Worker, worker } from './fake'
import { giveInside, type Inside, inside } from './inside'
import { answerSaid } from './logs'
import { postgres, queue } from './machines'
import { calm, HOUR, iso, type Json, MINUTE, NOW, status, TEAM, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const BROKE = { status: 500, code: 'INTERNAL', message: 'Something broke.' }
const all = (of: Inside = inside(), w = calm()): Worker => giveInside(worker(w), of)
async function open(w: Worker, page: string, params: Json, env: Json = PHONE, wait = 600, more: Json = {}) {
  host = await app(w, { env, ...more })
  await host.mount(page, params as never)
  await host.tick(wait)
}
async function widget(w: Worker, id: string, size: Json = { size: 'S', w: 170, h: 118 }, wait = 600, more: Json = {}) {
  host = await app(w, more)
  await host.mountWidget(id, {}, size as never)
  await host.tick(wait)
  return read(host, `home-${id}`)
}
/** How many of them turn. */
function turning(): number {
  let n = 0
  const walk = (node: unknown): void => {
    if (Array.isArray(node)) {
      node.forEach(walk)
      return
    }
    if (!node || typeof node !== 'object') return
    const of = node as { type?: string; slots?: object }
    if (of.type === 'Spinner') n++
    Object.values(of.slots ?? {}).forEach(walk)
  }
  walk(host.tree())
  return n
}
/** A second team whose projects are refused from the start. */
function withLabs(w: Worker): Worker {
  const labs = { ...TEAM, id: 'team-labs', name: 'Labs', slug: 'labs' }
  w.status = status({ connection: { ...(status().connection as Json), teams: [TEAM, labs] } })
  w.cloud.refused['/teams/team-labs/projects/summary'] = BROKE
  return w
}

describe('the machines', () => {
  it.each([PHONE, DESK])('have space only where every one was read, $width wide', async (env) => {
    const w = all()
    await open(w, 'machines', { id: 'supp-prod' }, env)
    expect(read(host, 'house-title')).toEqual(['Every room has space'])
  })
  it.each([PHONE, DESK])('aren’t said to have space when no memory can be read, $width wide', async (env) => {
    const w = all()
    w.cloud.refused['/machines/usage'] = BROKE
    await open(w, 'machines', { id: 'cour-prod' }, env)
    expect(read(host, 'house-title')).toEqual(['How full it is can’t be read'])
    expect(read(host).join(' ')).not.toMatch(/has space|full (any|in)/)
  })
  it('are full by iii cloud’s clock, and not by the one of a device that is hours ahead', async () => {
    const left = async (off: number) => {
      await open(all(inside(), world()), 'machines', { id: 'cour-prod' }, PHONE, 600, { now: NOW + off })
      const out = [read(host, 'house-title'), read(host, 'left:live')]
      host.dispose()
      return out
    }
    const here = await left(0)
    expect(here[1].join('')).toMatch(/^full in \d+ min/)
    expect(await left(3 * HOUR)).toEqual(here)
    expect(await left(-26 * HOUR)).toEqual(here)
    await open(all(), 'root', {})
  })
  it('say the same on Home with such a clock', async () => {
    const said = async (off: number) => {
      const out = await widget(all(inside(), world()), 'memory', undefined, 600, { now: NOW + off })
      host.dispose()
      return out.filter((t) => !/ old$/.test(t))
    }
    const here = await said(0)
    expect(here.join(' ')).toMatch(/%.*Full in about/)
    expect(await said(3 * HOUR)).toEqual(here)
    await open(all(), 'root', {})
  })
})

describe('what is kept', () => {
  it('names the one that wasn’t read, in the biggest line', async () => {
    const of = inside()
    of.stores['cour-prod'] = [
      postgres(iso(NOW - MINUTE), 3, 20),
      { ...queue(iso(NOW - MINUTE), 0, 0), reading: null, id: 'store-emails', alias: 'emails' },
    ] as Json[]
    await open(all(of), 'data', { id: 'cour-prod' })
    expect(read(host).join('\n')).toContain('Queue wasn’t read yet, nothing else is close to full')
  })
  const emails = (reading: Json | null): Inside => {
    const of = inside()
    const bindings = [{ environment_id: 'cour-prod', alias: 'emails', credential_id: 'login-emails' }]
    const q = queue(iso(NOW - MINUTE), 128, 3) as Json
    of.stores['cour-prod'].push({
      ...q,
      reading: reading && { ...(q.reading as Json), ...reading },
      id: 'store-emails',
      alias: 'emails',
      bindings,
    })
    return of
  }
  it.each([
    null,
    { messages_ready: null, messages_unacknowledged: null },
  ])('is a queue on Home that wasn’t read, and not one that isn’t there', async (reading) => {
    expect(await widget(all(emails(reading), world()), 'queue')).toEqual(['courier', 'It wasn’t read yet'])
  })
  it('says nothing of who takes them where only that wasn’t read', async () => {
    const said = await widget(all(emails({ messages_unacknowledged: null }), world()), 'queue')
    expect(said).toContain('128')
    expect(said.join(' ')).not.toMatch(/nobody|worked on|behind/i)
  })
  it('says that nobody takes them where that was read, and nothing of a queue where there is none', async () => {
    expect(await widget(all(emails({ messages_unacknowledged: 0 }), world()), 'queue')).toContain('Nobody takes them')
    host.dispose()
    expect(await widget(all(inside(), world()), 'queue')).toContain('It has no queue')
  })
  it('says how old an old reading is, and nothing of now', async () => {
    const said = await widget(
      all(emails({ messages_unacknowledged: 0, read_at: iso(NOW - 3 * HOUR) }), world()),
      'queue',
    )
    expect(said.join(' ')).toContain('read 3 hours ago')
    expect(said.join(' ')).not.toContain('Nobody')
  })
})

describe('the values of several projects', () => {
  const refusing = (which: RegExp): Worker => {
    const of = inside()
    for (const e of Object.keys(of.values))
      of.values[e].GIFT_CARD_SIGNING_KEY = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' } as never
    of.values['supp-prod'].CHAT_WEBHOOK_SECRET = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' } as never
    const w = all(of)
    const was = w.more['iii-cloud::values']
    w.more['iii-cloud::values'] = (p, h) => {
      if (which.test(String(p.environment_id))) throw new HostError('INTERNAL', 'Something broke.')
      return was(p, h)
    }
    return w
  }
  const EVERY = 1
  const PRODUCTION = 2
  const wall = async (which: RegExp, scope: number) => {
    await open(refusing(which), 'values', { id: 'shop-prod' }, DESK, 1000)
    await host.select('scope', scope)
    await host.tick(20_000)
    return [...read(host, 'wall-title'), ...read(host, 'wall-count')].join('. ')
  }
  it('miss nothing, or as much as was found, where all of them were read', async () => {
    expect(await wall(/^nothing$/, PRODUCTION)).toMatch(
      /^Nothing is missing\. \d+ names in 4 environments of 4 projects$/,
    )
    host.dispose()
    expect(await wall(/^nothing$/, EVERY)).toMatch(/^1 missing\. \d+ names in 8 environments of 4 projects$/)
  })
  it('name the environment that can’t be read, and don’t count it', async () => {
    expect(await wall(/^cour-prod$/, PRODUCTION)).toMatch(
      /^courier production can’t be read\. \d+ names in 3 environments of 3 projects$/,
    )
  })
  it('aren’t said to be set by nobody there', async () => {
    await wall(/^cour-prod$/, PRODUCTION)
    expect(read(host, 'set-when')).toEqual([
      'WHEN IT WAS SET',
      ...['shop', 'Ana', 'courier', 'can’t be read', 'docs', 'by nobody', 'support', 'by nobody'],
    ])
  })
  it('don’t wait for ever for a project that can’t be read', async () => {
    const said = await wall(/^cour-/, EVERY)
    expect(said).toMatch(/courier production and courier staging can’t be read\. .* of 3 projects$/)
    host.dispose()
    expect(await wall(/^(cour|supp)-/, EVERY)).toMatch(/^\d environments can’t be read\. .* of 2 projects$/)
  })
})

describe('the log', () => {
  it('is said to be too much for an older worker on Home, and doesn’t turn for ever', async () => {
    const w = all(inside(), world())
    w.without.add('iii-cloud::logs::said')
    const said = await widget(w, 'repeats', { size: 'M', w: 352, h: 118 }, 2 * MINUTE)
    expect(said).toContain('The iii-cloud worker on this computer is too old for it.')
    expect(turning()).toBe(0)
  })
  it('says that nothing went wrong only of all of it', async () => {
    const w = all(inside(), world())
    w.without = new Set()
    const none = { groups: [], read: 0, whole: { problems: true, others: false } }
    w.more['iii-cloud::logs::said'] = () => none
    expect(await widget(w, 'repeats', { size: 'M', w: 352, h: 118 })).toContain('Nothing went wrong in 3 hours')
    host.dispose()
    w.more['iii-cloud::logs::said'] = () => ({
      ...none,
      read: 40_000,
      whole: { problems: false, others: false },
      capped: { at: iso(NOW - HOUR), reason: 'lines', message: 'Not all of it was read.' },
    })
    expect(await widget(w, 'repeats', { size: 'M', w: 352, h: 118 })).toContain(
      'Nothing went wrong in the 40,000 lines that were read. There are more',
    )
  })
  it('says how much was read where nothing was found in it', async () => {
    const w = all(inside(), world())
    w.without = new Set()
    w.more['iii-cloud::logs::said'] = () => ({
      groups: [],
      read: 40_000,
      whole: { problems: true, others: false },
      capped: { at: null, reason: 'lines', message: 'Every line marked as a warning or an error was read.' },
    })
    await open(w, 'logs', { id: 'cour-prod' })
    expect(read(host, 'nothing').slice(0, 2)).toEqual([
      'Nothing in the 40,000 lines that were read',
      'Every line marked as a warning or an error was read.',
    ])
  })
  it.each([
    PHONE,
    DESK,
  ])('says that its hours can’t be counted, and doesn’t read them for ever, $width wide', async (env) => {
    const w = all(inside(), world())
    w.without = new Set()
    w.more['iii-cloud::logs::said'] = (p) => answerSaid(p as Json)
    w.cloud.refused['/logs/histogram'] = BROKE
    await open(w, 'logs', { id: 'cour-prod', view: 'lines' }, env)
    if (tagged(host, 'view:lines').length) await host.press('view:lines')
    await host.tick(MINUTE)
    const said = read(host).join('\n')
    expect(said).toContain('Couldn’t count these hours')
    expect(said).not.toMatch(/Reading these hours|Nothing went wrong/)
  })
})

describe('the configuration', () => {
  it('isn’t one that nobody changed when its versions can’t be read', async () => {
    const w = all(inside(), world())
    w.status = status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role: 'viewer' }] } })
    w.cloud.refused['/config/versions'] = BROKE
    await open(w, 'config', { id: 'cour-prod' })
    expect(read(host, 'in-view')).toEqual(['Its versions can’t be read: iii cloud has a problem of its own'])
  })
})

describe('an answer in a shape this app doesn’t know', () => {
  const odd = (end: string): Worker => {
    const w = all(inside(), world())
    const was = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) =>
      String(p.path).endsWith(end) ? { status: 200, body: { page: { items: [] } } } : was(p, h)
    return w
  }
  it.each([PHONE, DESK])('is no environment without versions, $width wide', async (env) => {
    await open(odd('/deployments'), 'env', { id: 'docs-prod', tab: 'deploys' }, env, 2000)
    const said = read(host).join('\n')
    expect(said).toContain('can’t read')
    expect(said).not.toMatch(/Push to main|first version|Nothing went live/)
  })
  it.each([PHONE, DESK])('is no project where nobody changed anything, $width wide', async (env) => {
    await open(odd('/activity'), 'activity', { project: 'courier' }, env, 2000)
    const said = read(host).join('\n')
    expect(said).toContain('can’t read')
    expect(said).not.toMatch(/0 changes|Nobody changed|Nothing (was changed|broke)/)
  })
})

describe('what isn’t found while a team can’t be read', () => {
  it('may be there: it isn’t said to be deleted', async () => {
    await open(withLabs(all()), 'env', { id: 'labs-prod' })
    expect(read(host, 'gone')).toEqual(['It can’t be read', 'iii cloud doesn’t answer for Labs, where it may be.'])
    host.dispose()
    await open(all(), 'env', { id: 'labs-prod' })
    expect(read(host, 'gone')).toEqual([
      'It isn’t here any more',
      'This environment was deleted, or you can’t open it.',
    ])
  })
  it('is no "nothing is running" on Home', async () => {
    for (const labs of [false, true])
      for (const id of ['memory', 'queue', 'repeats']) {
        const w = labs ? withLabs(all()) : all()
        for (const e of w.cloud.projects.flatMap((p) => p.envs)) e.status = 'stopped'
        expect(await widget(w, id, { size: 'M', w: 352, h: 118 }), id).toEqual([
          labs ? 'Labs can’t be read' : 'Nothing is running',
        ])
        host.dispose()
      }
    await open(all(), 'root', {})
  })
  it('isn’t in how many projects there are', async () => {
    await open(all(), 'root', {})
    expect(host.prop('root', 'subtitle')).toBe('Acme · 4 projects, 8 environments')
    host.dispose()
    // How many Labs has nobody knows: the count is Acme's.
    await open(withLabs(all()), 'root', {})
    expect(host.prop('root', 'subtitle')).toBe('Acme · 4 projects, 8 environments')
  })
  it('is no week in which nothing went live', async () => {
    const said = await widget(withLabs(all()), 'week', { size: 'L', w: 352, h: 300 })
    expect(said[0]).toMatch(/^(At least \d+ went live|Nothing that was read went live)$/)
    expect(said).toContain('Couldn’t read Labs')
  })
})

describe('what is read again while something is on its way', () => {
  const minute = async (of: Inside, page: string): Promise<string[]> => {
    await open(all(of, world()), page, { id: 'cour-prod' }, PHONE, 5000)
    const before = paths(host).length
    await host.tick(MINUTE)
    return paths(host)
      .slice(before)
      .map((x) => x.replace(/^.*\/(environments|projects)\/[^/]+/, ''))
  }
  const times = (all: readonly string[], end: string) => all.filter((x) => x === end).length
  /** A few times at first, and then as rarely as all else (`cost.test.ts`). */
  const SOON = 3
  it('is the configuration, and not who changed what in the project', async () => {
    const of = inside()
    const versions = of.config['cour-prod'].versions
    versions[versions.length - 1].status = 'pending'
    const asked = await minute(of, 'config')
    expect(times(asked, '/config/versions')).toBeGreaterThanOrEqual(SOON)
    expect(times(asked, '/activity')).toBeLessThan(2)
  })
  it('is the machine that moves, and not all of the environment', async () => {
    const of = inside()
    of.machines['cour-prod'].groups[1].more.operation = { generation: 'a', state: 'applying', requested_size: '1x' }
    const asked = await minute(of, 'machines')
    expect(times(asked, '/machines')).toBeGreaterThanOrEqual(SOON)
    expect(times(asked, '/traffic')).toBeLessThan(3)
    expect(times(asked, '/deployments')).toBeLessThan(3)
  })
})

describe('a worker that leaves and is there again', () => {
  const SECOND = 1000
  const OLD = /too old|doesn’t answer now/
  const GONE = 'Couldn’t read Acme: The iii-cloud worker here doesn’t answer now'
  /** Nothing it had is there from `from` for so long, by the clock of the test. */
  function leaves(w: Worker, from: number, ms: number): Worker {
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, on) => {
      if (on.clock >= from && on.clock < from + ms)
        throw new HostError('function_not_found', 'Function not found: iii-cloud::api')
      return api(p, on)
    }
    return w
  }
  const summaries = () => paths(host).filter((p) => p.endsWith('/projects/summary')).length
  /** What is said each half of a second until `to`, once each. */
  async function until(to: number): Promise<string[]> {
    const out = new Set<string>()
    while (host.clock < to) {
      await host.tick(SECOND / 2)
      for (const line of read(host)) if (OLD.test(line) || /^Couldn’t read/.test(line)) out.add(line)
    }
    return [...out]
  }

  it.each([
    ['root', {}],
    ['env', { id: 'cour-prod' }],
    ['machines', { id: 'cour-prod' }],
  ])('is no word on %s where the app never noticed: it is asked once more', async (page, params) => {
    // Every reading of a minute, one of them in the seconds without it, whichever that is.
    for (const at of [28, 30, 58, 60]) {
      await open(leaves(all(inside(), world()), NOW + at * SECOND, 2 * SECOND), page, params)
      expect(await until(NOW + 3 * MINUTE)).toEqual([])
      expect(read(host).join(' ')).not.toMatch(OLD)
      if (at < 60) host.dispose()
    }
  })
  it('is read at once when the app has it again, whatever was said of it', async () => {
    const from = NOW + 29 * SECOND
    await open(leaves(all(inside(), world()), from, 20 * SECOND), 'root', {})
    // Nobody noticed yet, and it is gone for longer than a moment: that is said, with what was read before.
    expect(await until(from + 8 * SECOND)).toEqual([GONE])
    expect(tagged(host, 'env:').length).toBeGreaterThan(0)
    await host.env({ online: false })
    await until(from + 21 * SECOND)
    const asked = summaries()
    await host.env({ online: true })
    await host.tick(SECOND)
    expect(summaries()).toBe(asked + 1)
    expect(read(host).join(' ')).not.toMatch(OLD)
    // It has its turn again, and no other.
    await host.tick(20 * SECOND)
    expect(summaries()).toBe(asked + 1)
  })
  it('is read again within seconds where it was gone for longer, and the app never noticed', async () => {
    const from = NOW + 29 * SECOND
    await open(leaves(all(inside(), world()), from, 10 * SECOND), 'root', {})
    expect(await until(from + 9 * SECOND)).toEqual([GONE])
    await until(from + 25 * SECOND)
    expect(read(host).join(' ')).not.toMatch(OLD)
  })
  it('is said to be too old where it doesn’t have it, asked twice and then every five minutes', async () => {
    const w = leaves(all(inside(), world()), NOW, Number.POSITIVE_INFINITY)
    await open(w, 'root', {}, PHONE, 2 * SECOND)
    expect([summaries(), read(host).join(' ')]).toEqual([1, expect.not.stringMatching(OLD)])
    await host.tick(2 * SECOND)
    expect([summaries(), read(host).join(' ')]).toEqual([2, expect.stringMatching(/too old for it/)])
    await host.tick(4 * MINUTE)
    expect(summaries()).toBe(2)
    await host.tick(MINUTE)
    expect(summaries()).toBe(3)
  })
  it('is no word on Home either', async () => {
    const w = leaves(all(inside(), world()), NOW, 2 * SECOND)
    expect((await widget(w, 'needs', { size: 'M', w: 352, h: 118 }, 5 * SECOND)).join(' ')).not.toMatch(OLD)
    expect(read(host, 'need-title').length).toBe(1)
  })
})
