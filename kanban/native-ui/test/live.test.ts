/**
 * Live updates (design §8.4): the card of each `kanban::on-change` call patches the
 * board (partial lanes too), the open ticket takes what each event carries and
 * reads itself again only when one was missed, `config.updated` reads the board again, and nothing is observed off
 * screen.
 */
import { IiiError, iii } from '@iii-dev/native-ui'
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it, vi } from 'vitest'
import { listen } from '../src/api'
import {
  boardReads,
  callsOf,
  cards,
  countOf,
  FakeKanban,
  goTo,
  itemOf,
  keysOf,
  onTop,
  openCard,
  type Payload,
  type Started,
  sample,
  sentenceOf,
  start,
  talkOf,
  tapLink,
} from './fake'
import { programme } from './world'

describe('an observer that never began', () => {
  /** Listens, and leaves or not before the host answers `code`; answers with what was reported. */
  const reported = async (code: string, leaves: boolean) => {
    let refuse = (_: Error) => {}
    const ready = new Promise<void>((_, no) => {
      refuse = no
    })
    const on = vi.spyOn(iii, 'on').mockReturnValue(Object.assign(() => {}, { ready }) as never)
    const said = vi.spyOn(iii, 'reportError').mockImplementation(() => {})
    try {
      const off = listen(() => {})
      if (leaves) off()
      refuse(new IiiError(code, 'No'))
      expect(await off.ready).toBe(false)
      return said.mock.calls.length
    } finally {
      on.mockRestore()
      said.mockRestore()
    }
  }

  it('is said when the worker refused it, not when the page went first', async () => {
    expect(await reported('function_not_found', false)).toBe(1)
    expect(await reported('cancelled', true)).toBe(0)
  })
})

describe('the board follows kanban::on-change', () => {
  it('creates, moves, updates, deletes and restores what others do', async () => {
    const { host, fake } = await start()
    const reads = callsOf(host, 'board::get').length
    await fake.elsewhere('ticket::create', { title: 'From an agent', status: 'todo' })
    expect(keysOf(host, 'todo')).toEqual(['KAN-2', 'KAN-6'])
    await fake.elsewhere('ticket::move', { id: 'KAN-6', status: 'in_review', index: 0 })
    expect(keysOf(host, 'todo')).toEqual(['KAN-2'])
    expect(keysOf(host, 'in_review')).toEqual(['KAN-6', 'KAN-4'])
    await fake.elsewhere('ticket::update', { id: 'KAN-6', title: 'Renamed by the agent' })
    expect(cards(host, 'in_review')[0]).toMatchObject({ title: 'Renamed by the agent' })
    await fake.elsewhere('ticket::delete', { id: 'KAN-6' })
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
    expect(countOf(host, 'in_review')).toBe('1')
    await fake.elsewhere('ticket::restore', { id: 'KAN-6' })
    expect(keysOf(host, 'in_review')).toEqual(['KAN-6', 'KAN-4'])
    expect([countOf(host, 'todo'), countOf(host, 'in_progress'), countOf(host, 'in_review')]).toEqual(['1', '1', '2'])
    // Every change came by the event: no board read.
    expect(callsOf(host, 'board::get').length).toBe(reads)
  })

  it('keeps the counts of a partial lane: a card past its rows counts, one moved out of it too', async () => {
    const fake = sample()
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const { host } = await start({ fake })
    expect(countOf(host, 'done')).toBe('61')
    // Created at the end of Done: counted, not drawn (it comes with the paging).
    await fake.elsewhere('ticket::create', { title: 'Late', status: 'done' })
    expect(countOf(host, 'done')).toBe('62')
    expect(cards(host, 'done')).toHaveLength(50)
    // A card the app never read leaves Done for To do: drawn there, out of Done's count.
    await fake.elsewhere('ticket::move', { id: 'KAN-60', status: 'todo', index: 0 })
    expect(keysOf(host, 'todo')).toEqual(['KAN-60', 'KAN-2'])
    expect([
      countOf(host, 'todo'),
      countOf(host, 'in_progress'),
      countOf(host, 'in_review'),
      countOf(host, 'done'),
    ]).toEqual(['2', '1', '1', '61'])
    // The next page still lines up.
    await host.press('more:done')
    await host.settle()
    expect(cards(host, 'done')).toHaveLength(61)
    expect(new Set(keysOf(host, 'done')).size).toBe(61)
  })

  it('an event older than what the board has, or repeated, changes nothing', async () => {
    const { host, fake } = await start({ live: false })
    const t = fake.get('KAN-5')
    if (!t) throw new Error('no KAN-5')
    const stale = { ...fake.summary(t), title: 'Stale title' }
    t.title = 'Fresh title'
    t.updated_at = fake.stamp()
    const event = (ticket: Record<string, any>) =>
      ({ event: 'ticket.updated', ticket_id: t.id, ticket_key: t.key, ticket, at: ticket.updated_at }) as never
    await host.emitObserved('kanban::on-change', event(fake.summary(t)))
    await host.emitObserved('kanban::on-change', event(stale))
    await host.emitObserved('kanban::on-change', event(fake.summary(t)))
    await host.settle()
    expect(cards(host, 'backlog')[0]).toMatchObject({ title: 'Fresh title' })
    expect(keysOf(host, 'backlog')).toEqual(['KAN-5'])
  })

  it('config.updated reads the board again: new columns appear as lanes', async () => {
    const { host, fake } = await start()
    fake.columns.splice(4, 0, { id: 'qa', label: 'QA' })
    await host.emitObserved('kanban::on-change', { event: 'config.updated', at: new Date().toISOString() })
    await host.settle()
    expect(host.lanes('lanes').titles).toEqual([
      'To do',
      'In progress',
      'In review',
      'QA',
      'Done',
      'Backlog',
      'Canceled',
    ])
    expect(host.findAll('lane:qa')).toHaveLength(1)
  })

  it('a card in a project the app has not heard of reads the board again, after the burst', async () => {
    const { host, fake } = await start()
    fake.projects.push({ id: 'p9', name: 'Brand new', color: 'green', lead: null, archived_at: null })
    const reads = callsOf(host, 'board::get').length
    await fake.elsewhere('ticket::update', { id: 'KAN-5', project: 'p9' })
    await fake.elsewhere('ticket::update', { id: 'KAN-2', project: 'p9' })
    expect(callsOf(host, 'board::get').length).toBe(reads)
    await host.tick(400)
    await host.settle()
    expect(callsOf(host, 'board::get').length).toBe(reads + 1)
  })

  it('binds nothing off screen, and binds again (then reads) when back', async () => {
    const { host, fake } = await start()
    await host.env({ visible: false })
    expect(host.subscriptions.size).toBe(0)
    fake.host = null
    fake.answer('kanban::ticket::create', { title: 'Missed', status: 'todo' })
    fake.host = host
    await host.env({ visible: true })
    await host.settle()
    expect(keysOf(host, 'todo')).toEqual(['KAN-2', 'KAN-6'])
  })
})

describe('this app’s own writes keep a partial lane’s count', () => {
  /** Done holds 61 tickets, 50 of them read; KAN-60 is past the first page, and KAN-4's text links to it. */
  async function partialDone() {
    const fake = sample()
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const review = fake.get('KAN-4')
    if (review) review.description = 'Follows up on KAN-60.'
    // No events: the answer of the write alone must keep the count (an event can come before or after it).
    const started = await start({ fake, live: false })
    expect(countOf(started.host, 'done')).toBe('61')
    return started
  }

  /** KAN-60 as a page on top, opened from the link in KAN-4's description. */
  async function openUnread(host: Awaited<ReturnType<typeof start>>['host']) {
    await openCard(host, 'in_review', 't4')
    await tapLink(host, '#kanban-ticket/KAN-60')
    await host.settle()
    expect(host.deck.at(-1)).toMatchObject({ name: 'ticket', params: { key: 'KAN-60' } })
  }

  it('a ticket created in it counts', async () => {
    const { host } = await partialDone()
    await goTo(host, 'done')
    await host.press('new-ticket')
    await host.type(onTop(host, 'new-title'), 'Already done')
    await host.press(onTop(host, 'create'))
    await host.settle()
    expect(countOf(host, 'done')).toBe('62')
  })

  it('a ticket moved out of its unread part counts in both lanes, from its own screen', async () => {
    const { host, answers } = await partialDone()
    await openUnread(host)
    answers.menus.push('To do')
    await host.select(onTop(host, 'state'), 'status')
    await host.settle()
    expect([
      countOf(host, 'todo'),
      countOf(host, 'in_progress'),
      countOf(host, 'in_review'),
      countOf(host, 'done'),
    ]).toEqual(['2', '1', '1', '60'])
    expect(keysOf(host, 'todo')).toEqual(['KAN-2', 'KAN-60'])
  })

  it('a ticket deleted and restored from its screen counts out and back in', async () => {
    const { host, answers } = await partialDone()
    await openUnread(host)
    answers.menus.push('Delete ticket')
    answers.confirms.push(true)
    await host.press(onTop(host, 'ticket-menu'))
    await host.settle()
    expect(countOf(host, 'done')).toBe('60')
    answers.confirms.push(true)
    await host.press(onTop(host, 'restore'))
    await host.settle()
    expect(countOf(host, 'done')).toBe('61')
  })
})

describe('counts and order that the review caught drifting', () => {
  /** Backlog has 4 cards, Done 61 with 50 read. */
  function board() {
    const fake = sample()
    for (let i = 0; i < 3; i++) fake.add({ title: `Back ${i}`, status: 'backlog' })
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    return fake
  }
  const worker = (fake: ReturnType<typeof sample>, status: string) => String(fake.column(status).length)

  it('Move to… the end of a partial lane counts the card once (answer and event)', async () => {
    const fake = board()
    const { host, answers } = await start({ fake })
    answers.menus.push('Move to…', 'Done')
    await host.itemLongPress('lane:backlog', 't5')
    await host.settle()
    expect(countOf(host, 'done')).toBe(worker(fake, 'done'))
    expect(countOf(host, 'backlog')).toBe(worker(fake, 'backlog'))
  })

  it('the sentence of an open ticket counts it once too', async () => {
    const fake = board()
    const { host, answers } = await start({ fake })
    await openCard(host, 'backlog', 't5')
    answers.menus.push('Done')
    await host.select('state', 'status')
    await host.settle()
    expect(countOf(host, 'done')).toBe(worker(fake, 'done'))
    expect(countOf(host, 'backlog')).toBe(worker(fake, 'backlog'))
  })

  it('a lane compacted by the move of a card it never drew keeps the worker’s order', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 62; i++) fake.add({ title: `T${i + 1}`, status: 'todo' })
    // Deletes leave gaps in the numbers; only a move renumbers.
    fake.answer('kanban::ticket::delete', { id: 't1' })
    fake.answer('kanban::ticket::delete', { id: 't2' })
    const { host } = await start({ fake })
    expect(cards(host, 'todo')).toHaveLength(50)
    await fake.elsewhere('ticket::move', { id: 'KAN-57', status: 'backlog' })
    await fake.elsewhere('ticket::update', { id: 'KAN-53', title: 'renamed' })
    const keys = keysOf(host, 'todo')
    expect(keys).toEqual(
      fake
        .column('todo')
        .slice(0, keys.length)
        .map((t) => t.key),
    )
  })

  it('a write that lands while a read is out is not lost, whatever the clock says', async () => {
    const { host, fake } = await start()
    fake.hold('board::get')
    await host.emit('lane:todo', 'refresh')
    await host.settle()
    // The read's snapshot is taken before the write; the worker answers it after.
    const snapshot = fake.answer('kanban::board::get', { limit: 50 }) as Record<string, any>
    await fake.elsewhere('ticket::update', { id: 'KAN-2', title: 'Renamed while reading' })
    snapshot.updated_at = new Date(Date.parse(fake.get('KAN-2')?.updated_at ?? '') + 5).toISOString()
    fake.release('board::get', snapshot)
    await host.settle()
    expect(cards(host, 'todo')[0]).toMatchObject({ title: 'Renamed while reading' })
  })

  it('a whole board comes in parts of one moment: again when it changed between two, then all at once', async () => {
    const all = { priorities: ['medium'] }
    const open = async (writes: number) => {
      const fake = new FakeKanban()
      for (let i = 0; i < 1300; i++) fake.add({ title: `Todo ${i}`, status: 'todo' })
      for (let i = 0; i < 400; i++) fake.add({ title: `Done ${i}`, status: 'done' })
      const read = (p: Record<string, unknown>) => {
        delete fake.overrides['board::get']
        // Moved up between two parts: the second one, by itself, would have one ticket twice and another not at all.
        if (p.offset === 100 && writes-- > 0)
          fake.answer('kanban::ticket::move', { id: `t${1200 + writes}`, status: 'todo', index: 0 })
        const answer = fake.answer('kanban::board::get', p)
        fake.overrides['board::get'] = read
        return answer
      }
      fake.overrides['board::get'] = read
      const { host } = await start({ fake, storage: { filters: all } })
      await host.tick(100)
      expect(keysOf(host, 'todo')).toEqual(fake.column('todo').map((t) => t.key))
      expect(keysOf(host, 'done')).toEqual(fake.column('done').map((t) => t.key))
      const asked = boardReads(host)
      host.dispose()
      return asked
    }
    const [first, second, third] = [
      { limit: 100 },
      { statuses: ['todo', 'done'], offset: 100, limit: 500 },
      { statuses: ['todo'], offset: 600, limit: 1000 },
    ]
    expect(await open(0)).toEqual([first, second, third])
    expect(await open(1)).toEqual([first, second, first, second, third])
    expect(await open(2)).toEqual([first, second, first, second, {}])
  })

  it('says whose days the milestones are in, or takes UTC’s where the worker doesn’t know them', async () => {
    const env = { timeZone: 'Pacific/Auckland' }
    const zones = (host: Started['host']) => callsOf(host, 'board::get').map((p) => p.zone)
    const { host } = await start({ env })
    expect(zones(host)).toEqual(['Pacific/Auckland'])
    host.dispose()
    // Both of them go at once, and both are told no.
    const fake = programme()
    for (const fn of ['board::get', 'overview::get']) {
      const refuse = (p: Payload): unknown => {
        if (p.zone) throw new HostError('invocation_failed', `zone must be the name of a timezone: ${p.zone}`)
        delete fake.overrides[fn]
        const read = fake.answer(`kanban::${fn}`, p)
        fake.overrides[fn] = refuse
        return read
      }
      fake.overrides[fn] = refuse
    }
    const old = await start({ fake, env, storage: { view: 'pulse' } })
    expect(old.host.findAll('ring-webhooks')).toHaveLength(1)
    expect(zones(old.host)).toEqual(['Pacific/Auckland', undefined])
    // The same days on the widget's axis.
    await old.host.mountWidget('lands', { project: 'webhooks' }, { size: 'XL', w: 832, h: 278 })
    await old.host.settle()
    expect(old.host.prop('time', 'zone')).toBe('Etc/UTC')
  })

  it('a page that comes back after the lane changed is read again, so no card goes missing', async () => {
    const fake = sample()
    for (let i = 0; i < 120; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const { host } = await start({ fake })
    fake.hold('ticket::list')
    await host.press('more:done')
    await host.settle()
    await fake.elsewhere('ticket::move', { id: 'KAN-10', status: 'todo', index: 0 })
    fake.release('ticket::list')
    await host.settle()
    const keys = keysOf(host, 'done')
    expect(keys).toEqual(
      fake
        .column('done')
        .slice(0, keys.length)
        .map((t) => t.key),
    )
    expect(countOf(host, 'done')).toBe(String(fake.column('done').length))
  })

  it('a quiet read keeps a lane the person paged to its end', async () => {
    const fake = sample()
    for (let i = 0; i < 120; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const { host } = await start({ fake })
    await host.emit('lane:done', 'endReached')
    await host.tick(5)
    expect(cards(host, 'done')).toHaveLength(121)
    await host.emit('lane:todo', 'refresh')
    await host.settle()
    expect(boardReads(host).at(-1)).toEqual({ limit: 150 })
    expect(cards(host, 'done')).toHaveLength(121)
  })
})

describe('events that come in the other order', () => {
  // The worker tells of a write after letting the next one in.
  it('the subtask that was done stays done, on its parent’s page and in what is tied to it', async () => {
    const { host, fake } = await start()
    await openCard(host, 'in_review', 't4')
    expect(itemOf(host, '@l:t1')).toMatchObject({ rowKey: 'KAN-1', stage: 'In progress' })
    const back1 = fake.later(() => fake.answer('kanban::ticket::move', { id: 'KAN-1', status: 'todo' }))
    const done1 = fake.later(() => fake.answer('kanban::ticket::move', { id: 'KAN-1', status: 'done' }))
    await done1()
    await back1()
    expect(itemOf(host, '@l:t1')).toMatchObject({ stage: 'Done' })
    await host.back()
    await host.tick(500)

    await openCard(host, 'done', 't1')
    expect(itemOf(host, '@sub')).toMatchObject({ count: '1 of 2' })
    const started = fake.later(() => fake.answer('kanban::ticket::move', { id: 'KAN-2', status: 'in_progress' }))
    const done = fake.later(() => fake.answer('kanban::ticket::move', { id: 'KAN-2', status: 'done' }))
    await done()
    await started()
    expect(itemOf(host, '@sub')).toMatchObject({ count: '2 of 2' })
    expect(itemOf(host, '@s:t2')).toMatchObject({ rowNote: 'Done' })
  })

  it('a question that is known stays, and one that an old event brings is still heard', async () => {
    const { host, fake } = await start()
    const renamed = fake.later(() =>
      fake.answer('kanban::ticket::update', { id: 'KAN-1', title: 'Search v2, renamed' }),
    )
    fake.ask('KAN-1', { header: 'Overlap', question: 'How long?', options: ['7 days', '30 days'] })
    await fake.told()
    const before = cards(host, 'in_progress')[0]
    expect(before).toMatchObject({ kind: 1, line: 'How long?' })
    await renamed()
    expect(cards(host, 'in_progress')[0]).toEqual(before)
    // The ticket's next write is heard before the question it follows.
    const asking = fake.later(() => fake.ask('KAN-2', { header: 'Go', question: 'Go on?', options: ['Yes', 'No'] }))
    const next = fake.later(() => fake.answer('kanban::ticket::update', { id: 'KAN-2', title: 'Renamed' }))
    await next()
    await asking()
    expect(cards(host, 'todo')[0]).toMatchObject({ title: 'Renamed', line: 'Go on?' })
    expect(callsOf(host, 'question::list')).toHaveLength(1)
  })

  it('what a subtask did while the ticket, or its parent, was being read isn’t lost', async () => {
    const fake = sample()
    // Past the first rows of a column: the parent is read to know how far it is.
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const { host } = await start({ fake })
    fake.hold('ticket::get')
    const copy = (id: string) => JSON.parse(JSON.stringify(fake.answer('kanban::ticket::get', { id })))
    await openCard(host, 'todo', 't2')
    fake.waiting('ticket::get')[0].resolve(copy('t2'))
    await host.settle()
    const parent = fake.waiting('ticket::get')[1]
    expect(parent.payload).toEqual({ id: 't1' })
    const before = copy('t1')
    await fake.elsewhere('ticket::create', { title: 'One more', status: 'done', parent: 't1' })
    parent.resolve(before)
    await host.settle()
    expect(host.findAll({ type: 'Text', text: '2 of 3' })).toHaveLength(1)
    await host.back()
    await host.tick(500)

    await openCard(host, 'in_progress', 't1')
    const own = fake.waiting('ticket::get')[2]
    const old = copy('t1')
    await fake.elsewhere('ticket::move', { id: 'KAN-2', status: 'done' })
    own.resolve(old)
    await host.settle()
    expect(itemOf(host, '@sub')).toMatchObject({ count: '3 of 3' })
  })
})

describe('the open ticket follows kanban::on-change', () => {
  it('takes what each event carries: nothing is read again', async () => {
    const { host, fake } = await start()
    await openCard(host, 'in_review', 't4')
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
    await fake.elsewhere('comment::create', { ticket_id: 'KAN-4', body: 'Agent says hi', author: 'tech-lead' })
    await fake.elsewhere('ticket::update', { id: 'KAN-4', priority: 'high', description: 'Said again.' })
    await fake.elsewhere('ticket::update', { id: 'KAN-4', labels: ['x'] })
    expect(talkOf(host).find((i) => i.text === 'Agent says hi')).toMatchObject({ kind: 1, who: 'Tech Lead', hue: 2 })
    expect(sentenceOf(host, 'state')).toBe('In review with Backend Engineer, high priority.')
    expect(host.findAll({ type: 'Chip', text: 'x' })).toHaveLength(1)
    expect(itemOf(host, '@d0')).toMatchObject({ text: 'Said again.' })
    // The two changes are one line after the comment, named by its first one.
    expect(talkOf(host).at(-1)).toMatchObject({ isRun: true })
    expect(talkOf(host).at(-1)?.text).toBe('2 changes. Backend Engineer added the label x')
    await host.tick(1000)
    await host.settle()
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
  })

  it('an event that never came is seen by its number: the ticket is read once, and has it all', async () => {
    const { host, fake } = await start()
    await openCard(host, 'in_review', 't4')
    fake.host = null
    fake.answer('kanban::comment::create', { ticket_id: 't4', body: 'Lost on the way', author: 'tech-lead' })
    fake.host = host
    await fake.elsewhere('ticket::update', { id: 'KAN-4', priority: 'high' })
    await fake.elsewhere('ticket::update', { id: 'KAN-4', priority: 'low' })
    // What the event says is on screen at once; the rest comes with one read for the burst.
    expect(sentenceOf(host, 'state')).toContain('low priority')
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
    await host.tick(300)
    await host.settle()
    expect(callsOf(host, 'ticket::get')).toHaveLength(2)
    expect(talkOf(host).some((i) => i.text === 'Lost on the way')).toBe(true)
  })

  it('an event heard twice, or late, changes nothing', async () => {
    const { host, fake } = await start({ live: false })
    await openCard(host, 'in_review', 't4')
    const t = fake.get('KAN-4')
    if (!t) throw new Error('no KAN-4')
    fake.answer('kanban::comment::create', { ticket_id: 't4', body: 'Once', author: 'tech-lead' })
    const event = {
      event: 'comment.created',
      ticket: fake.summary(t),
      comment: t.comments[t.comments.length - 1],
      activity: t.activity[t.activity.length - 1],
      at: t.updated_at,
    }
    await host.emitObserved('kanban::on-change', event as never)
    await host.emitObserved('kanban::on-change', event as never)
    await host.settle()
    expect(talkOf(host).filter((i) => i.text === 'Once')).toHaveLength(1)
    await host.tick(1000)
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
  })

  it('a subtask that changes updates its parent’s list and progress', async () => {
    const { host, fake } = await start()
    await openCard(host, 'in_progress', 't1')
    expect(itemOf(host, '@sub')).toMatchObject({ count: '1 of 2' })
    await fake.elsewhere('ticket::move', { id: 'KAN-2', status: 'done' })
    expect(itemOf(host, '@sub')).toMatchObject({ count: '2 of 2' })
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
  })

  it('reads itself again when the engine comes back (what the bus said meanwhile is lost)', async () => {
    const { host, fake } = await start()
    await openCard(host, 'in_review', 't4')
    await host.env({ online: false })
    fake.host = null
    fake.answer('kanban::comment::create', { ticket_id: 't4', body: 'Said while you were away', author: 'tech-lead' })
    fake.host = host
    const reads = callsOf(host, 'ticket::get').length
    await host.env({ online: true })
    await host.settle()
    expect(callsOf(host, 'ticket::get').length).toBe(reads + 1)
    expect(talkOf(host).some((i) => i.text === 'Said while you were away')).toBe(true)
  })

  it('an unrelated event reads nothing', async () => {
    const { host, fake } = await start()
    await openCard(host, 'in_review', 't4')
    await fake.elsewhere('ticket::update', { id: 'KAN-5', title: 'Other' })
    await host.tick(1000)
    await host.settle()
    expect(callsOf(host, 'ticket::get')).toHaveLength(1)
  })
})
