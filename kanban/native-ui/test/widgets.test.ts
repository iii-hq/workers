/**
 * The widgets on Home: what each says at the sizes a phone of 360 dp and a computer give it, where a touch goes, and
 * how calmly they read.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { callsOf, type FakeKanban, type Payload, type Started, shown, start, topCard } from './fake'
import { NOW, programme } from './world'

type Size = 'S' | 'M' | 'L' | 'XL'
/** What is under the header, in dp. */
const PHONE = { S: [126, 88], M: [296, 88], L: [296, 246], XL: [296, 246] } as const
const DESK = { S: [172, 102], M: [392, 102], L: [392, 278], XL: [832, 278] } as const
const surface = (size: Size, on: typeof PHONE | typeof DESK = PHONE) => ({ size, w: on[size][0], h: on[size][1] })

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function home(fake: FakeKanban = programme(), options: Parameters<typeof start>[0] = {}): Promise<Started> {
  const started = await start({ fake, mount: false, now: NOW, storage: { view: undefined as never }, ...options })
  host = started.host
  return started
}
async function widget(
  id: string,
  size: Size,
  params: Payload = {},
  { on = PHONE, fake, ...options }: Parameters<typeof start>[0] & { on?: typeof PHONE | typeof DESK } = {},
) {
  const started = await home(fake, options)
  const inst = await host.mountWidget(id, params, surface(size, on))
  await host.settle()
  return { ...started, inst }
}
const W = { project: 'webhooks' }
const root = () => host.find({ type: 'Widget' }).props as Payload
const words = () =>
  host
    .findAll({ type: 'Text' })
    .map((n) => String(n.props?.text ?? ''))
    .join('|')
const text = (tag: string) => String(host.prop(tag, 'text') ?? '')
const reads = () => callsOf(host, 'overview::get').map((p) => p.project ?? '')
const press = async (tag: string) => {
  await host.press(tag)
  await host.settle()
}
const rows = (tag: string) => host.items(tag) as Payload[]

describe('waits for you', () => {
  it('says how many in the smallest, and how old the first is', async () => {
    await widget('waits', 'S')
    expect(text('how-many')).toBe('4')
    expect(text('the-first')).toBe('The first is 18 min old')
    expect(root()).toMatchObject({ open: 'root', openParams: { view: 'pulse' } })
  })

  it('answers the first question right there, and opens its ticket', async () => {
    const { fake } = await widget('waits', 'M', W)
    expect(root()).toMatchObject({ subtitle: 'Webhooks v2', badge: '3', open: 'ticket', openParams: { key: 'KAN-58' } })
    expect(text('need')).toBe('How long should both keys work?')
    expect(text('need-says')).toBe('Backend Engineer, KAN-58')
    expect([0, 1, 2].map((i) => text(`answer-${i}`))).toEqual(['7 days', '30 days', '90 days'])
    expect(host.prop('answer-1', 'kind')).toBe('primary')
    fake.overrides['question::answer'] = () => ({ outcome: 'answered' })
    fake.hold('question::answer')
    await host.press('answer-1')
    expect(host.prop('answer-1', 'loading')).toBe(true)
    expect(host.prop('answer-0', 'enabled')).toBe(false)
    fake.release('question::answer')
    await host.settle()
    expect(callsOf(host, 'question::answer')).toHaveLength(1)
    expect(text('need-says')).toBe('You said 30 days')
    expect(shown(host, 'answers')).toBe(false)
  })

  it('says why an answer was refused, and takes another', async () => {
    const fake = programme()
    fake.overrides['question::answer'] = () => {
      throw new HostError('invalid', 'this question was answered in the terminal')
    }
    await widget('waits', 'M', W, { fake })
    await press('answer-0')
    expect(text('need-says')).toBe("Your answer didn't go: this question was answered in the terminal")
    expect(host.prop('answer-0', 'enabled')).toBe(true)
  })

  it('gives a long question its second line on a phone, and leaves out who asks', async () => {
    const long = 'Should a payload that is refused go back to the queue or be thrown away for good?'
    const change = (o: Payload) => {
      o.for_you[0].title = long
    }
    await widget('waits', 'M', W, { fake: programme(change) })
    expect(host.find('need').props).toMatchObject({ text: long, maxLines: 2 })
    expect(shown(host, 'need-says')).toBe(false)
    host.dispose()
    await widget('waits', 'M', W, { fake: programme(change) })
    await host.resizeWidget(1, { size: 'M', w: 392, h: 120 })
    expect(shown(host, 'need-says')).toBe(true)
  })

  it('shows the others in the large one, each with the way to it', async () => {
    await widget('waits', 'L', W, { on: DESK })
    expect(rows('rest').map((r) => [r.title, r.words, r.act])).toEqual([
      ['Show the retry budget of each endpoint', 'Ready for you, 6 of 6 met', 'Check'],
      ['Choose the audit firm', 'Yours, due Friday', 'Open'],
    ])
    await host.itemEmit('rest', rows('rest')[0].key, 'act', 'press')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: rows('rest')[0].ticket } })
    await host.tick(1_000)
    await press('go-through')
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-58' } })
  })

  it('says that nothing waits', async () => {
    const fake = programme((o) => {
      o.for_you = []
    })
    for (const size of ['S', 'M', 'L'] as const) {
      await widget('waits', size, {}, { fake })
      expect(text('nothing-waits')).toBe('Nothing waits for you')
      expect(root().badge).toBeUndefined()
      expect(root().open).toBe('root')
      if (size !== 'L') host.dispose()
    }
  })

  it('counts those the answer leaves out', async () => {
    const fake = programme((o) => {
      o.left_out.for_you = 40
    })
    await widget('waits', 'M', {}, { fake })
    expect(root().badge).toBe('44')
  })
})

describe('how far it is', () => {
  it('is the ring and one short line where there is one cell of a phone', async () => {
    await widget('far', 'S', W)
    expect(root().title).toBe('Webhooks v2')
    expect(host.find('ring-webhooks').props).toMatchObject({
      text: '55',
      label: 'Webhooks v2, 24 of 44 done, 4 days late',
    })
    expect(words()).toBe('4 days late')
    await host.resizeWidget(1, surface('S', DESK))
    expect(words()).toBe('24|of 44|4 days late')
  })

  it('has a line for each milestone: the name first, its days beside the sign, all of it for a screen reader', async () => {
    await widget('far', 'M', W)
    expect(root().badge).toBe('24 of 44')
    expect(rows('lines').map((r) => [r.n, r.name, r.icon, r.text])).toEqual([
      [1, 'Retry policy', 'circle-check', 'Done'],
      [2, 'Signed payloads', 'triangle-alert', '2d'],
      [3, 'Security audit', 'circle-check', '2d'],
      [4, 'Dashboard GA', 'triangle-alert', '4d'],
    ])
    expect(rows('lines')[1].words).toContain('2 days late')
    await host.resizeWidget(1, surface('M', DESK))
    expect(rows('lines').map((r) => r.text)).toEqual(['Done Dec 1', '2 days late', '2 days early', '4 days late'])
  })

  it('begins at the milestone it is at when there are too many', async () => {
    const fake = programme()
    for (let i = 5; i < 20; i++) fake.milestones.push({ ...fake.milestones[3], id: `m${i}`, n: i, name: `Step ${i}` })
    await widget('far', 'M', W, { fake })
    expect(rows('lines')[0].name).toBe('Signed payloads')
    // As tall as its room, so that the host counts those that don't fit.
    expect(host.prop('lines', 'height')).toBe(PHONE.M[1])
  })

  it('is of every project at once, and never of the runs of a kit', async () => {
    await widget('far', 'M')
    expect(root()).toMatchObject({ title: 'Every project', badge: '94 of 183' })
    expect(host.find('ring-all').props).toMatchObject({ text: '51', label: '5 projects, 94 of 183 done, 2 late' })
    expect(rows('lines').map((r) => [r.name, r.text])).toEqual([
      ['Webhooks v2', '4d'],
      ['Billing migration', '8d'],
      ['Mobile onboarding', '1d'],
      ['Search v2', 'Quiet'],
      ['Docs site', 'No date'],
    ])
    host.dispose()
    await widget(
      'far',
      'M',
      {},
      {
        fake: programme((o) => {
          o.projects[4].kind = 'run'
        }),
      },
    )
    expect(rows('lines')).toHaveLength(4)
    host.dispose()
    const over = programme((o) => {
      Object.assign(o.projects[0].state, { code: 'none', why: 'no_open_milestone' })
      Object.assign(o.projects[0], { off_days: null, lands: null })
    })
    await widget('far', 'M', {}, { fake: over })
    expect(rows('lines')[0]).toMatchObject({ name: 'Webhooks v2', text: 'None open' })
  })

  it('has a ring for each in the large one, and says how many more there are', async () => {
    await widget('far', 'L', {}, { on: DESK })
    expect(host.prop('rings', 'ids')).toEqual(['webhooks', 'billing', 'mobile', 'search', 'docs', '@week'])
    expect(text('week')).toBe('23')
    expect(root().badge).toBe('5 agents')
    host.dispose()
    const many = programme((o) => {
      for (let i = 0; i < 35; i++) o.projects.push({ ...o.projects[4], id: `p${i}`, name: `Project ${i}` })
    })
    await widget('far', 'L', {}, { fake: many })
    await host.tick(5)
    expect(host.prop('rings', 'ids')).toHaveLength(6)
    expect(text('week')).toBe('35')
    expect(words()).toContain('more projects')
  })

  it('says what to do about a project with no milestone, and with no project at all', async () => {
    await widget('far', 'M', { project: 'docs' })
    expect(text('no-milestone')).toBe('Give it a first milestone and it gets a date')
    host.dispose()
    await widget('far', 'S', { project: 'docs' })
    expect(text('how')).toBe('No milestones yet')
    host.dispose()
    const over = programme((o) => {
      Object.assign(o.projects[0].state, { code: 'none', why: 'no_open_milestone' })
    })
    await widget('far', 'S', W, { fake: over })
    expect(text('how')).toBe('No open milestone')
    host.dispose()
    await widget(
      'far',
      'M',
      {},
      {
        fake: programme((o) => {
          o.projects = []
        }),
      },
    )
    expect(text('no-project')).toBe('No project yet')
  })
})

describe('when it lands', () => {
  it('is what lands next, in every project or in one', async () => {
    await widget('lands', 'M')
    expect(root()).toMatchObject({ title: 'What lands next', openParams: { view: 'timeline' } })
    expect((host.prop('next', 'items') as Payload[]).map((i) => [i.label, i.detail])).toEqual([
      ['Dec 20', '5 days'],
      ['Dec 23', '8 days'],
    ])
    await host.resizeWidget(1, surface('L'))
    expect(host.prop('next', 'items')).toHaveLength(5)
    host.dispose()
    await widget('lands', 'L', W)
    expect(root()).toMatchObject({
      title: 'Webhooks v2',
      badge: 'Lands Jan 9, 4 days late',
      tone: 'warning',
      openParams: { view: 'timeline', project: 'webhooks' },
    })
    expect(host.prop('next', 'items')).toHaveLength(3)
  })

  it('is a timeline in the widest: a lane for each milestone, or for each project', async () => {
    await widget('lands', 'XL', W, { on: DESK })
    expect((host.prop('time', 'tracks') as Payload[]).map((t) => t.label)).toEqual([
      'Retry policy',
      'Signed payloads',
      'Security audit',
      'Dashboard GA',
    ])
    expect(host.prop('time', 'dense')).not.toBe(true)
    host.dispose()
    await widget('lands', 'XL', {}, { on: DESK })
    expect(host.prop('time', 'tracks')).toHaveLength(5)
    expect(host.prop('time', 'dense')).toBe(true)
    expect(root().badge).toBe('5 projects')
  })

  it('draws no more lanes than fit, and says so', async () => {
    const fake = programme((o) => {
      for (let i = 0; i < 35; i++) o.projects.push({ ...o.projects[3], id: `p${i}`, name: `Project ${i}` })
    })
    await widget('lands', 'XL', {}, { on: DESK, fake })
    await host.tick(5)
    // Three lines of Webhooks v2, two of each of the next two, and then one of each.
    expect(host.prop('time', 'tracks')).toHaveLength(7)
    expect(root().badge).toBe('7 of 40 projects')
    host.dispose()

    // One project with more at once than there is room for: it has three lines, what is over the first to go.
    const crowded = programme()
    for (let i = 5; i <= 24; i++)
      crowded.milestones.push({ ...crowded.milestones[3], id: `m${i}`, n: i, name: `Step ${i}` })
    await widget('lands', 'XL', {}, { on: DESK, fake: crowded })
    const [first, ...others] = host.prop('time', 'tracks') as Payload[]
    expect(first.spans.map((x: Payload) => x.label)).toContain('Signed payloads')
    expect(first.spans.length).toBeLessThan(6)
    expect(others).toHaveLength(4)
  })

  it('says when there is no date to show', async () => {
    await widget('lands', 'M', { project: 'docs' })
    expect(text('none-lands')).toBe('Give it a first milestone and it gets a date')
    host.dispose()
    const none = programme((o) => {
      for (const p of o.projects) p.milestones = []
    })
    await widget('lands', 'M', {}, { fake: none })
    expect(text('none-lands')).toBe('No milestone has a date yet')
  })
})

describe('in a body half a dp smaller than an app says', () => {
  /** An app tells the nearest whole number: 309.67 dp is 310. `look` at each of them, with what there may really be. */
  const every = async (size: Size, from: number, to: number, look: (real: number) => void, tall = false) => {
    for (let n = from; n <= to; n++) {
      await host.resizeWidget(1, { ...surface(size), [tall ? 'h' : 'w']: n })
      look(n - 0.5)
    }
  }

  it('the rings of every project still stand three in a row', async () => {
    await widget('far', 'L')
    await every('L', 290, 420, (real) => {
      const { rows } = (host.prop('rings', 'layouts') as { rows: { min: number }[] }[])[0]
      expect([real, Math.floor((real + 8) / (rows[0].min + 8))]).toEqual([real, 3])
    })
  })

  it('the squares of a milestone are as tall as was counted', async () => {
    await widget('milestone', 'M', { milestone: 'sp' })
    await every('M', 250, 420, (real) => {
      const side = host.prop('blocks-sp', 'side') as number
      const gap = side >= 20 ? 5 : side >= 16 ? 4 : 3
      const lines = Math.ceil(12 / Math.floor((real + gap) / (side + gap)))
      // The 88 dp there are, without the 44 of its dates and the 4 over them.
      expect([real, lines * (side + gap) - gap <= 40]).toEqual([real, true])
    })
  })

  it('there is a day for each of the weeks that are said, all 16 of them on a phone of 360 dp', async () => {
    await widget('done', 'M')
    await every('M', 240, 420, (real) => {
      const beside = host.findAll({ type: 'Row' }).find((r) => r.props?.align === 'stretch')?.props?.gap as number
      const words = host.findAll({ type: 'Column' }).find((c) => c.props?.width)?.props?.width as number
      const cell = host.prop('heat', 'cell') as number
      const weeks = Math.min(16, Math.floor((real - beside - words + 4) / (cell + 4)))
      expect([real, `${weeks} weeks`]).toEqual([real, root().badge])
      if (real > 295) expect(weeks).toBe(16)
    })
  })

  it('none of the five at work is left out, nor of the two in half the height', async () => {
    await widget('working', 'L')
    const pad = () =>
      (
        host.findAll({ type: 'Row' }, { templates: true }).find((r) => r.props?.gap === 11)?.props?.padding as number[]
      )[0]
    // A row is two lines and its steps under them, 42 dp, and what is around it.
    await every('L', 230, 320, (real) => expect([real, 5 * (42 + 2 * pad()) <= real]).toEqual([real, true]), true)
    // Two of them without their steps, and the 20 dp of "+3 more", from the lowest there is.
    await every('M', 87, 130, (real) => expect([real, 2 * (33 + 2 * pad()) + 20 <= real]).toEqual([real, true]), true)
  })
})

describe('a milestone', () => {
  it('is a block for each ticket and its dates, at every size', async () => {
    await widget('milestone', 'S', { milestone: 'sp' })
    expect(root().title).toBe('Signed payloads')
    expect(text('done')).toBe('7')
    expect(words()).toContain('2 days late')
    // Room for the ring of the one that waits, which the edge of the cell cut on a phone.
    expect(host.find('foot').props?.padding).toEqual([0, 0, 3, 0])
    await host.resizeWidget(1, surface('M'))
    expect(root()).toMatchObject({
      subtitle: '7 of 12',
      badge: '2 days late',
      tone: 'warning',
      open: 'root',
      openParams: { view: 'pulse', project: 'webhooks', milestone: 'sp' },
    })
    expect(host.find('road').props).toMatchObject({ words: { due: 'Due Dec 20', lands: 'Lands Dec 22' } })
    // One row of the largest that fit, not eleven and one alone under them.
    expect(host.find({ type: 'Blocks' }).props).toMatchObject({ size: 'square', side: 20 })
    await host.resizeWidget(1, surface('L'))
    expect(rows('pieces').map((r) => [r.title, r.asks])[0]).toEqual(['Sign webhook payloads with HMAC-SHA256', true])
    expect(rows('pieces')).toHaveLength(5)
  })

  it('is the next one to land until another is chosen, and says when the chosen one is gone', async () => {
    const { inst } = await widget('milestone', 'M')
    expect(root().title).toBe('Signed payloads')
    await host.setWidgetParams(inst, { milestone: 'rp' })
    await host.settle()
    expect(root()).toMatchObject({ title: 'Retry policy', tone: 'success' })
    await host.setWidgetParams(inst, { milestone: 'thrown-away' })
    await host.settle()
    expect(text('no-milestone')).toBe('This milestone is gone')
  })

  it("asks for the project's own answer when the one for all of them leaves its tickets out", async () => {
    const fake = programme((o) => {
      if (o.projects.length > 1) for (const p of o.projects) for (const m of p.milestones) m.tickets = null
    })
    await widget('milestone', 'M', { milestone: 'sp' }, { fake })
    expect(reads()).toEqual(['', 'webhooks'])
    expect((host.find({ type: 'Blocks' }).props as Payload).items).toHaveLength(12)
  })

  it('without the list of its tickets it says how many are left, never that all are done', async () => {
    const hollow = () =>
      programme((o) => {
        for (const p of o.projects) for (const m of p.milestones) m.tickets = null
      })
    const fake = hollow()
    const { overview } = fake
    let own: 'hangs' | 'fails' | 'comes' = 'hangs'
    fake.overview = (p) => {
      if (!p.project) return overview?.(p)
      if (own === 'fails') throw new HostError('timeout', 'timed out')
      if (own === 'comes') return overview?.(p)
      return new Promise(() => {})
    }
    await widget('milestone', 'L', { milestone: 'sp' }, { fake })
    expect(host.findAll('all-done')).toHaveLength(0)
    expect(text('no-list')).toBe('5 tickets left. Reading which ones')
    host.dispose()
    own = 'fails'
    await widget('milestone', 'L', { milestone: 'sp' }, { fake })
    expect(host.findAll('all-done')).toHaveLength(0)
    expect(text('no-list')).toBe("5 tickets left. Which ones can't be read now: The engine didn't answer in time")
    host.dispose()
    // They don't fit in the project's own answer either: nothing more is on its way.
    own = 'comes'
    await widget('milestone', 'L', { milestone: 'sp' }, { fake })
    expect(text('no-list')).toBe('5 tickets left')
  })

  it('says in one cell that some are open again', async () => {
    const fake = programme((o) => {
      const m = o.projects.find((p: Payload) => p.id === 'webhooks').milestones[0]
      Object.assign(m, { reopened: 1, counts: { ...m.counts, done: m.counts.total - 1, todo: 1 } })
    })
    await widget('milestone', 'S', { milestone: 'rp' }, { fake })
    expect(words()).toContain('1 open again')
    expect(words()).not.toContain('No date yet')
    await host.resizeWidget(1, surface('M', DESK))
    expect(root().badge).toBe('Done Dec 1, 1 open again')
  })

  it('and a widget of its project say the same when that project is archived', async () => {
    const away = () => {
      const fake = programme()
      const { overview } = fake
      const old = fake.projects.find((p) => p.id === 'webhooks') as Payload
      old.archived_at = '2026-12-01T00:00:00Z'
      // As the worker: the one asked for by name is still answered.
      fake.overview = (p) => {
        const o = overview?.(p) as Payload
        return p.project ? o : { ...o, projects: o.projects.filter((x: Payload) => x.id !== 'webhooks') }
      }
      return fake
    }
    await widget('milestone', 'M', { milestone: 'sp' }, { fake: away() })
    expect(text('no-milestone')).toBe('Webhooks v2 is archived')
    host.dispose()
    await widget('far', 'M', W, { fake: away() })
    expect(text('in-the-way')).toBe('Webhooks v2 is archived')
  })

  it('says that every ticket is done, and that none is open', async () => {
    await widget('milestone', 'L', { milestone: 'rp' })
    expect(text('all-done')).toBe('Every ticket is done')
    host.dispose()
    const none = programme((o) => {
      for (const p of o.projects) p.milestones = []
    })
    await widget('milestone', 'M', {}, { fake: none })
    expect(text('no-milestone')).toBe('No milestone is open')
  })
})

describe('tickets done, and working now', () => {
  it('has the week, how it goes against the last one, and 16 weeks of days that all fit', async () => {
    await widget('done', 'M')
    expect(root().badge).toBe('16 weeks')
    expect([text('this-week'), text('than-last')]).toEqual(['23', '2 less'])
    expect(host.prop('heat', 'cells')).toHaveLength(16 * 7)
    expect(host.prop('heat', 'cell')).toBe(10)
    await host.resizeWidget(1, { size: 'M', w: 256, h: 80 })
    expect(root().badge).toBe('13 weeks')
  })

  it('says what each one does, on what, since when, and opens its ticket', async () => {
    await widget('working', 'M', W)
    expect(root()).toMatchObject({ badge: '5', subtitle: 'Webhooks v2' })
    const [first] = rows('workers')
    expect(first).toMatchObject({ doing: 'Writing the overlap test', title: 'Rotate signing keys without downtime' })
    expect([first.beside, first.under]).toEqual([false, false])
    await host.resizeWidget(1, surface('L'))
    expect([rows('workers')[0].beside, rows('workers')[0].under]).toEqual([false, true])
    await host.resizeWidget(1, surface('L', DESK))
    expect([rows('workers')[0].beside, rows('workers')[0].under]).toEqual([true, false])
    expect(rows('workers')[0].plan).toHaveLength(6)
  })

  it('says that nobody is at work', async () => {
    await widget('working', 'M', { project: 'docs' })
    expect(text('nobody-works')).toBe('Nobody is at work now')
  })
})

describe('what all of them do', () => {
  const EVERY = ['waits', 'far', 'lands', 'milestone', 'done', 'working']

  it('read once for six of them about the same thing', async () => {
    await home()
    for (const id of EVERY) await host.mountWidget(id, {}, surface('M'))
    await host.settle()
    expect(reads()).toEqual([''])
    expect([...host.subscriptions.values()].filter((s) => s.fn === 'kanban::on-change')).toHaveLength(1)
  })

  it('read again after news, calmly: once for a burst, five seconds apart', async () => {
    const { fake } = await widget('working', 'M')
    let n = 0
    const news = async () => {
      await fake.elsewhere('ticket::update', { id: 'KAN-58', title: `Name ${n++}` })
      await host.settle()
    }
    await host.tick(10_000)
    for (let i = 0; i < 5; i++) await news()
    expect(reads()).toHaveLength(1)
    await host.tick(1_000)
    expect(reads()).toHaveLength(2)
    await news()
    await host.tick(3_000)
    expect(reads()).toHaveLength(2)
    await host.tick(2_000)
    expect(reads()).toHaveLength(3)
  })

  it('taken off Home, the last one stops listening, and one put there again reads', async () => {
    const { fake, inst } = await widget('far', 'M', W)
    const second = await host.mountWidget('done', {}, surface('M'))
    await host.settle()
    await host.unmountWidget(inst)
    const before = reads().length
    await fake.elsewhere('ticket::update', { id: 'ticket-61', title: 'News' })
    await host.tick(10_000)
    // Only what is still there is read.
    expect(reads().slice(before)).toEqual([''])
    await host.unmountWidget(second)
    await fake.elsewhere('ticket::update', { id: 'ticket-61', title: 'More news' })
    await host.tick(10 * 60_000)
    expect(reads()).toHaveLength(before + 1)
    await host.mountWidget('far', W, surface('M'))
    await host.settle()
    expect(reads().at(-1)).toBe('webhooks')
    expect(reads()).toHaveLength(before + 2)
  })

  it('take every choice their form offers', async () => {
    const fake = programme()
    await home(fake)
    for (const id of EVERY) {
      const key = id === 'milestone' ? 'milestone' : 'project'
      expect(host.widgetForm(id, 'M')).toEqual([key])
      const { options } = fake.answer(`kanban::${key}::options`, {}) as { options: Payload[] }
      expect(options.length).toBeGreaterThan(4)
      for (const { value, label } of options) {
        const inst = await host.mountWidget(id, { [key]: value }, surface('M'))
        await host.settle()
        const seen = words()
        expect([label, /is gone|is archived|Nobody knows/.test(seen)]).toEqual([label, false])
        if (value !== 'any' && key === 'milestone') expect(root().title).toBe(label)
        await host.unmountWidget(inst)
      }
    }
  })

  it('are quiet while Home is not seen, and read when it is again', async () => {
    const { fake } = await widget('done', 'M')
    await host.env({ visible: false })
    await host.tick(60_000)
    await fake.elsewhere('ticket::update', { id: 'KAN-58', title: 'Another name' })
    await host.tick(10 * 60_000)
    expect(reads()).toHaveLength(1)
    await host.env({ visible: true })
    await host.settle()
    expect(reads()).toHaveLength(2)
  })

  it('go on showing what they know when it can no longer be read, and say how old it is', async () => {
    const { fake } = await widget('far', 'M', W)
    await host.tick(2 * 60_000)
    await host.env({ online: false })
    await host.settle()
    expect(root()).toMatchObject({ badge: '2 min old', title: 'Webhooks v2' })
    expect(rows('lines')).toHaveLength(4)
    await host.env({ online: true })
    await host.settle()
    expect(root().badge).toBe('24 of 44')
    fake.overrides['overview::get'] = () => {
      throw new HostError('timeout', 'timed out')
    }
    await host.tick(6 * 60_000)
    expect(String(root().badge)).toMatch(/^\d+ min old$/)
    delete fake.overrides['overview::get']
    await host.tick(60_000)
    expect(root().badge).toBe('24 of 44')
  })

  it('say why there is nothing yet: reading, offline, no worker, a project that is gone', async () => {
    const fake = programme()
    fake.hold('overview::get')
    await home(fake)
    await host.mountWidget('done', {}, surface('M'))
    expect(host.findAll('reading')).toHaveLength(1)
    fake.release('overview::get')
    await host.settle()
    expect(host.findAll('reading')).toHaveLength(0)
    host.dispose()

    await widget('done', 'M', {}, { env: { online: false } })
    expect(text('in-the-way')).toBe('The engine is not connected')
    expect(root().open).toBe('root')
    host.dispose()

    const bare = programme()
    bare.overview = null
    await widget('done', 'M', {}, { fake: bare })
    expect(text('in-the-way')).toBe("The kanban worker isn't running on the engine")
    host.dispose()

    const gone = programme()
    gone.overrides['overview::get'] = () => {
      throw new HostError('invocation_failed', 'project not found: old; kanban::project::list shows the ones there are')
    }
    for (const id of EVERY.filter((x) => x !== 'milestone')) {
      await widget(id, 'M', { project: 'old' }, { fake: gone })
      expect(text('in-the-way')).toBe('This project is gone')
      if (id !== 'working') host.dispose()
    }
  })

  const WIDE = { env: { windowClass: 'wide', width: 1320 } } as const
  /** A touch on a widget: the app mounts its first page again, with what the widget says, and lets go of the one before. */
  const opened = async (params: Payload) => {
    const [before] = host.deck
    await host.mount('root', params)
    if (before) await host.unmount(before.inst)
    await host.settle()
  }

  it('lead to a project, its view and its milestone, as if they were chosen there', async () => {
    await home(programme(), { storage: { view: 'list', group: 'who' }, ...WIDE })
    await host.mount('root')
    await host.settle()
    await opened({ view: 'timeline', project: 'webhooks' })
    expect(host.prop('views-wide', 'selected')).toBe(1)
    expect(words()).toContain('Webhooks v2')
    await opened({ view: 'pulse', project: 'webhooks', milestone: 'sp' })
    expect(host.prop('views-wide', 'selected')).toBeFalsy()
    expect(host.prop('ms-sp', 'selected')).toBe(true)
    expect(host.storage.get('view')).toBe('pulse')
    await host.tick(1_000)
    expect(host.storage.get('filters')).toMatchObject({ projects: ['webhooks'] })
    await opened({ view: 'pulse' })
    expect(words()).toContain('Billing migration')
    await host.tick(1_000)
    expect(host.storage.get('filters')).toMatchObject({ projects: [] })
    // The rest of what the person chose stays.
    expect(host.storage.get('group')).toBe('who')
    // Opened from anywhere else, the app is where it was left.
    await opened({ view: 'timeline', project: 'billing' })
    await host.tick(1_000)
    await opened({})
    expect(host.prop('views-wide', 'selected')).toBe(1)
    expect(host.prop('project', 'text')).toBe('Billing migration')
  })

  it('draw nothing before they are there: what was on screen last is never seen', async () => {
    await home(programme(), { storage: { view: 'pulse' }, ...WIDE })
    await host.mount('root', { view: 'timeline', project: 'webhooks' })
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    const told = host.transcript.filter((t) => t.dir !== 'toVm').map((t) => t.message)
    expect(told.join()).not.toContain('All projects')
  })

  it('leave the app hearing the board, whichever of the two first pages goes last', async () => {
    const { fake } = await home(programme(), { storage: {}, ...WIDE })
    await host.mount('root')
    await host.settle()
    await opened({ view: 'pulse', project: 'webhooks' })
    const reads = () => host.requests.filter((r) => JSON.stringify(r.args).includes('overview::get')).length
    const before = reads()
    await fake.elsewhere('ticket::update', { id: 'KAN-62', title: 'Rotate the keys' })
    await host.tick(2_000)
    await host.settle()
    expect(reads()).toBeGreaterThan(before)
  })

  it('show every project, and say it, when what they lead to is gone', async () => {
    const world = programme()
    const { overview } = world
    world.overview = (p) => {
      if (p.project !== 'old') return overview?.(p)
      throw new HostError('invocation_failed', 'project not found: old; kanban::project::list shows the ones there are')
    }
    await home(world, { storage: {}, ...WIDE })
    await opened({ view: 'timeline', project: 'old' })
    expect(host.prop('project', 'text')).toBe('All projects')
    expect(host.findAll('pulse-error')).toHaveLength(0)
    expect(words()).toContain('That project is gone. These are all the projects.')
    await opened({ view: 'pulse', project: 'webhooks', milestone: 'old' })
    expect(host.prop('project', 'text')).toBe('All projects')
    expect(words()).toContain('That milestone is gone. These are all the projects.')
    // Said until the person goes on.
    await host.select('views-wide', 2)
    expect(host.findAll('lost')).toHaveLength(0)
    await opened({ view: 'pulse', project: 'webhooks', milestone: 'sp' })
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(host.findAll('lost')).toHaveLength(0)
  })
})
