/**
 * The Timeline: the lanes and what a touch on them opens, the line of dates of a phone, the words over them, and the
 * stretch of time on screen.
 */
import { decodeMessage, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { calendar, dayOf } from '../src/days'
import type { Milestone, Need, Overview } from '../src/overview'
import { overviewOf as read } from '../src/overview'
import { needBrief, needTitle, whenOf } from '../src/progress'
import {
  axisOf,
  axisOfProject,
  headline,
  leftWords,
  milestoneTracks,
  nextOf,
  projectHeadline,
  projectTracks,
} from '../src/timeline'
import { callsOf, countOf, type Payload, sentenceOf, shown, start, topCard } from './fake'
import { NOW, overviewOf, programme } from './world'

const WIDE = { windowClass: 'wide', width: 1320, height: 860, platform: 'macos' } as const
const PHONE = { width: 390, height: 844 }
const ONE = { filters: { projects: ['webhooks'] } }
const open = (options: Parameters<typeof start>[0] & { change?: (o: Payload) => void } = {}) =>
  start({
    fake: programme(options.change),
    env: WIDE,
    ...options,
    storage: { view: 'timeline', ...options.storage },
  })
type Track = {
  id: string
  label: string
  note?: string
  spans: {
    id: string
    label?: string
    open?: boolean
    lands?: number
    note?: string
    who?: { name: string }[]
    items?: { id: string; ask?: boolean; who?: { name: string } }[]
  }[]
}
const tracks = (host: { prop: (t: string, p: string) => unknown }) => host.prop('lanes', 'tracks') as Track[]

describe('the timeline of every project', () => {
  it('past the lanes it can draw, it says how many projects are left out', async () => {
    const { host } = await open({
      change: (o) => {
        const [row] = o.projects
        if (o.projects.length === 1) return
        o.projects = Array.from({ length: 70 }, (_, i) => ({ ...row, id: `p${i}`, name: `Project ${i}` }))
      },
    })
    await host.tick(50)
    expect(tracks(host)).toHaveLength(64)
    expect(host.prop('more-lanes', 'text')).toBe('6 more projects without a lane: choose one above to see it')
  })

  it('is a lane for each, with its milestones, when they land late, and who is on them', async () => {
    const { host } = await open()
    expect(host.prop('headline', 'text')).toBe('1 milestone is due in the next 7 days')
    expect(sentenceOf(host, 'headline-more')).toBe('Signed payloads lands 2 days late. Five agents are working.')
    expect(tracks(host).map((t) => [t.label, t.spans.length])).toEqual([
      ['Webhooks v2', 4],
      ['Billing migration', 4],
      ['Mobile onboarding', 3],
      ['Search v2', 3],
      ['Docs site', 1],
    ])
    const [webhooks, , , , docs] = tracks(host)
    const [retry, signed, audit] = webhooks.spans
    expect(signed).toMatchObject({ label: 'Signed payloads', detail: '7/12', note: 'Dec 22, 2 days late' })
    expect(signed.who?.map((w) => w.name)).toEqual(['Backend Engineer', 'Frontend Engineer', 'product-manager'])
    // One that is over, or lands in time, says no other day than its own.
    for (const each of [retry, audit]) expect(each).not.toHaveProperty('lands')
    expect(docs.spans).toEqual([expect.objectContaining({ open: true, a11y: 'No milestones yet' })])
    for (const [i, each] of ['5', '8', '8'].entries())
      expect(host.prop(['next-sp', 'next-rb', 'next-ld'][i], 'a11yLabel')).toMatch(new RegExp(`^${each} days left: `))
  })

  it('a milestone opens its project with that one picked; a lane opens the project', async () => {
    const { host } = await open()
    await host.select('lanes', 'webhooks', 'sa')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(host.prop('lanes', 'selected')).toBe('sa')
    const other = await open()
    await other.host.select('lanes', 'docs', '@none')
    await other.host.settle()
    expect(other.host.prop('project', 'text')).toBe('Docs site')
    expect(other.host.findAll('first-milestone')).toHaveLength(1)
  })

  it('month or quarter is kept, and what waits is answered under the lanes', async () => {
    const { host, fake } = await open()
    const days = () => ((host.prop('lanes', 'to') as number) - (host.prop('lanes', 'from') as number)) / 86_400_000
    expect(days()).toBe(91)
    await host.select('span', 0)
    expect(days()).toBe(35)
    expect(host.storage.get('span')).toBe('month')
    expect(host.prop('you-count', 'text')).toBe('4 for you')
    fake.overrides['question::answer'] = () => ({ outcome: 'answered' })
    await host.press({ type: 'Button', text: '30 days' })
    await host.settle()
    expect(callsOf(host, 'question::answer')).toHaveLength(1)
    await host.press('go-through')
    await host.settle()
    expect(topCard(host)?.name).toBe('ticket')
  })

  it('a low window scrolls whole; with nothing to do under them the lanes take the room', async () => {
    const low = await open({ env: { ...WIDE, height: 420 } })
    expect(low.host.find('timeline').type).toBe('Scroll')
    const { host } = await open({
      change: (o) => {
        o.for_you = []
      },
    })
    expect(host.find('timeline').type).toBe('Column')
    expect(host.findAll('go-through')).toHaveLength(0)
  })

  it('no project yet makes the first one, and an older worker says to update it', async () => {
    const { host } = await open({
      change: (o) => {
        o.projects = []
      },
    })
    expect(host.findAll('new-first-project')).toHaveLength(1)
    const old = await start({ env: WIDE, storage: { view: 'timeline' } })
    expect(old.host.findAll('older-worker')).toHaveLength(1)
  })
})

describe('the timeline of one project', () => {
  it('past the lanes it can draw, it says how many milestones are left out, completed ones first', async () => {
    const { host } = await open({
      storage: ONE,
      change: (o) => {
        const [done, , , last] = o.projects[0].milestones
        o.projects[0].milestones = Array.from({ length: 70 }, (_, i) => ({ ...(i < 9 ? done : last), id: `m${i}` }))
      },
    })
    await host.tick(50)
    expect(tracks(host).map((t) => t.id)).toEqual(Array.from({ length: 64 }, (_, i) => `m${i + 6}`))
    expect(host.prop('more-lanes', 'text')).toBe('6 more milestones without a lane')
  })

  it('has a block for each ticket, and the tickets of the milestone picked by state', async () => {
    const { host } = await open({ storage: ONE })
    expect(host.prop('lanes', 'selected')).toBe('sp')
    const signed = tracks(host)[1]
    expect(signed).toMatchObject({ n: 2, lead: '7 of 12', detail: '2 days late', detailTone: 'attention' })
    expect(signed.spans[0].items).toHaveLength(12)
    expect(signed.spans[0].items?.filter((i) => i.who).map((i) => i.who?.name)).toEqual([
      ...['Backend Engineer', 'Frontend Engineer', 'product-manager'],
    ])
    expect(host.prop('picked-words', 'text')).toBe('5 left, due Dec 20, 2 days late')
    expect(host.findAll('piece-KAN-58')).toHaveLength(1)
    // Picked again, no lane is; picked in the ring, that one is.
    await host.select('lanes', 'sp')
    expect(host.findAll('picked')).toHaveLength(0)
    await host.select('ring-webhooks', 'ga')
    expect(host.prop('picked-words', 'text')).toBe('9 left, due Jan 5, 4 days late')
    // A block opens its ticket.
    await host.select('lanes', 'sp', 'sp', signed.spans[0].items?.[8].id)
    await host.settle()
    expect(topCard(host)?.name).toBe('ticket')
  })

  it('on the board, the milestone that is open here is the one it is about, not the one before', async () => {
    const { host } = await open({ storage: { filters: { projects: ['webhooks'], milestones: ['sa'] } } })
    await host.select('lanes', 'ga')
    await host.press('open-board')
    await host.settle()
    expect(host.prop('views-wide', 'selected')).toBe(2)
    await host.tick(1_000)
    expect(host.storage.get('filters')).toMatchObject({ projects: ['webhooks'], milestones: ['ga'] })
  })

  it('is there at once from the answer for every project, while its own is read', async () => {
    const { host, fake } = await open()
    fake.hold('overview::get')
    await host.select('lanes', 'webhooks')
    expect(tracks(host)).toHaveLength(4)
    expect(host.findAll('landing')).toHaveLength(0)
    expect(shown(host, 'you')).toBe(true)
    fake.release('overview::get')
    await host.settle()
    expect(host.findAll('landing')).toHaveLength(1)
  })

  it('more agents move the lanes before anything is changed', async () => {
    const { host, fake } = await open({ storage: ONE })
    const answer = fake.overview
    fake.overview = (p) => {
      const o = answer?.(p) as Payload
      if (p.agents) Object.assign(o.projects[0].milestones[1], { lands: o.projects[0].milestones[1].due, off_days: 0 })
      return o
    }
    expect(tracks(host)[1].spans[0].note).toBe('Lands Dec 22')
    await host.step('say', 'agents', 1)
    await host.tick(300)
    expect(tracks(host)[1].spans[0].note).toBeUndefined()
    expect(callsOf(host, 'project::agents').every((p) => p.dry_run)).toBe(true)
  })
})

describe('what waits, under the lanes', () => {
  const answers = (host: Awaited<ReturnType<typeof open>>['host'], key: string) =>
    host
      .findAll({ type: 'Button' }, { within: host.find(`ask-${key}`).id })
      .map((n) => [n.props?.text, n.props?.weight])
  it('a long answer takes the larger part of its card', async () => {
    const { host } = await open({ env: { ...WIDE, width: 1354 } })
    expect(answers(host, 'KAN-58')).toEqual([
      ['7 days', 1],
      ['30 days', 1],
      ['90 days', 1],
    ])
    const [[, both], [, only]] = answers(host, 'KAN-77') as [string, number][]
    expect(only).toBeGreaterThan(2 * both)
  })
  it('answers that would be cut even so are given on the ticket', async () => {
    const { host } = await open({
      env: { ...WIDE, width: 1354 },
      change: (o) => {
        const [both, only] = o.for_you.find((n: Payload) => n.ticket.key === 'KAN-77')?.question.options ?? [{}, {}]
        both.label = 'Keep both a month'
        only.label = 'Drop the old one'
      },
    })
    expect(answers(host, 'KAN-77').map(([text]) => text)).toEqual(['Answer it'])
  })
})

it('what waits is said in fewer words where there is little room', () => {
  const today = dayOf('2026-12-15') as number
  const said = (kind: Need['kind'], due: string | null, letters: number) => {
    const need = { kind, due } as Need
    return [needTitle(need, 'Backend Engineer', today), needBrief(need, 'Backend Engineer', today, letters)]
  }
  expect(said('ask', null, 21)).toEqual(['Backend Engineer asks', 'Backend Engineer asks'])
  expect(said('ask', null, 20)).toEqual(['Backend Engineer asks', 'Asks you'])
  expect(said('ready', null, 12)).toEqual(['Ready for you', 'Ready'])
  expect(said('yours', null, 4)).toEqual(['Yours', 'Yours'])
  for (const [due, whole, brief] of [
    ['2026-12-15', 'Yours, due today', 'Yours, today'],
    ['2026-12-16', 'Yours, due tomorrow', 'Yours, tomorrow'],
    ['2026-12-18', 'Yours, due Friday', 'Yours, Fri'],
    ['2026-12-30', 'Yours, due Dec 30', 'Yours, Dec 30'],
    ['2027-12-30', 'Yours, due Dec 30, 2027', 'Yours, Dec 2027'],
    ['2026-12-03', 'Yours, 12 days late', 'Yours, 12d late'],
  ])
    expect(said('yours', due, 15)).toEqual([whole, brief])
})

describe('down the page, on a phone', () => {
  const marks = (host: { prop: (t: string, p: string) => unknown }) =>
    (host.prop('spine', 'items') as { mark: string; label?: string; detail?: string }[]).map((i) =>
      [i.mark, i.label, i.detail].filter(Boolean).join(' '),
    )

  it('what is over, today, what waits, then a date at a time', async () => {
    const { host } = await open({ env: PHONE })
    expect(marks(host).slice(0, 6)).toEqual([
      'done',
      'now Today',
      'ask For you 1 of 4',
      'due Dec 20 5 days',
      ...['due Dec 23 8 days', 'due Dec 23 8 days'],
    ])
    expect(marks(host).at(-1)).toBe('dot')
    expect(host.findAll('without-milestones')).toHaveLength(1)
    await host.press('spine-over')
    expect(host.findAll({ type: 'Text', text: 'Retry policy' })).toHaveLength(1)
    // Its card is as wide as what it says: one that fills the page covers the word Today and the line across.
    expect(host.prop('at-work', 'alignSelf')).toBe('start')
    expect(host.findAll({ type: 'Avatar' }, { within: host.find('spine-working').id })).toHaveLength(4)
    await host.press('spine-working')
    expect(marks(host)[2]).toBe('dot')
    expect(host.findAll('work-KAN-62')).toHaveLength(1)
    await host.press('you-more')
    expect(host.findAll('wait-KAN-72')).toHaveLength(1)
    await host.press('ms-rb')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Billing migration')
  })

  it('of one project, with the tickets of the milestone picked', async () => {
    const { host } = await open({ env: PHONE, storage: ONE })
    expect(host.prop('headline', 'text')).toBe('Webhooks v2 lands on Jan 9')
    expect(sentenceOf(host, 'headline-more')).toBe('4 days late, with 4 agents. 24 of 44 tickets are done.')
    expect(host.findAll('piece-KAN-58')).toHaveLength(0)
    await host.press('ms-sp')
    expect(host.findAll('piece-KAN-58')).toHaveLength(1)
    await host.press('ms-sp')
    expect(host.findAll('piece-KAN-58')).toHaveLength(0)
  })

  it('one that is over opens like the others: what was done in it, and the way to the board', async () => {
    const { host } = await open({ env: PHONE, storage: ONE })
    await host.press('spine-over')
    expect(host.findAll('over-picked')).toHaveLength(0)
    await host.press('over-rp')
    expect(host.findAll('over-picked')).toHaveLength(1)
    expect(host.prop('more-of-it', 'text')).toBe('and 6 more')
    await host.press('over-rp')
    expect(host.findAll('over-picked')).toHaveLength(0)
    await host.press('over-rp')
    await host.press('open-board')
    await host.tick(1_000)
    expect(host.storage.get('filters')).toMatchObject({ milestones: ['rp'] })
    // Its card is the one in sight over them, and not the first one still open.
    expect(host.prop('strip-scroll', 'at')).toBe(0)
    // All of it is done: the board opens at the column that has it, and not at an empty one.
    const { titles, selected } = host.lanes('lanes')
    expect(titles[selected]).toBe('Done')
    // Nobody chose that column, so it isn't where the board opens the next time; chosen then, it is.
    expect(host.storage.get('lane')).toBeUndefined()
    await host.select('lanes', selected)
    await host.tick(1_000)
    expect(host.storage.get('lane')).toBe('done')
  })

  it.each([
    'milestone',
    'who',
  ])('and the board shows it by state when it stood by %s, where only open ones are', async (group) => {
    const { host } = await open({ storage: { ...ONE, group } })
    await host.select('lanes', 'rp')
    await host.press('open-board')
    await host.settle()
    expect(host.lanes('lanes').titles).toContain('Done')
    expect(countOf(host, 'done')).toBe('14')
    await host.tick(1_000)
    expect(host.storage.get('group')).toBe(group)
  })

  it('from the line of every project, one that is over is there with its tickets', async () => {
    const { host } = await open({ env: PHONE })
    await host.press('spine-over')
    await host.press('over-rp')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(host.findAll('over-picked')).toHaveLength(1)
  })

  it('hundreds of milestones come a few at a time', async () => {
    const { host } = await open({
      env: PHONE,
      change: (o) => {
        const [p] = o.projects
        const [m] = p.milestones.slice(-1)
        p.milestones = Array.from({ length: 200 }, (_, i) => ({ ...m, id: `m${i}`, n: i + 1 }))
        o.projects = [p]
      },
    })
    expect(host.findAll({ type: 'Pin' }).length + host.findAll({ type: 'Meter' }).length).toBeLessThan(20)
    await host.press('more-milestones')
    expect(marks(host).filter((m) => m.startsWith('due'))).toHaveLength(36)
  })
})

describe('the words over the lanes', () => {
  const o = read(overviewOf()) as Overview
  const when = whenOf(o)
  const [webhooks, , mobile, search, docs] = o.projects
  const said = (projects: typeof o.projects, working = 0) => {
    const { title, parts } = headline(projects, working, when)
    return [title, parts.map((p) => (typeof p === 'string' ? p : p.text)).join(' ')]
  }
  const only = (fields: Partial<Milestone>) => ({ ...webhooks, milestones: [{ ...webhooks.milestones[1], ...fields }] })
  const day = 86_400_000

  it('say what is due, what is late and who works, and never leave a hole', () => {
    expect(said([mobile, webhooks], 1)).toEqual([
      '1 milestone is due in the next 7 days',
      'Signed payloads lands 2 days late. One agent is working.',
    ])
    expect(said([mobile])).toEqual(['Last details is due next, on Dec 23', 'It lands in time. Nobody is at work now.'])
    expect(said([only({ due: (webhooks.milestones[1].due as number) - 9 * day })])[0]).toBe(
      '1 milestone is past the day it was due',
    )
    expect(said([only({ due: null, off_days: null })])[0]).toBe('No milestone has a due date yet')
    expect(said([only({ state: 'completed' })])[0]).toBe('Every milestone is completed')
    expect(said([docs])).toEqual([
      'No milestones yet',
      'A milestone is a few tickets and the day they should be done. Nobody is at work now.',
    ])
    // No pace, no date to land on: nothing is said of it.
    expect(said([search], 14)[1]).toBe('14 agents are working.')
    // With a pace and no milestone there is a day, and without a pace there is none.
    expect(projectHeadline(docs, when).title).toBe('Docs site lands on Jan 12')
    expect(projectHeadline({ ...docs, lands: null }, when).title).toBe('Docs site has no date yet')
    expect([leftWords(when.today, when.today), leftWords(when.today + 1, when.today), leftWords(1, 3)]).toEqual([
      ['Today', ''],
      ['1', 'day left'],
      ['2', 'days ago'],
    ])
  })

  it('the next ones come by their day, and those without one last', () => {
    const [first, ...rest] = nextOf([only({ due: null, lands: null }), mobile, search], when)
    expect(first.milestone.name).toBe('Last details')
    expect(rest.at(-1)?.day).toBeNull()
  })

  it('a day whose midnight the clocks skip begins when they are put forward', () => {
    const skips = Date.UTC(2026, 8, 6, 4)
    const it = calendar([
      [Date.UTC(2026, 3, 5, 3), -240],
      [skips, -180],
    ])
    const day = dayOf('2026-09-06') as number
    expect(it.starts(day)).toBe(skips)
    expect([-1, 1].map((d) => it.starts(day + d))).toEqual([Date.UTC(2026, 8, 5, 4), Date.UTC(2026, 8, 7, 3)])
  })

  it('a day that is years away doesn’t squeeze the others, and one off the axis is said', () => {
    const far = { ...webhooks.milestones[3], due: when.calendar.starts(when.today + 5000) }
    const axis = axisOfProject([...webhooks.milestones.slice(0, 2), far], when)
    expect((axis.to - axis.from) / day).toBeLessThan(80)
    const later = { ...only({ start: (axis.to as number) + 40 * day, due: axis.to + 50 * day, lands: null }) }
    const [track] = projectTracks([later], axisOf('month', when), when, () => [])
    expect(track).toMatchObject({ spans: [], note: expect.stringMatching(/^Signed payloads starts /) })
  })

  it('without a day to end on a milestone goes on, and one of 200 tickets is a bar', () => {
    const [ticket] = webhooks.milestones[1].tickets ?? []
    const row = (fields: Partial<Milestone>) => milestoneTracks(only(fields), when, () => undefined)[0].spans[0]
    expect(row({ due: null, lands: null, off_days: null })).toMatchObject({ open: true })
    const many = row({ tickets: Array.from({ length: 200 }, () => ticket) })
    expect(many).not.toHaveProperty('items')
    expect(many.parts).toBeDefined()
    // Completed after its day, it goes on to the day it was.
    const at = (webhooks.milestones[1].due as number) + 3 * day
    expect(row({ state: 'completed', completed_at: at })).toMatchObject({ to: at })
  })
})

describe('an answer that says the same again', () => {
  it('is the very same project, milestone and list: only what changed is read, and drawn', () => {
    const before = read(overviewOf()) as Overview
    const raw = overviewOf()
    raw.projects[0].milestones[1].tickets[0].title = 'Another title'
    const now = read(raw, before) as Overview
    expect(now.projects.map((p, i) => p === before.projects[i])).toEqual([false, true, true, true, true])
    const [was, is] = [before.projects[0].milestones, now.projects[0].milestones]
    expect(is.map((m, i) => m === was[i])).toEqual([true, false, true, true])
    expect(is[1].tickets?.[0].title).toBe('Another title')
    // One that isn't there any more, or in another place, is told from the others by its id.
    const less = overviewOf()
    less.projects.splice(1, 1)
    expect((read(less, before) as Overview).projects).toEqual(before.projects.filter((_, i) => i !== 1))
    expect((read(less, before) as Overview).projects[1]).toBe(before.projects[2])
    // A field more or less is a change too.
    const bare = overviewOf()
    delete bare.projects[4].pace
    expect((read(bare, before) as Overview).projects[4]).not.toBe(before.projects[4])
  })
})

describe('the ring and the timeline', () => {
  /** What one message of the script makes and takes away, by the pieces in the tree before it. */
  const turn = async (host: TestHost, to: number) => {
    const of = (type: string) => host.findAll({ type }).map((n) => n.id)
    const were = [...of('Ring'), ...of('Timeline')]
    const from = host.messages.length
    await host.select('views-wide', to)
    await host.tick(1_000)
    type Op = { op: string; id: number; type: string }
    const steps = host.messages.slice(from).map((m) => decodeMessage(m, 'fromVm') as Op[])
    const made = (ops: Op[]) => ops.filter((o) => o.op === 'create' && (o.type === 'Ring' || o.type === 'Timeline'))
    const first = steps.findIndex((ops) => made(ops).length)
    return {
      came: made(steps[first]),
      were,
      gone: were.every((id) => !host.findAll({}).some((n) => n.id === id)),
      takes: steps[first].some((o) => o.op === 'remove'),
    }
  }
  const arcs = (host: TestHost, among?: number[]) =>
    host
      .findAll({ type: 'Ring' })
      .filter((n) => !among || among.includes(n.id))
      .flatMap((n) => ((n.props?.arcs ?? []) as { id: string }[]).map((a) => a.id))
  const spans = (host: TestHost) => tracks(host).flatMap((t) => t.spans.map((s) => s.id))

  for (const [what, storage] of [
    ['every project', {}],
    ['one project', ONE],
  ] as const)
    it(`take each other's place in one commit, by the same ids, for ${what}`, async () => {
      const { host } = await open({ storage: { ...storage, view: 'pulse' }, now: NOW })
      await host.tick(1_000)
      const rings = arcs(host)
      expect(rings.length).toBeGreaterThan(3)
      const there = await turn(host, 1)
      expect([there.came.filter((o) => o.type === 'Timeline').length, there.takes, there.gone]).toEqual([1, true, true])
      // A lane can also have what is in no milestone.
      expect(spans(host).filter((id) => !id.startsWith('@'))).toEqual(rings)
      const back = await turn(host, 0)
      expect([back.takes, back.gone]).toEqual([true, true])
      expect(
        arcs(
          host,
          back.came.map((o) => o.id),
        ),
      ).toEqual(rings)
    })
})
