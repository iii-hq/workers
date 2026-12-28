/**
 * What more than one page or widget stands on: the answer asked for last is everybody's, what was missed while nobody
 * looked is read by each of them, and what a widget leads to is looked for in an answer that is newer than the touch.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { callsOf, type FakeKanban, onTop, type Payload, start } from './fake'
import { NOW, programme } from './world'

const WIDE = { windowClass: 'wide', width: 1320, height: 860, platform: 'macos' } as const
const TAB = { width: 464, height: 860 }
const W = { project: 'webhooks' }

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function begin(fake: FakeKanban = programme(), options: Parameters<typeof start>[0] = {}) {
  const started = await start({ fake, env: WIDE, now: NOW, mount: false, storage: { view: 'pulse' }, ...options })
  host = started.host
  return started
}
const widget = async (id: string, params: Payload, size = { size: 'M', w: 392, h: 102 } as const) => {
  const inst = await host.mountWidget(id, params, size)
  await host.settle()
  return inst
}
const frame = () => host.find({ type: 'Widget' }).props as Payload
const reads = () => callsOf(host, 'overview::get').map((p) => p.project ?? '')
const words = (within?: number) =>
  host
    .findAll({ type: 'Text' }, within === undefined ? undefined : { within })
    .map((n) => String(n.props?.text ?? ''))
    .join('|')
const press = async (target: Parameters<TestHost['press']>[0]) => {
  await host.press(target)
  await host.settle()
}
const again = async () => {
  await host.env({ visible: false })
  await host.settle()
  return async () => {
    await host.env({ visible: true })
    await host.settle()
  }
}
const late = () => {
  throw new HostError('timeout', 'timed out')
}

describe('an answer two of them stand on', () => {
  it('is the one asked for last, whichever comes last', async () => {
    const { fake } = await begin(programme(), { storage: { view: 'pulse', filters: { projects: ['webhooks'] } } })
    const done = (n: number) => {
      const o = fake.answer('kanban::overview::get', W) as Payload
      const { counts } = o.projects[0]
      o.projects[0].counts = { ...counts, done: n, todo: counts.todo - (n - counts.done) }
      return o
    }
    fake.hold('overview::get')
    await host.mountWidget('far', W, { size: 'M', w: 392, h: 102 })
    await host.mount('root')
    await host.tick(50)
    const [first, second] = fake.waiting('overview::get').filter((h) => h.payload.project === 'webhooks')
    second.resolve(done(30))
    await host.settle()
    first.resolve(done(24))
    await host.settle()
    expect(frame().badge).toBe('30 of 44')
  })

  it('ends what another of them could not read', async () => {
    const { fake } = await begin(programme(), { storage: { view: 'pulse', filters: { projects: ['webhooks'] } } })
    await widget('far', W)
    fake.overrides['overview::get'] = late
    await host.tick(6 * 60_000)
    expect(String(frame().badge)).toMatch(/min old$/)
    delete fake.overrides['overview::get']
    const before = reads().length
    await host.mount('root')
    await host.settle()
    expect(frame().badge).toBe('24 of 44')
    // The page's own read, and none of the widget's.
    expect(reads().slice(before)).toEqual(['webhooks'])
  })
})

describe('a project that went meanwhile', () => {
  it('stays gone when an answer from before comes last', async () => {
    const { fake } = await begin(programme(), { storage: { view: 'pulse', filters: { projects: ['webhooks'] } } })
    fake.hold('overview::get')
    await host.mount('root')
    await host.mountWidget('far', W, { size: 'M', w: 392, h: 102 })
    await host.tick(50)
    const [first, second] = fake.waiting('overview::get').filter((h) => h.payload.project === 'webhooks')
    second.reject(new HostError('invocation_failed', 'handler error: project not found: webhooks'))
    await host.settle()
    expect(words()).toContain('This project is gone')
    first.resolve(fake.answer('kanban::overview::get', W))
    await host.settle()
    expect(words()).toContain('This project is gone')
  })
})

describe('what was missed while nobody looked', () => {
  /** Changed with nobody told. */
  const quietly = (fake: FakeKanban, name: string) => {
    fake.deaf = true
    const { overview } = fake
    fake.overview = (p) => {
      const o = overview?.(p) as Payload
      for (const x of o.projects) if (x.id === 'webhooks') x.milestones[1].name = name
      return o
    }
  }

  it('is read by the page of a project in a tab when it is seen again, and when it is online again', async () => {
    const { fake } = await begin(programme(), { env: TAB })
    await host.mount('project', { ...W, alone: true })
    await host.settle()
    expect(words()).toContain('Signed payloads')
    const show = await again()
    quietly(fake, 'Signatures')
    await show()
    expect(words()).toContain('Signatures')
    await host.env({ online: false })
    quietly(fake, 'Signed again')
    await host.env({ online: true })
    await host.settle()
    expect(words()).toContain('Signed again')
  })

  it('and by a ticket that is not under the root’s project', async () => {
    const { fake } = await begin(programme(), { env: TAB })
    await host.mount('ticket', { key: 'KAN-58', alone: true })
    await host.settle()
    const show = await again()
    quietly(fake, 'Signatures')
    await show()
    expect((host.items('conversation') as Payload[]).map((i) => i.heading)).toContain('Signatures')
  })

  it('is read after a write by the first page that stays, when another left with the same read', async () => {
    const { fake, answers } = await begin(programme(), {
      storage: { view: 'pulse', filters: { projects: ['webhooks'] } },
    })
    const old = await host.mount('root')
    await host.settle()
    await host.mount('root', { view: 'pulse', ...W })
    await host.unmount(old as number)
    await host.settle()
    fake.deaf = true
    const before = reads().length
    answers.menus.push('Move after Security audit')
    await press('ms-menu-sp')
    expect(callsOf(host, 'milestone::update')).toHaveLength(1)
    expect(reads().length).toBeGreaterThan(before)
  })

  it('a project taken out of the archive is told again', async () => {
    const fake = programme()
    const old = fake.projects.find((p) => p.id === 'webhooks') as Payload
    old.archived_at = '2026-12-01T00:00:00Z'
    await begin(fake)
    await widget('far', W)
    expect(host.prop('in-the-way', 'text')).toBe('Webhooks v2 is archived')
    const show = await again()
    old.archived_at = null
    await host.tick(60_000)
    await show()
    expect(host.findAll('in-the-way')).toHaveLength(0)
    expect(frame().title).toBe('Webhooks v2')
  })
})

describe('the days', () => {
  it('go on in a tab when the app’s own screen is gone: midnight is midnight there too', async () => {
    const fake = programme()
    const { overview } = fake
    let now = Date.UTC(2026, 11, 16, 23, 55)
    fake.overview = (p) => ({ ...(overview?.(p) as Payload), now })
    await begin(fake, { now })
    const root = await host.mount('root')
    await host.settle()
    await host.mount('project', { ...W, alone: true })
    await host.settle()
    await host.unmount(root as number)
    await host.settle()
    expect(words()).toContain('due Friday')
    now += 10 * 60_000
    await host.tick(10 * 60_000)
    await host.settle()
    expect(words()).toContain('due tomorrow')
  })
})

describe('the tickets done day by day', () => {
  it('stay on their days when a new one begins and nothing can be read', async () => {
    const fake = programme()
    const { overview } = fake
    let now = Date.UTC(2026, 11, 15, 23, 55)
    fake.overview = (p) => ({ ...(overview?.(p) as Payload), now, done: { by_day: [...Array(111).fill(0), 3] } })
    await begin(fake, { now })
    await widget('done', { project: 'any' })
    await host.mount('root')
    await host.settle()
    const days = () =>
      host
        .findAll('heat')
        .map((n) => (n.props?.cells as Payload[]).filter((c) => c.label.endsWith('3 done')).map((c) => [c.r, c.c]))
    const before = days()
    expect(before).toEqual([[[1, 15]], [[1, 15]]])
    fake.overrides['overview::get'] = late
    now += 10 * 60_000
    await host.tick(10 * 60_000)
    await host.settle()
    expect(days()).toEqual(before)
  })
})

describe('what a widget leads to', () => {
  const lead = async (params: Payload) => {
    await host.mount('root', params)
    await host.settle()
  }

  it('is not called gone by an answer from before it was made, nor there by one from before it went', async () => {
    const fake = programme()
    await begin(fake)
    const first = await host.mount('root', { view: 'pulse', ...W })
    await host.settle()
    await host.unmount(first as number)
    const made = (fake.answer('kanban::milestone::create', { project: 'webhooks', name: 'Replay' }) as Payload).id
    fake.hold('overview::get')
    await lead({ view: 'pulse', ...W, milestone: made })
    expect(words()).not.toContain('That milestone is gone')
    fake.release('overview::get')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(host.prop(`ms-${made}`, 'selected')).toBe(true)
    await host.unmount(host.deck[0].inst)
    fake.answer('kanban::milestone::delete', { milestone: made })
    await lead({ view: 'pulse', ...W, milestone: made })
    expect(words()).toContain('That milestone is gone. These are all the projects.')
  })
})

describe('a widget about a milestone', () => {
  /** Of a project that is archived: only the milestone itself says whose it is. */
  const away = () => {
    const fake = programme()
    const { overview } = fake
    const old = fake.projects.find((p) => p.id === 'webhooks') as Payload
    old.archived_at = '2026-12-01T00:00:00Z'
    fake.overview = (p) => {
      const o = overview?.(p) as Payload
      return p.project ? o : { ...o, projects: o.projects.filter((x: Payload) => x.id !== 'webhooks') }
    }
    return fake
  }
  const says = () => host.prop('no-milestone', 'text')

  it('asks again whose it is when nobody answered', async () => {
    const fake = away()
    fake.overrides['milestone::get'] = late
    await begin(fake)
    await widget('milestone', { milestone: 'sp' })
    expect(says()).toBe("The engine didn't answer in time")
    delete fake.overrides['milestone::get']
    await host.tick(61_000)
    expect(says()).toBe('Webhooks v2 is archived')
  })

  it('takes no answer to a question it asked before it was put away', async () => {
    const fake = away()
    fake.hold('milestone::get')
    await begin(fake)
    await widget('milestone', { milestone: 'sp' })
    await (await again())()
    const [first, second] = fake.waiting('milestone::get')
    second.resolve(fake.answer('kanban::milestone::get', second.payload))
    await host.settle()
    first.reject(new HostError('invocation_failed', 'milestone not found: sp'))
    await host.settle()
    expect(says()).toBe('Webhooks v2 is archived')
  })

  it('says how old it is when its own project can’t be read, though all of them can', async () => {
    const fake = programme((o) => {
      if (o.projects.length > 1) for (const p of o.projects) for (const m of p.milestones) m.tickets = null
    })
    await begin(fake)
    await widget('milestone', { milestone: 'sp' })
    const { badge } = frame()
    fake.overrides['overview::get'] = (p) => (p.project ? late() : fake.overview?.(p))
    await host.tick(7 * 60_000)
    expect(String(frame().badge)).toMatch(/min old$/)
    delete fake.overrides['overview::get']
    await host.tick(61_000)
    expect(frame().badge).toBe(badge)
  })
})

describe('tickets done', () => {
  it('never says of one project what was done in all of them', async () => {
    const fake = programme()
    await begin(fake)
    const all = await widget('done', {})
    await host.unmountWidget(all)
    fake.hold('overview::get')
    await widget('done', W)
    expect(host.findAll('this-week')).toHaveLength(0)
    expect(host.findAll('reading')).toHaveLength(1)
    fake.release('overview::get')
    await host.settle()
    expect(host.findAll('this-week')).toHaveLength(1)
  })
})

describe('the first milestone', () => {
  it('is made in the project on screen, also when another took its place', async () => {
    const fake = programme()
    fake.projects.push({ id: 'status', name: 'Status page', color: 'teal', archived_at: null })
    const { overview } = fake
    fake.overview = (p) => {
      const o = overview?.({ ...p, project: p.project === 'status' ? 'docs' : p.project }) as Payload
      const docs = o.projects.find((x: Payload) => x.id === 'docs')
      if (p.project === 'status') Object.assign(docs, { id: 'status', name: 'Status page' })
      else if (!p.project) o.projects.push({ ...structuredClone(docs), id: 'status', name: 'Status page' })
      return o
    }
    const { answers } = await begin(fake)
    await host.mount('root')
    await host.settle()
    // Every project was read: what it says of each is there at once, and one page takes the place of the other.
    answers.menus.push('Docs site')
    await press('project-menu')
    expect(host.findAll('first-milestone')).toHaveLength(1)
    answers.menus.push('Status page')
    await press('project-menu')
    expect(host.prop('project', 'text')).toBe('Status page')
    await press('new-first-milestone')
    expect(host.prop(onTop(host, { type: 'Page' }), 'subtitle')).toBe('Status page')
  })
})
