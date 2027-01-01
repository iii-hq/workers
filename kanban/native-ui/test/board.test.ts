/** The board: the header, the lanes, the cards, paging, the lane on screen, refresh, the empty and error states. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  boardReads,
  callsOf,
  cards,
  countOf,
  FakeKanban,
  fromMenu,
  goTo,
  HOUR,
  HUE,
  keysOf,
  laneOrder,
  onTop,
  openCard,
  sample,
  shown,
  start,
  T,
  TONE,
  topCard,
} from './fake'

const wide = { windowClass: 'wide', width: 1320 } as const

describe('the header', () => {
  it('names the project, whose menu keeps one of them on every view and on this device', async () => {
    const fake = sample()
    fake.projects.push({ id: 'p3', name: 'Docs site', color: 'amber', lead: null, archived_at: null })
    fake.add({ title: 'A page per worker', status: 'todo', project_id: 'p3' })
    const { host, answers } = await start({ fake })
    expect(host.prop('project', 'text')).toBe('All projects')
    answers.menus.push('Webhooks v2')
    await host.press('project')
    await host.settle()
    // The projects with something open, the one on screen checked; an archived one isn't offered. The others aren't
    // `checked: false`: a phone writes that as "Off".
    expect((host.menus.at(-1) as Record<string, unknown>).actions).toEqual([
      { label: 'All projects', icon: 'layers', checked: true },
      { label: 'Webhooks v2', icon: 'folder', hint: '1 open' },
      { label: 'Docs site', icon: 'folder', hint: '1 open' },
    ])
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect([countOf(host, 'in_progress'), countOf(host, 'todo'), countOf(host, 'done')]).toEqual(['1', '0', '0'])
    // One project on screen: its cards don't say whose they are. It isn't a filter to clear.
    expect(cards(host, 'in_progress')[0]).toMatchObject({ hasProject: false })
    expect(host.findAll('narrowed')).toHaveLength(0)
    await host.tick(500)
    expect(host.storage.get('filters')).toMatchObject({ projects: ['p1'] })
    const again = await start({ fake, storage: { filters: { projects: ['p3'] } } })
    expect(again.host.prop('project', 'text')).toBe('Docs site')
    expect(keysOf(again.host, 'todo')).toEqual(['KAN-6'])
  })

  it('the name and the views have the width the buttons leave, and the arrows stay right after a short name', async () => {
    const long = sample()
    const name = 'A project whose name says far more than a header has room for'
    long.projects.push({ id: 'p3', name, color: 'amber', lead: null, archived_at: null })
    long.add({ title: 'A page per worker', status: 'todo', project_id: 'p3' })
    // [the header's width, the name's, whether the name gives way, whether the views are in it]
    const shape = async (width: number, windowClass: 'compact' | 'wide', fake: FakeKanban, project?: string) => {
      const filters = { projects: project ? [project] : [] }
      const { host } = await start({ fake, storage: { filters }, env: { windowClass, width } })
      const inIt = !!host.findAll('views-wide').length
      expect(host.findAll('views')).toHaveLength(inIt ? 0 : 1)
      return [host.prop('header', 'width'), host.prop('project-row', 'width'), host.prop('project', 'weight'), inIt]
    }
    for (const width of [360, 402, 440]) {
      expect(await shape(width, 'compact', sample())).toEqual([width - 190, undefined, undefined, false])
      expect(await shape(width, 'compact', long, 'p3')).toEqual([width - 190, width - 190, 1, false])
    }
    // Wide, the four views come after the name where both fit, and stand under the bar until then: on the narrowest page
    // (a window of 720 less the app's own rail), on an iPad held upright.
    for (const [width, name, inIt] of [
      [636, 360, false],
      [675, 360, false],
      [812, 360, false],
      [813, 200, true],
      [948, 335, true],
      [1320, 360, true],
    ] as const) {
      const most = name + (inIt ? 354 : 0)
      expect(await shape(width, 'wide', sample()), `${width}`).toEqual([most, undefined, undefined, inIt])
      expect(await shape(width, 'wide', long, 'p3'), `${width}`).toEqual([most, name, 1, inIt])
    }
  })

  // The desktop app draws a bar's own child at the top of it when that child has a width, and in the middle when not.
  it('nothing that stands in a header itself has a width, only what is inside it', async () => {
    const { host } = await start({ env: { windowClass: 'wide', width: 1320 } })
    const leading = () => host.tree()?.slots?.leading?.map((n) => n.props?.width)
    expect(leading()).toEqual([undefined])
    await openCard(host, 'in_progress', 't1')
    expect(leading()).toEqual([undefined])
  })

  it('a project in amber or green is drawn grey, so amber only says what waits', async () => {
    const fake = sample()
    fake.projects.push({ id: 'p3', name: 'Docs site', color: 'amber', lead: null, archived_at: null })
    fake.add({ title: 'A page per worker', status: 'in_progress', project_id: 'p3' })
    const { host } = await start({ fake })
    const [blue, amber] = cards(host, 'in_progress')
    expect(blue).toMatchObject({ project: 'Webhooks v2', square: [{ state: 'done', hue: 'blue' }] })
    expect(amber).toMatchObject({ project: 'Docs site', square: [{ state: 'past' }] })
    expect(JSON.stringify(amber)).not.toContain('amber')
  })

  it('more projects than the menu holds: a page finds the others', async () => {
    const fake = sample()
    for (let i = 0; i < 14; i++)
      fake.projects.push({ id: `x${i}`, name: `Project ${i}`, color: null, lead: null, archived_at: null })
    const { host, answers } = await start({ fake })
    answers.menus.push('More projects…')
    await host.press('project-menu')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'pick', params: { kind: 'project' } })
    await host.itemPress(onTop(host, 'pick-list'), 'x13')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Project 13')
    expect(host.find('nothing').props).toMatchObject({ title: 'Nothing in Project 13 yet' })
  })

  it('an archived project on screen takes no other project’s place in the menu without saying so', async () => {
    const fake = sample()
    fake.projects.length = 0
    for (let i = 0; i < 11; i++)
      fake.projects.push({ id: `x${i}`, name: `Project ${i}`, color: null, lead: null, archived_at: i ? null : T() })
    const { host } = await start({ fake, storage: { filters: { projects: ['x0'] } } })
    expect(host.prop('project', 'text')).toBe('Project 0')
    await host.press('project-menu')
    await host.settle()
    const labels = (host.menus.at(-1) as unknown as { actions: { label: string }[] }).actions.map((a) => a.label)
    // Ten others, of which the menu holds nine.
    expect(labels).toHaveLength(12)
    expect(labels.at(-1)).toBe('More projects…')
  })

  it('the view is kept, and the rest is behind the menu', async () => {
    const started = await start()
    const { host, answers } = started
    await host.select('views', 3)
    expect(host.findAll('lanes')).toHaveLength(0)
    expect(host.findAll('list')).toHaveLength(1)
    expect(host.storage.get('view')).toBe('list')
    const again = await start({ storage: { view: 'list' } })
    expect(again.host.findAll('list')).toHaveLength(1)
    answers.menus.length = 0
    await host.press('board-menu')
    expect((host.menus.at(-1) as unknown as { actions: { label: string }[] }).actions.map((a) => a.label)).toEqual([
      'New ticket',
      'Filters',
      'Inbox',
      'Releases',
      'Projects',
      'Team',
      'Refresh',
    ])
  })

  it('the search keeps the cards that say it, and Enter opens the ticket of a number', async () => {
    const { host } = await start()
    expect(host.findAll('search')).toHaveLength(0)
    await host.press('search-toggle')
    await host.type('search', 'index')
    await host.tick(300)
    expect([keysOf(host, 'in_review'), keysOf(host, 'done'), keysOf(host, 'todo')]).toEqual([['KAN-4'], ['KAN-3'], []])
    expect(host.findAll('narrowed')).toHaveLength(1)
    await host.type('search', '#2')
    await host.submit('search')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-2' } })
    // The number named a ticket: it doesn't narrow the board behind it.
    await host.back()
    await host.tick(500)
    expect(host.prop('search', 'value')).toBe('')
    expect(host.findAll('narrowed')).toHaveLength(0)
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
  })

  it('Enter on a number asks the worker for a ticket the board doesn’t hold, and says when there is none', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 70; i++) fake.add({ title: `Ticket ${i + 1}`, status: 'todo' })
    fake.add({ title: 'Gone', status: 'todo', deleted_at: T() })
    const { host } = await start({ fake })
    await host.press('search-toggle')
    const enter = async (text: string) => {
      await host.type('search', text)
      await host.submit('search')
      await host.settle()
    }
    // Past the first page of its column, and one that was deleted: its page says so.
    for (const [typed, key] of [
      ['kan-65', 'KAN-65'],
      ['71', 'KAN-71'],
    ]) {
      await enter(typed)
      expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key } })
      await host.back()
      await host.tick(500)
      expect(host.findAll('narrowed')).toHaveLength(0)
    }
    await enter('#999')
    expect(host.toasts.at(-1)?.text).toBe('There is no ticket KAN-999')
    expect(topCard(host)?.name).not.toBe('ticket')
    // Words are only a search.
    const asked = callsOf(host, 'ticket::lookup').length
    await enter('ticket 12')
    expect(callsOf(host, 'ticket::lookup')).toHaveLength(asked)
  })

  it('Clear takes what was typed and not looked for yet', async () => {
    // With a word looked for already, and with another filter alone.
    for (const q of ['index', '']) {
      const { host } = await start({ storage: { filters: { q, priorities: ['urgent'] } } })
      if (!host.findAll('search').length) await host.press('search-toggle')
      expect(host.prop('search', 'value')).toBe(q)
      await host.type('search', 'search')
      await host.press('clear-narrowed')
      expect(host.prop('search', 'value')).toBe('')
      await host.tick(400)
      expect(host.findAll('narrowed')).toHaveLength(0)
      expect(keysOf(host, 'backlog')).toEqual(['KAN-5'])
    }
  })

  it('words after a number: what the number finds is no longer wanted', async () => {
    const fake = sample()
    fake.add({ title: 'Gone', status: 'todo', deleted_at: T() })
    fake.hold('ticket::lookup')
    const { host } = await start({ fake })
    await host.press('search-toggle')
    await host.type('search', '6')
    await host.submit('search')
    await host.type('search', 'index')
    await host.submit('search')
    const [held] = fake.waiting('ticket::lookup')
    held.resolve(fake.answer('kanban::ticket::lookup', held.payload))
    await host.settle()
    expect(topCard(host)?.name).not.toBe('ticket')
    expect(host.prop('search', 'value')).toBe('index')
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
  })

  it('only the last Enter opens a ticket: what an earlier one finds is dropped', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'Here', status: 'todo' })
    // Deleted tickets: the board never holds them.
    for (let i = 0; i < 3; i++) fake.add({ title: 'Gone', status: 'todo', deleted_at: T() })
    fake.hold('ticket::lookup')
    const { host } = await start({ fake })
    await host.press('search-toggle')
    for (const n of ['2', '3', '999']) {
      await host.type('search', n)
      await host.submit('search')
    }
    const [first, second, none] = fake.waiting('ticket::lookup')
    const found = (held: typeof first) => fake.answer('kanban::ticket::lookup', held.payload)
    first.resolve(found(first))
    second.reject(new HostError('invocation_failed', 'the board is locked'))
    await host.settle()
    expect(topCard(host)?.name).not.toBe('ticket')
    expect(host.toasts).toEqual([])
    none.resolve(found(none))
    await host.settle()
    expect(host.toasts.map((t) => t.text)).toEqual(['There is no ticket KAN-999'])
    // A ticket opened by a touch meanwhile is what the person wants.
    await host.type('search', '4')
    await host.submit('search')
    const late = fake.waiting('ticket::lookup')[3]
    await host.type('search', '')
    await host.tick(300)
    await openCard(host, 'todo', 't1')
    late.resolve(found(late))
    await host.settle()
    expect(host.deck.filter((c) => c.name === 'ticket')).toHaveLength(1)
    expect(topCard(host)).toMatchObject({ params: { key: 'KAN-1' } })
  })

  it('wide: the ways to look stand after the project, before what is done with them', async () => {
    const { host } = await start({ env: { windowClass: 'wide', width: 1320 } })
    const slots = host.find('board').slots ?? {}
    const slotOf = (tag: string) =>
      Object.keys(slots).find((name) =>
        slots[name].some((n) => n.props?.testTag === tag || host.findAll(tag, { within: n.id }).length),
      )
    expect(['views-wide', 'search', 'new-ticket-wide'].map(slotOf)).toEqual(['leading', 'actions', 'actions'])
  })
})

describe('the board', () => {
  it('observes kanban::on-change, then reads the board with a first page per column', async () => {
    const { host } = await start()
    const subs = [...host.subscriptions.values()]
    // The worker tells of plans, projects and who works only to who names them (events.rs `selects_event`).
    const events = [
      ...['ticket.created', 'ticket.updated', 'ticket.moved', 'ticket.deleted', 'ticket.restored', 'ticket.progress'],
      ...['comment.created', 'config.updated', 'plan.updated', 'working.updated'],
    ]
    expect(subs).toEqual([
      { fn: 'kanban::on-change', args: { ticket: 'summary', events }, filters: {} },
      { fn: 'kanban::on-notice', args: {}, filters: {} },
    ])
    expect(boardReads(host)).toEqual([{ limit: 50 }])
    expect(callsOf(host, 'question::list')).toEqual([{ state: 'open', limit: 200 }])
    // A phone: a lane per page, the work first, the backlog and what was canceled last.
    expect(host.lanes('lanes').titles).toEqual(['To do', 'In progress', 'In review', 'Done', 'Backlog', 'Canceled'])
    expect(host.lanes('lanes').counts).toEqual(['1', '1', '1', '1', '1', '0'])
    expect(host.find('lane:todo').props).toMatchObject({ dragGroup: 'board' })
  })

  it('on a wide screen the backlog stands aside until it is asked for, and that is kept', async () => {
    const { host } = await start({ env: wide })
    // Folded in its place, with its count. An empty one says nothing: no Canceled.
    expect(laneOrder(host)).toEqual(['backlog', 'todo', 'in_progress', 'in_review', 'done'])
    expect(host.prop('lanes', 'folded')).toEqual([true, false, false, false, false])
    expect(countOf(host, 'backlog')).toBe('1')
    await host.select('lanes', 0)
    expect(host.prop('lanes', 'folded')).toEqual([false, false, false, false, false])
    expect(keysOf(host, 'backlog')).toEqual(['KAN-5'])
    expect(host.storage.get('unfolded')).toEqual(['backlog'])
    await host.press('fold:backlog')
    expect(host.prop('lanes', 'folded')).toEqual([true, false, false, false, false])
    expect(host.storage.get('unfolded')).toEqual([])
  })

  it('a window that narrows shows the lane the person chose; with none chosen, what waits, or the first one', async () => {
    const narrowed = async (host: Awaited<ReturnType<typeof start>>['host']) => {
      await host.env({ windowClass: 'compact', width: 640 })
      await host.settle()
      // At its default, the first, the host has no prop.
      return host.lanes('lanes').titles[(host.prop('lanes', 'selected') as number | undefined) ?? 0]
    }
    const { host } = await start({ env: wide })
    expect(await narrowed(host)).toBe('To do')
    // The backlog stands aside; whoever unfolds it wants to see it.
    await host.env(wide)
    await host.settle()
    await host.select('lanes', 0)
    expect(await narrowed(host)).toBe('Backlog')

    const fake = sample()
    fake.ask('KAN-2', { header: 'Keys', question: 'How long?', options: [{ label: '7 days' }, { label: '30 days' }] })
    const { host: asked } = await start({ env: wide, fake })
    expect(await narrowed(asked)).toBe('For you')
  })

  it('draws a card with its title, who, its key and what is above the rest, computed in the script', async () => {
    const { host } = await start()
    expect(cards(host, 'in_progress')[0]).toMatchObject({
      kind: 0,
      ticketKey: 'KAN-1',
      title: 'Search v2',
      hasLine: false,
      hasPriority: true,
      priority: 'High priority',
      priorityIcon: 'signal-high',
      subs: '1 of 2',
      hasSubs: true,
      somebody: true,
      whoName: 'Tech Lead',
      whoHue: HUE.purple,
      project: 'Webhooks v2',
    })
    // A subtask names its parent; an agent whose color is not a hue has one picked from the name.
    expect(cards(host, 'todo')[0]).toMatchObject({ line: 'Part of KAN-1', hasLine: true, hasPriority: false })
    expect(cards(host, 'todo')[0].whoHue).not.toBe(HUE.none)
    // What an agent put on it: the first mark, an icon the app doesn't know as a tag. Urgent has its own glyph.
    expect(cards(host, 'in_review')[0]).toMatchObject({
      line: 'Fri 17:00',
      lineIcon: 'calendar',
      priority: 'Urgent priority',
      priorityIcon: 'triangle-alert',
      priorityTone: TONE.danger,
    })
    expect(cards(host, 'backlog')[0]).toMatchObject({ hasPriority: false, nobody: true, somebody: false })
    // Done is quiet.
    expect(cards(host, 'done')[0].titleTone).toBe(TONE.muted)
  })

  it('pages a long column: the first rows, Load more and the end of the list read the rest', async () => {
    const fake = sample()
    for (let i = 0; i < 120; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    const { host } = await start({ fake })
    await host.tick(5)
    expect(countOf(host, 'done')).toBe('121')
    expect(cards(host, 'done')).toHaveLength(50)
    expect(host.find('more:done').props).toMatchObject({ text: 'Load more' })
    expect(host.findAll({ type: 'Text', text: 'Showing 50 of 121' })).toHaveLength(1)
    await host.emit('lane:done', 'endReached')
    await host.settle()
    await host.tick(5)
    expect(callsOf(host, 'ticket::list')).toEqual([{ status: 'done', offset: 50, limit: 100 }])
    expect(cards(host, 'done')).toHaveLength(121)
    // KAN-3 is the first done ticket; the page boundary falls between KAN-54 and KAN-55, nothing lost or repeated.
    expect(keysOf(host, 'done').slice(48, 52)).toEqual(['KAN-53', 'KAN-54', 'KAN-55', 'KAN-56'])
    expect(new Set(keysOf(host, 'done')).size).toBe(121)
    expect(host.findAll('more:done')).toHaveLength(0)
    // A whole column asks for nothing more.
    await host.emit('lane:done', 'endReached')
    await host.settle()
    expect(callsOf(host, 'ticket::list')).toHaveLength(1)
  })

  it('a failed page says why and keeps the rows', async () => {
    const fake = sample()
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    fake.overrides['ticket::list'] = () => {
      throw new Error('board file is locked')
    }
    const { host } = await start({ fake })
    await host.tick(5)
    await host.press('more:done')
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({ text: "Couldn't read more of Done: board file is locked", kind: 'error' })
    expect(cards(host, 'done')).toHaveLength(50)
    expect(host.prop('more:done', 'loading')).not.toBe(true)
  })

  it('keeps the lane the person picks, and opens the next session on it', async () => {
    const { host } = await start()
    await goTo(host, 'in_review')
    expect(host.lanes('lanes').selected).toBe(2)
    expect(host.storage.get('lane')).toBe('in_review')
    const again = await start({ storage: { lane: 'done' } })
    expect(again.host.lanes('lanes').selected).toBe(3)
  })

  it('pull to refresh reads the board again', async () => {
    const { host, fake } = await start()
    fake.add({ title: 'Made elsewhere', status: 'todo' })
    await host.emit('lane:todo', 'refresh')
    await host.settle()
    expect(keysOf(host, 'todo')).toEqual(['KAN-2', 'KAN-6'])
    expect(host.prop('lane:todo', 'refreshing')).not.toBe(true)
  })

  it('reads again when the app comes back on screen and when the engine comes back', async () => {
    const { host, fake } = await start()
    await host.env({ visible: false })
    expect(host.subscriptions.size).toBe(0)
    // The visit is stamped when the app leaves the screen.
    expect(typeof host.storage.get('visit:KAN')).toBe('string')
    fake.add({ title: 'While away', status: 'backlog' })
    await host.env({ visible: true })
    await host.settle()
    expect(host.subscriptions.size).toBe(2)
    expect(keysOf(host, 'backlog')).toEqual(['KAN-5', 'KAN-6'])
    const reads = callsOf(host, 'board::get').length
    await host.env({ online: false })
    await host.env({ online: true })
    await host.settle()
    expect(callsOf(host, 'board::get').length).toBe(reads + 1)
  })

  it('an empty lane offers a new ticket there', async () => {
    const { host } = await start()
    expect(host.findAll({ type: 'EmptyState', title: 'Nothing in Canceled' })).toHaveLength(1)
    // On a wide screen, between the others, it only says so.
    const big = await start({ env: wide, fake: sample() })
    await big.fake.elsewhere('ticket::delete', { id: 't2' })
    expect(big.host.findAll({ type: 'Text', text: 'Nothing here' }).length).toBeGreaterThan(0)
  })

  it('no ticket at all says how to start; a project with nothing says so; no columns too', async () => {
    const { host } = await start({ fake: new FakeKanban() })
    expect(host.find('nothing').props).toMatchObject({ title: 'No ticket yet' })
    expect(host.findAll('lanes')).toHaveLength(0)
    await host.press('first-ticket')
    expect(topCard(host)?.name).toBe('new')
    const none = await start({ storage: { filters: { projects: [''], q: '' } } })
    expect(none.host.prop('project', 'text')).toBe('No project')
    const fake = new FakeKanban()
    fake.columns = []
    const bare = await start({ fake })
    expect(bare.host.find('no-columns').props).toMatchObject({ title: 'No columns configured' })
  })

  it('a project that was deleted says so, and a touch shows the others', async () => {
    const { host } = await start({ fake: sample(), storage: { filters: { projects: ['deleted'] } } })
    expect(host.prop('project', 'text')).toBe('Project gone')
    expect(host.find('project-gone').props).toMatchObject({ title: 'This project is gone' })
    await host.press('all-projects')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('All projects')
    expect(host.findAll('lanes')).toHaveLength(1)
  })

  it('a phone whose first columns are empty because all is done says that', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'One', status: 'done' })
    const { host } = await start({ fake })
    const words = (title: string) => host.find({ type: 'EmptyState', title }).props?.description
    expect(words('Nothing in To do')).toBe('Every ticket here is done.')
    await fake.elsewhere('ticket::create', { title: 'Two', status: 'in_progress' })
    expect(words('Nothing in To do')).toBeUndefined()
  })

  it('a board that cannot be read says why, in words, with Retry', async () => {
    const fake = sample()
    let fail = true
    fake.overrides['board::get'] = (p) => {
      if (fail) throw new Error('{"message":"board.json: permission denied"}')
      delete fake.overrides['board::get']
      return fake.answer('kanban::board::get', p)
    }
    const { host } = await start({ fake })
    expect(host.find('board-error').props).toMatchObject({
      headline: "Couldn't read the board",
      detail: 'board.json: permission denied',
    })
    fail = false
    await host.press('board-retry')
    await host.settle()
    expect(shown(host, 'board-error')).toBe(false)
    expect(keysOf(host, 'todo')).toEqual(['KAN-2'])
  })

  it('a worker that is not running is named', async () => {
    const fake = sample()
    fake.overrides['board::get'] = () => {
      throw Object.assign(new Error('nope'), { code: 'function_not_found' })
    }
    const { host } = await start({ fake })
    expect(host.find('board-error').props?.detail).toBe("The kanban worker isn't running on the engine")
  })

  it('marks what changed since the last visit, but not this app’s own writes', async () => {
    const fake = sample()
    const old = fake.add({ title: 'Old news', status: 'todo', updated_at: T(-48 * HOUR) })
    const { host, answers } = await start({ fake, storage: { 'visit:KAN': T(-24 * HOUR) } })
    const row = (key: string) => cards(host, 'todo').find((c) => c.ticketKey === key)
    expect(row(old.key)).toMatchObject({ changed: false })
    expect(row('KAN-2')).toMatchObject({ changed: true })
    // A filled dot: an outlined circle would read as a box to tick.
    const marks = host.findAll({ a11yLabel: 'Changed since you were here' }, { templates: true })
    expect(marks.length).toBeGreaterThan(0)
    expect(new Set(marks.map((n) => n.type))).toEqual(new Set(['StatusDot']))
    // An edit made here is not news.
    answers.menus.push('Priority…', 'Low')
    await host.itemLongPress('lane:todo', old.id)
    await host.settle()
    expect(host.menus[0]).toMatchObject({ title: old.key })
    expect(row(old.key)).toMatchObject({ changed: false })
  })

  it('a title of 90 characters stays whole in its card, to be cut by the host at three lines', async () => {
    const title = 'Sign every webhook payload that leaves us so that a receiver can tell it is from us, always'
    const fake = new FakeKanban()
    fake.add({ title, status: 'todo' })
    const { host } = await start({ fake })
    expect(cards(host, 'todo')[0].title).toBe(title)
    const texts = host.findAll({ type: 'Text', maxLines: 3 }, { templates: true })
    expect(texts.map((n) => n.props?.text)).toContainEqual({ $item: 'title' })
  })

  it('Refresh reads the board and what waits again', async () => {
    const started = await start()
    const before = callsOf(started.host, 'question::list').length
    await fromMenu(started, 'Refresh')
    expect(callsOf(started.host, 'question::list')).toHaveLength(before + 1)
    expect(callsOf(started.host, 'board::get')).toHaveLength(2)
  })
})
