/**
 * The project a conversation works on, in its Context: drawn from what `kanban::sessions::project` answers
 * (tests/fixtures/session-project.json, which the worker's own tests write).
 */
import { readFileSync } from 'node:fs'
import type { NodeView, TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { AGAIN_BY } from '../src/rest'
import { across, endsSaid, inView, nowSaid, type SessionProject } from '../src/session'
import { FakeKanban, type Payload, shown, start, topCard } from './fake'

const NOW = Date.parse('2026-12-16T14:02:00Z')
const MINUTE = 60_000
const answer = JSON.parse(readFileSync(new URL('../../tests/fixtures/session-project.json', import.meta.url), 'utf8'))
/** What the worker answers, changed. */
const known = (change: (p: SessionProject & Payload) => void = () => {}, more = true): Payload => {
  const { params } = structuredClone(answer)
  change(params.project)
  return more ? params : { ...params, more: [] }
}

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function pane(params = known(), w = 354) {
  const fake = new FakeKanban()
  const started = await start({ fake, mount: false, now: NOW, storage: { view: undefined as never } })
  host = started.host
  const inst = await host.mountContext('project', params as never, { w, session: 's-1' })
  await host.settle()
  return { ...started, inst }
}
const text = (tag: string) => String(host.prop(tag, 'text') ?? '')
const pile = (i: number) => (host.prop(`pile-${i}`, 'items') as Payload[]).map((b) => b.state).join(' ')
const times = (n: number, state: string) => Array.from({ length: n }, () => state).join(' ')

describe('what it shows', () => {
  it('is the project, a pile for each milestone and the ticket at work', async () => {
    const { inst } = await pane()
    expect([text('name'), text('done'), text('ends')]).toEqual(['Checkout in one page', '13', 'Ends on Friday'])
    expect([0, 1, 2].map((i) => [text(`pile-name-${i}`), text(`pile-far-${i}`)])).toEqual([
      ['Cart', 'Done'],
      ['Checkout', '7 of 10'],
      ['Launch', '6 to come'],
    ])
    expect(pile(0)).toBe(times(6, 'done'))
    expect(pile(1)).toBe(`${times(7, 'done')} doing ${times(2, 'todo')}`)
    expect(host.prop('pile-1', 'columns') ?? 3).toBe(3)
    expect(host.prop('pile-1', 'label')).toBe('Checkout: 7 of 10 done')
    expect([text('ticket-now'), text('ticket-title'), text('ticket-key')]).toEqual([
      'Now',
      'Gift cards at checkout',
      'ACME-14',
    ])
    expect(shown(host, 'which')).toBe(false)
    expect(host.contextShows(inst)).toEqual({
      shows: 'view',
      text: 'Checkout in one page: 13 of 22 tickets are done. Now: Gift cards at checkout, ACME-14.',
    })
    // It asks the worker for nothing: all of it came with the answer.
    expect(host.transcript.slice(1).filter((m) => m.dir === 'fromVm' && m.message.includes('"kanban::'))).toEqual([])
  })

  it('leaves room in each of its rows on a phone, where a Column that stretches takes all of it', async () => {
    const { inst } = await pane()
    const greedy = (under: NodeView): NodeView[] =>
      Object.values(under.slots ?? {})
        .flat()
        .flatMap((child) => {
          const { align = 'stretch', weight, width } = child.props ?? {}
          const takes = under.type === 'Row' && child.type === 'Column' && align === 'stretch' && !weight && !width
          return [...(takes ? [child] : []), ...greedy(child)]
        })
    expect(greedy(host.tree(inst) as NodeView)).toEqual([])
  })

  it('moves a ticket from one state to the next, and goes on to another', async () => {
    const { inst } = await pane()
    const done = known((p) => {
      Object.assign(p.counts, { done: 14, doing: 0 })
      Object.assign(p.parts[1], { done: 8, doing: 0 })
      Object.assign(p.ticket as Payload, { stage: 'done', since: NOW })
    })
    await host.setKnown(inst, done as never)
    expect([text('done'), text('ticket-now'), text('pile-far-1')]).toEqual(['14', 'Just done', '8 of 10'])
    expect(pile(1)).toBe(`${times(8, 'done')} ${times(2, 'todo')}`)
    const next = known((p) => {
      Object.assign(p.counts, { done: 14, todo: 7 })
      Object.assign(p.parts[1], { done: 8, todo: 1 })
      p.ticket = { key: 'ACME-15', title: 'Receipt by mail', stage: 'doing', part: 1, since: NOW }
    })
    await host.setKnown(inst, next as never)
    expect([text('ticket-now'), text('ticket-key')]).toEqual(['Now, just begun', 'ACME-15'])
    await host.tick(3 * MINUTE)
    expect(text('ticket-now')).toBe('Now')
  })

  it('is one wide pile where there are no milestones, and has no strip where there is no ticket', async () => {
    await pane(
      known((p) => {
        p.parts = []
        delete p.ticket
      }, false),
    )
    expect(host.findAll({ type: 'Blocks' })).toHaveLength(1)
    expect(host.prop('pile-0', 'columns')).toBe(10)
    expect([shown(host, 'pile-name-0'), shown(host, 'ticket'), shown(host, 'others')]).toEqual([false, false, false])
  })

  it('shows the milestones around the one it is at, and which they are', async () => {
    await pane(
      known((p) => {
        const step = (n: number) => ({
          id: `m${n}`,
          name: `Step ${n}`,
          done: 0,
          review: 0,
          doing: 0,
          todo: 2,
          total: 2,
        })
        p.parts = [...p.parts, ...[4, 5, 6, 7, 8].map(step)]
        p.before = 4
        if (p.ticket) p.ticket.part = 5
      }),
    )
    expect([0, 1, 2, 3].map((i) => text(`pile-name-${i}`))).toEqual(['Step 5', 'Step 6', 'Step 7', 'Step 8'])
    expect(text('which')).toBe('Milestones 9 to 12 of 12')
  })
})

describe('a touch', () => {
  it('opens the ticket, on the board it is on', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'Gift cards at checkout', status: 'in_progress', key: 'ACME-14' })
    host = (await start({ fake, mount: false, now: NOW })).host
    await host.mountContext('project', known() as never, { w: 354 })
    await host.press('ticket')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'ACME-14' } })
  })

  it('looks at the one before it, until the conversation goes on to another', async () => {
    const { inst } = await pane()
    expect(text('others')).toBe('Also Photos in Storage')
    await host.press('others')
    expect([text('name'), text('ends'), text('others')]).toEqual([
      'Photos in Storage',
      'Lands Dec 23',
      'Also Checkout in one page',
    ])
    // News of the same project leaves it there.
    await host.setKnown(inst, known((p) => (p.changed += 1)) as never)
    expect(text('name')).toBe('Photos in Storage')
    const two = known()
    const other = { ...structuredClone(two.more[0]), id: 'p-3', name: 'Mugs' }
    await host.setKnown(inst, { ...two, project: other, more: [two.project, two.more[0]] } as never)
    expect([text('name'), text('others')]).toEqual(['Mugs', 'Also Checkout in one page and 1 more'])
    // Each press goes to the next one, and round again.
    const seen = []
    for (const _ of [1, 2, 3]) {
      await host.tick(AGAIN_BY)
      await host.press('others')
      seen.push(text('name'))
    }
    expect(seen).toEqual(['Checkout in one page', 'Photos in Storage', 'Mugs'])
  })

  it('made twice quickly looks at one project, not at the first again', async () => {
    await pane()
    await host.press('others')
    await host.tick(150)
    await host.press('others')
    expect([text('name'), text('others')]).toEqual(['Photos in Storage', 'Also Checkout in one page'])
    await host.tick(AGAIN_BY)
    await host.press('others')
    expect(text('name')).toBe('Checkout in one page')
  })

  it('opens no ticket that has just come under it', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'Receipt by mail', status: 'in_progress', key: 'ACME-15' })
    host = (await start({ fake, mount: false, now: NOW })).host
    const inst = await host.mountContext('project', known() as never, { w: 354 })
    const next = known((p) => {
      p.ticket = { key: 'ACME-15', title: 'Receipt by mail', stage: 'doing', part: 1, since: NOW }
    })
    await host.setKnown(inst, next as never)
    await host.press('ticket')
    await host.settle()
    expect(topCard(host)?.name).not.toBe('ticket')
    await host.tick(AGAIN_BY)
    await host.press('ticket')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'ACME-15' } })
  })
})

describe('the words and the sizes', () => {
  const p = (due?: string, lands?: string, done = 1): SessionProject => ({
    id: 'p',
    name: 'P',
    counts: { done, review: 0, doing: 0, todo: 4 - done, total: 4 },
    due,
    lands,
    parts: [],
  })
  it('says when it ends as a person would', () => {
    // It has a VM of its own for `afterEach`.
    const said = (due?: string, lands?: string, done?: number) => endsSaid(p(due, lands, done), '2026-12-16')
    expect(said('2026-12-16')).toBe('Ends today')
    expect(said('2026-12-17')).toBe('Ends tomorrow')
    expect(said('2026-12-18')).toBe('Ends on Friday')
    expect(said('2027-01-14')).toBe('Ends Jan 14')
    expect(said('2026-12-15')).toBe('1 day late')
    expect(said(undefined, '2026-12-19')).toBe('Lands on Saturday')
    expect(said(undefined, '2027-01-14')).toBe('Lands Jan 14')
    expect(said('2026-12-10', undefined, 4)).toBe('All done')
    expect(said()).toBe('')
    const ticket = { key: 'K', title: 'T', part: 0, since: NOW }
    expect(nowSaid({ ...ticket, stage: 'done' }, NOW + 60 * MINUTE)).toBe('Done')
    expect(nowSaid({ ...ticket, stage: 'review' }, NOW)).toBe('In review')
  })

  it('puts as many blocks side by side as keep a pile low', () => {
    expect([across(10, 98), across(12, 98), across(40, 98), across(22, 322), across(900, 322)]).toEqual([
      3, 3, 6, 10, 16,
    ])
    const long = { ...p(), parts: Array.from({ length: 9 }, () => ({ ...p().counts })) }
    expect(inView(long, 322).piles).toHaveLength(4)
    expect(inView(long, 248).piles).toHaveLength(3)
  })
})
