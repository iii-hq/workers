/** What iii cloud puts on Home, at each size the gallery offers: one thing at a glance, and the way to its page. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, paths, read, tagged, type Worker, worker } from './fake'
import { cameBack, hand, mended } from './hands'
import { giveInside, inside, SECRET } from './inside'
import { answerSaid } from './logs'
import { queue } from './machines'
import { at, crowd, deployment, HOUR, iso, type Json, MINUTE, NOW, status, type World, world } from './world'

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
type Size = keyof typeof CELLS
/** Every one of them, with its sizes. */
const ALL: [string, readonly Size[]][] = [
  ['needs', ['M', 'S', 'L']],
  ['serving', ['S', 'M']],
  ['day', ['M', 'L']],
  ['everyone', ['L', 'XL']],
  ['speed', ['S']],
  ['memory', ['S']],
  ['week', ['L', 'XL']],
  ['repeats', ['L', 'M']],
  ['queue', ['S']],
]
/** A worker that can all of it, and an environment with a queue nobody works on. */
function whole(cloud: World = world()): Worker {
  const of = inside()
  const bindings = [{ environment_id: 'cour-prod', alias: 'emails', credential_id: 'login-emails' }]
  of.stores['cour-prod'].push({ ...queue(iso(NOW - MINUTE), 128, 0), id: 'store-emails', alias: 'emails', bindings })
  const w = giveInside(worker(cloud), of)
  w.without = new Set()
  w.more['iii-cloud::logs::said'] = (p) => answerSaid(p as Json)
  return w
}
async function home(id: string, size: Size, params: Json = {}, w: Worker = whole(), storage: Json = {}) {
  host = await app(w, { storage: storage as never })
  const inst = await host.mountWidget(id, params as never, CELLS[size])
  await host.tick(600)
  return inst
}
const there = (tag: string) => host.findAll(tag).length > 0
const frame = (id: string) => {
  const { title, subtitle, badge, tone, open, openParams } = host.find(`home-${id}`).props as Json
  return { title, subtitle, badge, tone, open, openParams }
}
const said = (id: string) => read(host, `home-${id}`)
const top = () => {
  const c = host.deck[host.deck.length - 1]
  return c && [c.name, c.params]
}

type Node = ReturnType<TestHost['find']>

describe('every widget', () => {
  for (const [id, sizes] of ALL) {
    it(`${id} begins with nothing read, and with no error`, async () => {
      host = await app(whole())
      await host.mountWidget(id, {}, CELLS[sizes[0]])
      expect(host.errors).toEqual([])
      await host.tick(600)
      expect(host.errors).toEqual([])
    })

    it(`${id} takes its sizes in place, and asks nothing again`, async () => {
      const inst = await home(id, sizes[0])
      const before = paths(host).length
      for (const size of sizes) {
        await host.resizeWidget(inst, CELLS[size])
        await host.tick(50)
        expect(host.find(`home-${id}`).type).toBe('Widget')
        expect(there('in-the-way'), size).toBe(false)
      }
      expect(paths(host)).toHaveLength(before)
    })

    it(`${id} says what stands in the way, and leads there`, async () => {
      const way = async (w: Worker) => {
        await home(id, sizes[0], {}, w)
        const out = [read(host, 'in-the-way'), frame(id).open]
        host.dispose()
        return out
      }
      const { connection } = status()
      const out = { ...(connection as Json), status: 'signed_out', user: null, teams: [] }
      // Its own page where it is about all of them, and the one of what needs you where it is about one.
      const to = { everyone: 'day', week: 'week' }[id] ?? 'needs'
      expect(await way({ ...whole(), status: status({ connection: out }) })).toEqual([['Sign in to see it here'], to])
      expect(await way(whole(world({ projects: [] })))).toEqual([['No project yet'], to])
      const down = world()
      down.refused = { '/projects/summary': { status: 503, code: 'X', message: 'x' } }
      expect(await way(whole(down))).toEqual([['Couldn’t read your projects'], to])
      await home(id, sizes[0])
    })

    it(`${id} asks once a minute at most, and nothing while Home isn’t seen`, async () => {
      await home(id, sizes[0])
      const first = paths(host).length
      await host.tick(10 * MINUTE)
      const each = new Map<string, number>()
      for (const p of paths(host).slice(first)) each.set(p, (each.get(p) ?? 0) + 1)
      expect(Math.max(...each.values())).toBeLessThanOrEqual(11)
      await host.env({ visible: false })
      const hidden = paths(host).length
      await host.tick(20 * MINUTE)
      expect(paths(host)).toHaveLength(hidden)
    })

    it(`${id} keeps what it had while iii cloud can’t be read, and says how old that is`, async () => {
      const w = whole()
      await home(id, sizes[0], {}, w)
      const age = () => /^(.+) old$/.exec(String(frame(id).badge))?.[1]
      expect(age()).toBeUndefined()
      const before = said(id)[0]
      await host.env({ visible: false })
      await host.tick(20 * MINUTE)
      w.cloud.refused = { '': { status: 503, code: 'X', message: 'x' } }
      await host.env({ visible: true })
      await host.tick(2 * MINUTE)
      expect(there('in-the-way')).toBe(false)
      expect(said(id)).toContain(before)
      // The projects say themselves until when they were counted: two minutes before they were read.
      expect(age()).toMatch(/^2[1-4] min$/)
      // It grows while the device is offline, when nothing is even asked.
      await host.env({ online: false })
      await host.tick(60 * MINUTE)
      expect(age()).toMatch(/^1 h 2[1-4] min$/)
      w.cloud.refused = {}
      await host.env({ online: true })
      await host.tick(6 * MINUTE)
      expect(age()).toBeUndefined()
    })

    it(`${id} never says a secret, nor anything about money`, async () => {
      for (const size of sizes) {
        await home(id, size)
        const words = JSON.stringify(host.find(`home-${id}`))
        expect(words.length).toBeGreaterThan(200)
        expect(words).not.toContain(SECRET)
        expect(words).not.toMatch(/\$\d|price|invoice|upgrade|trial|billing/i)
        if (size !== sizes[sizes.length - 1]) host.dispose()
      }
    })
  }

  it('is about the one chosen, says which it is when that isn’t production, and that it is gone when it is', async () => {
    for (const [id, sizes] of ALL.filter(([id]) => !['needs', 'everyone', 'week'].includes(id))) {
      const inst = await home(id, sizes[0], { environment: 'shop-stg' })
      expect(frame(id).title, id).toBe('shop staging')
      await host.setWidgetParams(inst, { environment: 'shop-prod' })
      await host.tick(600)
      expect(frame(id).title, id).toBe('shop')
      await host.setWidgetParams(inst, { environment: 'was-here' })
      await host.tick(200)
      expect(read(host, 'in-the-way'), id).toEqual(['It isn’t here any more'])
      host.dispose()
    }
    await home('needs', 'S')
  })

  it('draws thirty projects and a very long name', async () => {
    const cloud = crowd()
    cloud.projects[2].name = 'a-very-long-name-that-somebody-gave-to-a-project-in-a-hurry-1'
    for (const [id, sizes] of ALL) {
      for (const size of sizes) {
        await home(id, size, {}, whole(cloud))
        expect(there('in-the-way'), `${id} ${size}`).toBe(false)
        host.dispose()
      }
    }
    await home('everyone', 'L', {}, whole(cloud))
    // What has no room is counted, never cut without a word.
    expect(tagged(host, 'lane:', 'home-everyone')).toHaveLength(8)
    expect(said('everyone').at(-1)).toBe('81 more')
    host.dispose()
    for (const [i, id] of cloud.projects
      .slice(4)
      .flatMap((p) => p.envs.map((e) => e.id))
      .entries())
      cloud.deployments[id][0].created_at = iso(at(-2) + i * MINUTE)
    await home('week', 'L', {}, whole(cloud))
    expect(read(host, 'week-text')[0]).toMatch(/ Of a day, the newest \d+ are drawn\.$/)
  })

  it('all of them on Home ask for a thing once, and fewer than ten a minute', async () => {
    host = await app(whole())
    for (const [id, sizes] of ALL) await host.mountWidget(id, {}, CELLS[sizes[0]])
    await host.tick(600)
    const first = called(host, 'iii-cloud::api').map((p) => JSON.stringify([p.path, p.query]))
    expect([...first].sort()).toEqual([...new Set(first)].sort())
    await host.tick(10 * MINUTE)
    expect((paths(host).length - first.length) / 10).toBeLessThan(10)
  })

  it('none of them goes round in circles by a clock that goes on while it draws, as the real one does', async () => {
    const w = whole()
    host = await app(w)
    let t = NOW
    Object.defineProperty(host, 'clock', { get: () => ++t, set: (v: number) => void (t = v) })
    for (const [id, sizes] of ALL) await host.mountWidget(id, {}, CELLS[sizes[0]])
    await host.tick(600)
    w.cloud.refused = { '': { status: 503, code: 'X', message: 'x' } }
    await host.tick(7 * MINUTE)
    for (const [id] of ALL) expect(frame(id).badge, id).toMatch(/ old$/)
    expect(host.failed).toBeNull()
  })

  it('in the lowest cell of the apps nothing it says is over its edge', async () => {
    // Every line as tall as the apps draw it, and what holds them as they lay it out: down, across, one over another.
    const LINE: Record<string, number> = { display: 1.1, strong: 20 }
    const under = (n: Node) => Object.values(n.slots ?? {}).flat()
    const tall = (n: Node): number => {
      const p = (n.props ?? {}) as Json
      const inside = under(n).map(tall)
      const sum = inside.reduce((a, b) => a + b, 0) + Number(p.gap ?? 0) * Math.max(0, inside.length - 1)
      if (typeof p.height === 'number' && p.height > 0) return p.height
      if (n.type === 'Text')
        return p.role === 'display' ? Math.ceil(Number(p.size) * LINE.display) : (LINE[String(p.role)] ?? 16)
      if (n.type === 'Button') return 32
      if (n.type === 'Badge') return 24
      if (n.type === 'Row' || n.type === 'Box') return Math.max(0, ...inside)
      const [top, , foot] = Array.isArray(p.padding) ? p.padding : [p.padding ?? 0, 0, p.padding ?? 0]
      return sum + Number(top) + Number(foot ?? top)
    }
    const LOW = { S: { size: 'S', w: 126, h: 86 }, M: { size: 'M', w: 290, h: 86 } } as const
    for (const [id, sizes] of ALL)
      for (const size of sizes.filter((s): s is 'S' | 'M' => s === 'S' || s === 'M')) {
        const params = id === 'queue' ? { environment: 'cour-prod' } : {}
        const seen = Array.from({ length: 12 }, (_, i) => [NOW - i * 10 * MINUTE, 128 - i * 4])
        const inst = await home(id, size, params, whole(), { 'queue cour-prod store-emails': seen })
        await host.resizeWidget(inst, LOW[size])
        await host.tick(50)
        expect(there('in-the-way')).toBe(false)
        const all = under(host.find(`home-${id}`)).map(tall)
        expect(all, `${id} ${size}`).toHaveLength(1)
        expect(all[0], `${id} ${size}`).toBeGreaterThan(30)
        expect(all[0], `${id} ${size}`).toBeLessThanOrEqual(86)
        host.dispose()
      }
  })
})

describe('what needs you', () => {
  it('has what came back once its agent was done, and never a tick beside it', async () => {
    const back = () => {
      const w = whole(mended())
      w.more['iii-cloud::handoffs'] = () => ({ handoffs: [cameBack()] })
      return w
    }
    await home('needs', 'L', {}, back())
    const row = host.find('need:again:hand-courier-7c1e')
    expect(JSON.stringify(row)).toContain('tracker ran out of memory again')
    expect(JSON.stringify(row)).not.toMatch(/circle-check|success/)
    host.dispose()
    await home('needs', 'M', {}, back())
    expect(frame('needs')).toMatchObject({ title: 'courier production', tone: 'danger', open: 'agent' })
    expect(read(host, 'answer')).toEqual(['See what came back'])
    expect(read(host, 'need-title')).toEqual(['tracker ran out of memory again'])
    await host.press('answer')
    expect(top()).toEqual(['agent', { id: 'hand-courier-7c1e' }])
    host.dispose()
    // Put away in the app, Home tells it no more.
    await home('needs', 'L', {}, back(), { 'seen back': ['hand-courier-7c1e'] })
    expect(tagged(host, 'need:').filter((id) => id.startsWith('again:'))).toEqual([])
    expect(read(host).join(' ')).not.toMatch(/came back/i)
  })
  it('says the worst, and its button opens the page that has the hold: nothing is changed from Home', async () => {
    await home('needs', 'M')
    expect(frame('needs')).toMatchObject({ title: 'courier production', badge: '1 of 2', tone: 'danger', open: 'back' })
    expect(said('needs')).toEqual([
      'courier production',
      '1 of 2',
      'tracker keeps running out of memory',
      'It began 16 minutes after #57 went live. 1 request in 12 fails.',
      'Back to #56…',
      'Next',
    ])
    await host.press('answer')
    expect(top()).toEqual(['back', { env: 'cour-prod' }])
    expect(called(host, 'iii-cloud::api::write')).toEqual([])
  })

  it('goes on to the next by a press only, and starts at the worst again when Home is seen again', async () => {
    const w = whole()
    await home('needs', 'M', {}, w)
    await host.tick(5 * MINUTE)
    expect(frame('needs').title).toBe('courier production')
    await host.press('next')
    expect(frame('needs')).toMatchObject({ title: 'support production', badge: '2 of 2', open: 'deploy' })
    expect(said('needs')).toContain('Give the value…')
    await host.tick(5 * MINUTE)
    expect(frame('needs').title).toBe('support production')
    await host.env({ visible: false })
    await host.env({ visible: true })
    await host.tick(200)
    expect(frame('needs').title).toBe('courier production')
  })

  it('keeps the one it tells when something worse comes up under a finger', async () => {
    const w = whole()
    w.cloud.calm = NOW - HOUR
    w.cloud.projects[0].envs[0].looping = []
    w.cloud.projects[0].envs[0].health = 'healthy'
    w.cloud.days['cour-prod'] = w.cloud.days['supp-stg']
    await home('needs', 'M', {}, w)
    expect(frame('needs').title).toBe('support production')
    w.cloud.projects[2].envs[0].health = 'down'
    await host.tick(3 * MINUTE)
    expect(frame('needs')).toMatchObject({ title: 'support production', badge: '2 of 2' })
  })

  it('counts them in the small one, lists them in the large one, and is calm where nothing does', async () => {
    const w = whole()
    const inst = await home('needs', 'S', {}, w)
    expect(said('needs')).toEqual(['2', 'need you', 'courier and support'])
    await host.resizeWidget(inst, CELLS.L)
    expect(tagged(host, 'need:', 'home-needs')).toHaveLength(2)
    expect(read(host, 'needs-title')).toEqual(['2 need you'])
    host.dispose()
    const calm = world({ projects: world().projects.slice(3) })
    await home('needs', 'S', {}, whole(calm))
    expect(read(host, 'calm')).toEqual(['Nothing needs you'])
  })
})

describe('what serves', () => {
  it('says the number, whole, and since when', async () => {
    await home('serving', 'S', { environment: 'cour-prod' })
    expect(read(host, 'number')).toEqual(['#57'])
    expect(read(host, 'serving-for')).toEqual(['serving for 1 h 18 min'])
    expect(frame('serving')).toMatchObject({ open: 'env', openParams: { id: 'cour-prod', tab: 'deploys' } })
  })

  it('without a choice, is about the one with a version on its way, and shows its stages where there is room', async () => {
    const w = whole()
    const inst = await home('serving', 'S', {}, w)
    expect(said('serving')).toEqual(['shop', '#212', '#214 is on its way'])
    await host.resizeWidget(inst, CELLS.M)
    expect(read(host, 'going')).toEqual(['#214 is going live'])
    expect(read(host, 'going-at')).toEqual(['It is starting the workers, 3 of 5'])
    expect(frame('serving')).toMatchObject({
      open: 'deploy',
      openParams: { env: 'shop-prod', id: 'dep-shop-prod-214' },
    })
    // Live: the medium one says what serves, as the small one.
    const all = w.cloud.deployments['shop-prod']
    all[1].current = false
    Object.assign(all[0], { status: 'ready', current: true, finished_at: iso(NOW + MINUTE) })
    await host.tick(2 * MINUTE)
    expect(there('going')).toBe(false)
  })
})

describe('its day, its speed, its memory', () => {
  it('has the versions over the bars in both sizes, and what failed in words', async () => {
    const inst = await home('day', 'M')
    expect(read(host, 'day-text')[0]).toMatch(/, #57 serves$/)
    const marks = () =>
      said('day')
        .filter((t) => /^#5[67]$/.test(t))
        .sort()
    expect(marks()).toEqual(['#56', '#57'])
    await host.resizeWidget(inst, CELLS.L)
    expect(marks()).toEqual(['#56', '#57'])
  })

  it('says how many of a hundred are quick', async () => {
    await home('speed', 'S')
    expect(read(host, 'speed-text')[0]).toMatch(/^\d+ of 100 within 0\.3 s$/)
    expect(frame('speed')).toMatchObject({ open: 'speed', openParams: { id: 'cour-prod' } })
  })

  it('says how full, of what, and when it would be', async () => {
    await home('memory', 'S')
    expect(read(host, 'share')[0]).toMatch(/^\d+%$/)
    expect(read(host, 'memory-text')[0]).toMatch(/^tracker, of 1 GiB\. (Full in about \d+ minutes?|Full by now)$/)
  })
  it('counts down to nothing once another version doesn’t fill it', async () => {
    await home('memory', 'S', { environment: 'cour-prod' }, whole(mended()))
    expect([read(host, 'share'), read(host, 'memory-text')]).toEqual([['38%'], ['tracker, of 1 GiB']])
  })
})

describe('its queue', () => {
  it('says how many wait and that nobody takes them', async () => {
    await home('queue', 'S')
    expect(said('queue')).toEqual(['courier', '128', 'wait in emails', 'Nobody takes them'])
    expect(there('seen-here')).toBe(false)
  })

  it('draws how it grew from what this device saw, and keeps that for the next time', async () => {
    const seen = [
      [NOW - 40 * MINUTE, 12],
      [NOW - 20 * MINUTE, 70],
    ]
    await home('queue', 'S', {}, whole(), { 'queue cour-prod store-emails': seen })
    expect(JSON.stringify(host.find('home-queue'))).toContain('How many waited, over two hours')
    expect(read(host, 'seen-here')).toEqual(['seen from this device'])
    expect(host.storage.get('queue cour-prod store-emails')).toEqual([...seen, [NOW - MINUTE, 128]])
  })
})

describe('what the log repeats', () => {
  it('leads to its request and to the page that hands it over: nothing starts from Home', async () => {
    const w = whole()
    w.more['iii-cloud::handoffs'] = () => ({ handoffs: [hand()] })
    await home('repeats', 'M', {}, w)
    await host.press('hand-over')
    expect(top()?.[0]).toBe('env')
    expect(top()?.[1]).toMatchObject({ id: 'cour-prod' })
    if (there('its-request')) {
      await host.press('its-request')
      expect(top()?.[0]).toBe('request')
    }
    expect(called(host, 'iii-cloud::handoff')).toEqual([])
  })

  it('has no button for what the worker can’t do', async () => {
    const w = whole()
    w.without = new Set(['iii-cloud::handoff'])
    await home('repeats', 'M', {}, w)
    expect(there('hand-over')).toBe(false)
  })
})

describe('its day', () => {
  it('says how old its own count is where it is refused, and takes the projects’ once they have a newer one', async () => {
    const w = whole(mended())
    // The projects were counted before it was.
    w.cloud.counted = NOW - 5 * MINUTE
    await home('day', 'M', { environment: 'cour-prod' }, w)
    expect(frame('day').badge).toBeUndefined()
    w.cloud.refused['/cour-prod/traffic'] = { status: 503, code: 'DOWN', message: 'x' }
    await host.tick(10 * MINUTE)
    expect(frame('day').badge).toMatch(/^\d+ min old$/)
    w.cloud.counted = NOW + 8 * MINUTE
    await host.tick(2 * MINUTE)
    expect(frame('day').badge).toBeUndefined()
  })
})

describe('the week', () => {
  const asked = () =>
    called(host, 'iii-cloud::api').filter((p) => /\/deployments$/.test(String(p.path)) && !!(p.query as Json)?.since)
  it('says what every project sent up in seven days, and opens each one’s part of it', async () => {
    await home('week', 'L')
    const [title] = read(host, 'week-title')
    expect(title).toMatch(/^\d+ went live$/)
    expect(read(host, 'week-text')[0]).toMatch(
      /^1 failed, another went live within a day\. 1 waits, 1 is on its way\.$/,
    )
    expect(frame('week').open).toBe('week')
  })

  it('asks each environment once, only for these days, and only where something went up', async () => {
    const w = whole()
    for (const d of w.cloud.deployments['docs-prod']) d.created_at = iso(at(-30))
    await home('week', 'L', {}, w)
    const first = asked()
    expect(first.map((p) => p.path)).not.toContain('/teams/team-acme/environments/docs-prod/deployments')
    expect(new Set(first.map((p) => p.path)).size).toBe(first.length)
    for (const p of first) expect(Date.parse(String((p.query as Json).since))).toBe(NOW - 7 * 24 * HOUR)
  })

  it('keeps on the device what is over, and asks again only where something moves', async () => {
    const w = whole()
    await home('week', 'L', {}, w)
    const title = read(host, 'week-title')
    await host.tick(1000)
    const kept = Object.fromEntries(host.storage)
    expect(Object.keys(kept.week as object)).toContain('cour-prod')
    host.dispose()
    // The next time Home is opened: what is on its way and what waits is asked, and nothing else.
    await home('week', 'L', {}, w, kept as Json)
    expect(read(host, 'week-title')).toEqual(title)
    expect(
      asked()
        .map((p) => String(p.path).split('/')[4])
        .sort(),
    ).toEqual(['shop-prod', 'supp-prod'])
    // A new one goes up: its environment is asked from the newest known.
    w.cloud.deployments['cour-prod'].unshift(
      deployment({ n: 58, env: 'cour-prod', asked: NOW, took: 60, by: 'Leo', sha: 'f00', message: 'Mend it' }),
    )
    const before = asked().length
    await host.tick(16 * MINUTE)
    const later = asked()
      .slice(before)
      .filter((p) => String(p.path).includes('cour-prod'))
    expect(later).toHaveLength(1)
    expect((later[0].query as Json).since).toBe(iso(at(0, 13, 51)))
  })

  it('names the environment it couldn’t read, with the others’ week', async () => {
    const w = whole()
    w.cloud.refused = { 'supp-stg/deployments': { status: 503, code: 'X', message: 'x' } }
    await home('week', 'L', {}, w)
    expect(read(host, 'week-title')[0]).toMatch(/went live$/)
    expect(read(host, 'week-text')).toEqual(['Couldn’t read support staging'])
  })
})
