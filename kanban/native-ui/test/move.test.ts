/**
 * Moving cards (design §7): drag and drop across lanes and inside one, the
 * visible index mapped to the worker's under filters, the long press menu,
 * the optimistic splice with its revert, one card's writes in order.
 */
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  cards,
  countOf,
  FakeKanban,
  keysOf,
  onTop,
  type Started,
  sample,
  start,
  topCard,
  unanswered,
} from './fake'

/** Five cards in To do (KAN-1 … KAN-5), labelled so a filter can show only some, and two in Doing. */
function board(): FakeKanban {
  const f = new FakeKanban()
  for (const [title, labels] of [
    ['A', []],
    ['B', ['ui']],
    ['C', []],
    ['D', ['ui']],
    ['E', []],
  ] as const)
    f.add({ title, status: 'todo', labels: [...labels] })
  f.add({ title: 'X', status: 'in_progress', labels: ['ui'] })
  f.add({ title: 'Y', status: 'in_progress' })
  return f
}

describe('drag and drop', () => {
  it('drops a card into another lane at the place shown, at once, then on the worker', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.hold('ticket::move')
    await host.drop('lane:todo', 't6', 1, 'lane:in_progress')
    // On screen before the worker answers.
    expect(keysOf(host, 'todo')).toEqual(['KAN-1', 'KAN-6', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-7'])
    expect([countOf(host, 'todo'), countOf(host, 'in_progress')]).toEqual(['6', '1'])
    fake.release('ticket::move')
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 't6', status: 'todo', index: 1, actor: 'user' }])
    expect(fake.column('todo').map((t) => t.key)).toEqual(['KAN-1', 'KAN-6', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
    expect(keysOf(host, 'todo')).toEqual(['KAN-1', 'KAN-6', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
  })

  it('reorders inside a lane, and a drop where the card already is writes nothing', async () => {
    const { host } = await start({ fake: board(), live: false })
    await host.drop('lane:todo', 't5', 0)
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 't5', status: 'todo', index: 0, actor: 'user' }])
    expect(keysOf(host, 'todo')).toEqual(['KAN-5', 'KAN-1', 'KAN-2', 'KAN-3', 'KAN-4'])
    await host.drop('lane:todo', 't2', 2)
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toHaveLength(1)
  })

  it('with a filter on, maps the place among the visible cards to the place in the column', async () => {
    const { host } = await start({ fake: board(), live: false, storage: { filters: { labels: ['ui'] } } })
    expect(keysOf(host, 'todo')).toEqual(['KAN-2', 'KAN-4'])
    expect([countOf(host, 'todo'), countOf(host, 'in_progress')]).toEqual(['2', '1'])
    // X between B and D: before D in the column (index 3), not at 1.
    await host.drop('lane:todo', 't6', 1, 'lane:in_progress')
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 't6', status: 'todo', index: 3, actor: 'user' }])
    expect(keysOf(host, 'todo')).toEqual(['KAN-2', 'KAN-6', 'KAN-4'])
    // B after the last visible card: right after D in the column without B (A X C D E → index 4), not at the end.
    await host.drop('lane:todo', 't2', 2)
    await host.settle()
    expect(callsOf(host, 'ticket::move').at(-1)).toEqual({ id: 't2', status: 'todo', index: 4, actor: 'user' })
  })

  it('a failed move says why and puts the cards back where the worker has them', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.overrides['ticket::move'] = () => {
      throw new Error('cannot move a deleted ticket')
    }
    await host.drop('lane:in_progress', 't1', 0, 'lane:todo')
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({ text: "Couldn't move KAN-1: cannot move a deleted ticket", kind: 'error' })
    expect(callsOf(host, 'board::get')).toHaveLength(2)
    expect(keysOf(host, 'todo')).toEqual(['KAN-1', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-6', 'KAN-7'])
  })

  it('when the board cannot be read either, the lanes go back to how they were before the drop', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.overrides['ticket::move'] = () => {
      throw new Error('engine went away')
    }
    fake.overrides['board::get'] = () => {
      throw new Error('engine went away')
    }
    await host.drop('lane:in_progress', 't1', 0, 'lane:todo')
    await host.settle()
    expect(keysOf(host, 'todo')).toEqual(['KAN-1', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-6', 'KAN-7'])
    expect([countOf(host, 'todo'), countOf(host, 'in_progress')]).toEqual(['5', '2'])
  })

  it('a hung move clears at the timeout and the board is read again', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.hold('ticket::move')
    await host.drop('lane:in_progress', 't1', 0, 'lane:todo')
    await host.tick(30_000)
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({
      text: "KAN-1 is in To do now. The engine didn't answer in time",
      kind: 'error',
    })
    expect(keysOf(host, 'todo')).toEqual(['KAN-1', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
  })

  it('a move nobody answered for is looked at before it is called a failure', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.overrides['ticket::move'] = (p) => {
      delete fake.overrides['ticket::move']
      fake.answer('kanban::ticket::move', p)
      throw unanswered()
    }
    await host.drop('lane:in_progress', 't1', 0, 'lane:todo')
    await host.settle()
    expect(host.toasts).toEqual([])
    expect(keysOf(host, 'in_progress')).toContain('KAN-1')
    // And when the ticket can't be read either, nobody knows.
    fake.overrides['ticket::move'] = fake.overrides['ticket::get'] = () => {
      throw unanswered('connection_lost')
    }
    await host.drop('lane:in_progress', 't2', 0, 'lane:todo')
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe("It isn't known whether KAN-2 moved. The engine is not connected")
  })

  it('one in its own column went only if it is where it was put: a comment meanwhile says nothing of that', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.overrides['ticket::move'] = () => {
      fake.comment('KAN-5', 'Any news?', 'tech-lead')
      throw unanswered()
    }
    await host.drop('lane:todo', 't5', 0)
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe("KAN-5 is in To do now. The engine didn't answer in time")
    expect(keysOf(host, 'todo')).toEqual(['KAN-1', 'KAN-2', 'KAN-3', 'KAN-4', 'KAN-5'])
    fake.overrides['ticket::move'] = (p) => {
      delete fake.overrides['ticket::move']
      fake.answer('kanban::ticket::move', p)
      throw unanswered()
    }
    await host.drop('lane:todo', 't5', 0)
    await host.settle()
    expect(host.toasts).toHaveLength(1)
    expect(keysOf(host, 'todo')).toEqual(['KAN-5', 'KAN-1', 'KAN-2', 'KAN-3', 'KAN-4'])
  })

  it('dropped on a folded lane of more cards than are here, it goes after the last one the worker has', async () => {
    const fake = board()
    for (let i = 0; i < 80; i++) fake.add({ title: `Later ${i}`, status: 'backlog' })
    const { host } = await start({ fake, live: false, env: { windowClass: 'wide', width: 1320 } })
    await host.drop('lane:backlog', 't1', 0, 'lane:todo')
    await host.settle()
    expect(fake.column('backlog').at(-1)?.key).toBe('KAN-1')
    expect(countOf(host, 'backlog')).toBe('81')
  })

  it('two drops of one card go to the worker one after the other', async () => {
    const { host, fake } = await start({ fake: board(), live: false })
    fake.hold('ticket::move')
    await host.drop('lane:in_progress', 't1', 0, 'lane:todo')
    await host.drop('lane:done', 't1', 0, 'lane:in_progress')
    expect(fake.waiting('ticket::move')).toHaveLength(1)
    fake.release('ticket::move')
    await host.settle()
    expect(callsOf(host, 'ticket::move').map((p) => p.status)).toEqual(['in_progress', 'done'])
    expect(fake.get('KAN-1')?.status).toBe('done')
    expect(keysOf(host, 'done')).toEqual(['KAN-1'])
  })

  it('two people moving one card: it ends where the worker has it, once', async () => {
    const everywhere = (host: Started['host']) =>
      ['backlog', 'todo', 'in_progress', 'in_review', 'done'].filter((c) => keysOf(host, c).includes('KAN-2'))
    // Theirs lands while mine is on its way, and mine is the last one.
    const { host, fake } = await start()
    fake.hold('ticket::move')
    await host.drop('lane:in_progress', 't2', 0, 'lane:todo')
    await fake.elsewhere('ticket::move', { id: 'KAN-2', status: 'done' })
    expect(everywhere(host)).toHaveLength(1)
    fake.release('ticket::move')
    await host.settle()
    expect([everywhere(host), fake.get('KAN-2')?.status]).toEqual([['in_progress'], 'in_progress'])
    // Mine lands first, and theirs is heard before my answer comes back.
    const other = await start()
    other.fake.hold('ticket::move')
    await other.host.drop('lane:in_progress', 't2', 0, 'lane:todo')
    const answer = other.fake.answer('kanban::ticket::move', other.fake.waiting('ticket::move')[0].payload)
    await other.fake.elsewhere('ticket::move', { id: 'KAN-2', status: 'in_review' })
    other.fake.release('ticket::move', answer)
    await other.host.settle()
    expect([everywhere(other.host), other.fake.get('KAN-2')?.status]).toEqual([['in_review'], 'in_review'])
    expect(other.host.toasts.filter((t) => t.kind === 'error')).toEqual([])
  })

  it('offline, a drop changes nothing and says why', async () => {
    const { host } = await start({ fake: board(), live: false })
    await host.env({ online: false })
    await host.drop('lane:in_progress', 't1', 0, 'lane:todo')
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([])
    expect(host.toasts.at(-1)).toEqual({ text: 'The engine is not connected', kind: 'error' })
    expect(keysOf(host, 'todo')).toHaveLength(5)
  })
})

describe('the card menu', () => {
  it('Move to… sends the card to the end of the chosen column', async () => {
    const { host, answers } = await start({ fake: board(), live: false })
    answers.menus.push('Move to…', 'In progress')
    await host.itemLongPress('lane:todo', 't2')
    await host.settle()
    expect(host.menus[0]).toMatchObject({
      title: 'KAN-2',
      subtitle: 'B',
      actions: [
        { label: 'Open' },
        { label: 'Move to…' },
        { label: 'Assign…' },
        { label: 'Priority…' },
        { label: 'Copy key' },
        { label: 'Share' },
      ],
    })
    expect(host.menus[1]).toMatchObject({ title: 'Move KAN-2 to' })
    expect((host.menus[1] as { actions: { checked?: boolean }[] }).actions[1]).toMatchObject({ checked: true })
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: 't2', status: 'in_progress', actor: 'user' }])
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-6', 'KAN-7', 'KAN-2'])
  })

  it('Priority…, Copy key, Share and Open', async () => {
    const { host, answers } = await start({ fake: board(), live: false })
    answers.menus.push('Priority…', 'Urgent')
    await host.itemLongPress('lane:todo', 't3')
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([{ id: 't3', priority: 'urgent', actor: 'user' }])
    answers.menus.push('Copy key')
    await host.itemLongPress('lane:todo', 't3')
    await host.settle()
    expect(host.clipboard).toEqual(['KAN-3'])
    answers.menus.push('Share')
    await host.itemLongPress('lane:todo', 't3')
    await host.settle()
    expect(host.shared).toEqual([{ text: 'KAN-3: C', title: 'KAN-3' }])
    answers.menus.push('Open')
    await host.itemLongPress('lane:todo', 't3')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-3' } })
  })

  it('Assign… goes through the agent picker', async () => {
    const { host, answers } = await start({ fake: board(), live: false })
    answers.menus.push('Assign…')
    await host.itemLongPress('lane:todo', 't1')
    await host.settle()
    await host.itemPress(onTop(host, 'pick-list'), 'frontend-engineer')
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([{ id: 't1', assignee: 'frontend-engineer', actor: 'user' }])
    expect(host.toasts.at(-1)).toEqual({ text: 'KAN-1 with Frontend Engineer', kind: 'success' })
  })
})

describe('what the Haiku review caught', () => {
  it('a card dropped while a read that began earlier is out stays where it was dropped', async () => {
    const fake = sample()
    const { host } = await start({ fake })
    fake.hold('board::get')
    await host.emit('lane:todo', 'refresh')
    await host.settle()
    fake.hold('ticket::move')
    await host.drop('lane:in_progress', 't2', 0, 'lane:todo')
    expect(cards(host, 'in_progress').map((c) => c.key)).toEqual(['t2', 't1'])
    // The read answers now, from the worker as it was before the move: the move is drawn again over it.
    fake.release('board::get')
    await host.settle()
    expect(cards(host, 'in_progress').map((c) => c.key)).toEqual(['t2', 't1'])
    expect(cards(host, 'todo')).toEqual([])
    fake.release('ticket::move')
    await host.settle()
    expect(cards(host, 'in_progress').map((c) => c.key)).toEqual(['t2', 't1'])
  })

  it('a drop while a filtered lane is still being fed maps against every card it shows, not the fed ones', async () => {
    const fake = new FakeKanban()
    const x = fake.add({ title: 'X', status: 'todo', labels: ['even'] })
    for (let i = 0; i < 1000; i++) fake.add({ title: `D${i}`, status: 'done', labels: [i % 2 ? 'odd' : 'even'] })
    const { host } = await start({ fake, live: false, storage: { filters: { labels: ['even'] } } })
    while (!host.findAll('lane:done').length) await host.tick(1)
    // 500 cards pass the filter; the host holds the first 49 until the next step (1 ms).
    expect(cards(host, 'done')).toHaveLength(49)
    await host.drop('lane:done', x.id, 49, 'lane:todo')
    await host.settle()
    // Before the 50th even card, at column position 98 (not right after the 49th, at 97).
    expect(callsOf(host, 'ticket::move')).toEqual([{ id: x.id, status: 'done', index: 98, actor: 'user' }])
  })
})
