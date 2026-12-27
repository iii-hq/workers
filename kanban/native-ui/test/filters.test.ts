/** The filters (design §8.2, §8.5, §8.6): a whole read when they start, the facets, storage, and the releases and projects pages. */
import { describe, expect, it } from 'vitest'
import { callsOf, countOf, FakeKanban, fromMenu, keysOf, onTop, type Started, sample, start, topCard } from './fake'

const openFilters = (started: Pick<Started, 'host' | 'answers'>) => fromMenu(started, 'Filters')

describe('filters', () => {
  it('the person is neutral among the agents, as everywhere else', async () => {
    const fake = sample()
    fake.add({ title: 'Mine', status: 'todo', assignee: 'user' })
    const started = await start({ fake })
    await openFilters(started)
    const hue = (text: RegExp) =>
      started.host.findAll({ type: 'Chip' }).find((c) => text.test(String(c.props?.text)))?.props?.hue ?? 'none'
    expect(hue(/^You \d/)).toBe('none')
    expect(hue(/^Backend Engineer \d/)).not.toBe('none')
  })

  it('opening them reads the whole board, and the chips count what each option keeps', async () => {
    const fake = sample()
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done', assignee: 'tech-lead' })
    const { host, answers } = await start({ fake })
    await openFilters({ host, answers })
    expect(callsOf(host, 'board::get').at(-1)).toEqual({ limit: 100 })
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('65 of 65 tickets')
    const chip = (text: string) =>
      host.findAll({ type: 'Chip', text }, { within: host.roots.get(topCard(host)?.inst ?? -1) })
    expect(chip('Tech Lead 61')).toHaveLength(1)
    expect(chip('Nobody yet 61')).toHaveLength(0)
    expect(chip('Nobody yet 1')).toHaveLength(1)
    await host.press(chip('Backend Engineer 2')[0].id)
    await host.settle()
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('2 of 65 tickets')
    expect(host.prop(onTop(host, 'show-tickets'), 'text')).toBe('Show 2 tickets')
    await host.press(onTop(host, 'show-tickets'))
    await host.settle()
    expect(topCard(host)?.name).toBe('root')
    expect(['backlog', 'todo', 'in_progress', 'in_review', 'done'].map((c) => countOf(host, c))).toEqual([
      '0',
      '0',
      '0',
      '1',
      '1',
    ])
    // The board says it isn't showing everything.
    expect(host.prop('board-menu', 'active')).toBe(true)
    expect(host.findAll({ type: 'Text', text: 'Only tickets with Backend Engineer' })).toHaveLength(1)
    // The lanes that page no more (every card is here) show no Load more.
    expect(host.findAll('more:done')).toHaveLength(0)
  })

  it('Back right after typing keeps what was typed, with nothing left to run on a page that is gone', async () => {
    const { host, answers } = await start()
    await openFilters({ host, answers })
    await host.type(onTop(host, 'filter-text'), 'index')
    await host.back()
    await host.settle()
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
    expect(keysOf(host, 'todo')).toEqual([])
  })

  it('searches key or title as text (a regex is just text), kept on the device', async () => {
    const { host, answers } = await start()
    await openFilters({ host, answers })
    await host.type(onTop(host, 'filter-text'), '(a+)+$')
    await host.tick(300)
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('0 of 5 tickets')
    await host.type(onTop(host, 'filter-text'), 'index')
    await host.tick(300)
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('2 of 5 tickets')
    await host.tick(500)
    expect(host.storage.get('filters')).toMatchObject({ q: 'index' })
    await host.back()
    await host.settle()
    expect(keysOf(host, 'in_review')).toEqual(['KAN-4'])
    expect(keysOf(host, 'done')).toEqual(['KAN-3'])
    expect(keysOf(host, 'todo')).toEqual([])
    expect(host.findAll({ type: 'EmptyState', title: 'None like that in To do' })).toHaveLength(1)
    // The next session opens filtered, and reads the whole board for it.
    const again = await start({ storage: { filters: { q: 'index' } } })
    expect(callsOf(again.host, 'board::get')).toEqual([{ limit: 100 }])
    expect(keysOf(again.host, 'todo')).toEqual([])
  })

  it('Clear all and the board menu clear them', async () => {
    const { host, answers } = await start({ storage: { filters: { priorities: ['urgent'] } } })
    expect(keysOf(host, 'in_progress')).toEqual([])
    await fromMenu({ host, answers }, 'Clear filters')
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(host.prop('board-menu', 'active')).not.toBe(true)
  })

  it('clearing the filters keeps the project on screen', async () => {
    const { host } = await start({ storage: { filters: { projects: ['p1'], priorities: ['urgent'] } } })
    expect(host.find('no-match').props).toMatchObject({ title: 'No ticket is like that' })
    await host.press('clear')
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(countOf(host, 'todo')).toBe('0')
  })

  it('a whole read that fails says so on the filters page, and Retry reads again', async () => {
    const fake = sample()
    for (let i = 0; i < 60; i++) fake.add({ title: `Done ${i}`, status: 'done' })
    let fail = true
    const real = (p: Record<string, unknown>) => fake.answer('kanban::board::get', p)
    const { host, answers } = await start({ fake })
    fake.overrides['board::get'] = (p) => {
      if (fail && p.limit !== 50) throw new Error('board.json is being rewritten')
      delete fake.overrides['board::get']
      return real(p)
    }
    await openFilters({ host, answers })
    expect(host.find(onTop(host, 'filters-error')).props).toMatchObject({
      headline: "Couldn't read the whole board",
      detail: 'board.json is being rewritten',
    })
    fail = false
    await host.press(onTop(host, { type: 'Button', text: 'Retry' }))
    await host.settle()
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('65 of 65 tickets')
  })

  it('Clear all right after typing clears the text too (the pause does not bring it back)', async () => {
    const { host, answers } = await start()
    await openFilters({ host, answers })
    await host.press(onTop(host, { type: 'Chip', text: '7 days' }))
    await host.type(onTop(host, 'filter-text'), 'KAN-2')
    await host.press(onTop(host, 'clear-filters'))
    await host.tick(400)
    await host.settle()
    expect(host.prop('board-menu', 'active')).not.toBe(true)
    expect(host.prop(onTop(host, 'filter-text'), 'value')).toBe('')
  })

  it('after Clear all, the board pages again: a refresh reads the first page, not the whole board', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 60; i++) fake.add({ title: `B${i}`, status: 'backlog', labels: ['x'] })
    const { host, answers } = await start({ fake, storage: { filters: { labels: ['x'] } } })
    expect(callsOf(host, 'board::get')).toEqual([{ limit: 100 }])
    await openFilters({ host, answers })
    await host.press(onTop(host, 'clear-filters'))
    await host.back()
    await host.settle()
    const before = callsOf(host, 'board::get').length
    await host.emit('lane:backlog', 'refresh')
    await host.settle()
    expect(callsOf(host, 'board::get').slice(before)).toEqual([{ limit: 50 }])
  })

  it('filters too big to keep are kept shorter, and the person is told', async () => {
    const { host, answers } = await start()
    await openFilters({ host, answers })
    await host.type(onTop(host, 'filter-text'), 'x'.repeat(70_000))
    await host.tick(900)
    const kept = host.storage.get('filters') as { q: string }
    expect(kept.q).toHaveLength(200)
    expect(JSON.stringify(kept).length).toBeLessThan(64 * 1024)
    expect(host.toasts.at(-1)?.text).toBe(
      'These filters are too long to keep on this device; a shorter version is kept',
    )
  })

  it('labels: any or all of them', async () => {
    const { host, answers } = await start()
    await openFilters({ host, answers })
    const root = host.roots.get(topCard(host)?.inst ?? -1)
    const chip = (text: string) => host.findAll({ type: 'Chip', text }, { within: root })[0].id
    await host.press(chip('frontend 2'))
    await host.press(chip('search 1'))
    await host.settle()
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('2 of 5 tickets')
    await host.select(onTop(host, 'label-mode'), 1)
    expect(host.prop(onTop(host, 'filters-page'), 'subtitle')).toBe('1 of 5 tickets')
  })
})

describe('releases and projects', () => {
  it('lists them to read; a tap shows its tickets on the board', async () => {
    const { host, answers } = await start()
    await fromMenu({ host, answers }, 'Releases')
    expect(topCard(host)?.name).toBe('releases')
    const rows = host.items(onTop(host, 'plan-list')) as Record<string, unknown>[]
    expect(rows.map((r) => [r.title, r.subtitle, r.badge])).toEqual([
      ['Phase 2', 'Oct 30 · 0 of 1 done', 'Planned'],
      ['Released', '', ''],
      ['Phase 1', 'Sep 1 · No tickets', 'Released'],
    ])
    await host.itemPress(onTop(host, 'plan-list'), 'r1')
    await host.settle()
    expect(topCard(host)?.name).toBe('root')
    expect(host.toasts.at(-1)).toEqual({ text: 'Showing Phase 2', kind: 'info' })
    expect(keysOf(host, 'in_progress')).toEqual(['KAN-1'])
    expect(keysOf(host, 'in_review')).toEqual([])

    await fromMenu({ host, answers }, 'Projects')
    const projects = host.items(onTop(host, 'plan-list')) as Record<string, unknown>[]
    expect(projects.map((r) => [r.title, r.subtitle, r.hasBadge])).toEqual([
      ['Webhooks v2', 'Tech Lead · 0 of 1 done', false],
      ['Archived', '', false],
      ['Old site', 'No tickets', true],
    ])
  })

  it('keeps the runs of the agent kits apart from the projects', async () => {
    const fake = sample()
    fake.projects.splice(1, 0, {
      id: 'dw',
      name: 'Fix the flaky test',
      color: null,
      lead: 'deepwork',
      archived_at: null,
    })
    const { host, answers } = await start({ fake })
    await fromMenu({ host, answers }, 'Projects')
    const titles = (host.items(onTop(host, 'plan-list')) as Record<string, unknown>[]).map((r) => r.title)
    expect(titles).toEqual(['Webhooks v2', 'Agent runs', 'Fix the flaky test', 'Archived', 'Old site'])
  })

  it('keeps them apart in the filters too', async () => {
    const fake = sample()
    const run = { id: 'dw', name: 'Fix the flaky test', color: null, lead: 'deepwork', archived_at: null }
    fake.projects.splice(1, 0, run)
    fake.add({ title: 'One step of it', status: 'todo', project_id: 'dw' })
    const started = await start({ fake })
    await openFilters(started)
    const { host } = started
    const said = host
      .findAll({}, { within: host.find(onTop(host, 'filters-page')).id })
      .flatMap((n) => (n.type === 'Text' || n.type === 'Chip' ? [String(n.props?.text ?? '')] : []))
    const from = said.indexOf('Project')
    expect(said.slice(from, from + 6)).toEqual([
      'Project',
      expect.stringMatching(/^No project /),
      expect.stringMatching(/^Webhooks v2 /),
      'Agent runs',
      'Fix the flaky test 1',
      expect.anything(),
    ])
  })

  it('counts one ticket as one', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'Alone', status: 'todo' })
    const started = await start({ fake })
    await openFilters(started)
    expect(started.host.prop(onTop(started.host, 'filters-page'), 'subtitle')).toBe('1 of 1 ticket')
  })
})
