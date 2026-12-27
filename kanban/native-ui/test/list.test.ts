/**
 * The list: the sentence that filters, what waits first, the marks over the
 * columns, the keys, and several tickets changed at once.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  FakeKanban,
  fromMenu,
  HOUR,
  onTop,
  type Started,
  sample,
  sentenceOf,
  shown,
  start,
  T,
  TONE,
  topCard,
  unanswered,
} from './fake'

const WIDE = { windowClass: 'wide', width: 1320, platform: 'macos' } as const

interface Row {
  key: string
  kind: number
  ticketKey: string
  heading?: string
  count?: string
  [field: string]: unknown
}
const rows = (host: TestHost) => host.items('list') as unknown as Row[]
/** The tickets in their order, and the sections' titles between them. */
const listed = (host: TestHost) => rows(host).map((r) => (r.kind === 2 ? `${r.heading} ${r.count}` : r.ticketKey))

function world() {
  const fake = sample()
  fake.ask('KAN-2', { header: 'Go', question: 'Go on?', options: ['Yes', 'No'] })
  return fake
}
const open = (options: Parameters<typeof start>[0] = {}) =>
  start({ fake: world(), ...options, storage: { view: 'list', ...options.storage } })
async function choose({ host, answers }: Pick<Started, 'host' | 'answers'>, slot: string, label: string) {
  answers.menus.push(label)
  await host.select('sentence', slot)
  await host.settle()
}
const check = (host: TestHost, id: string) => host.itemEmit('list', id, { type: 'Checkbox' }, 'change', [true])

describe('the list on a phone', () => {
  it('stands in sections: what waits first, then what is nearest to done', async () => {
    const { host } = await open()
    expect(sentenceOf(host, 'sentence')).toBe('Open tickets, with anyone, by what needs me.')
    expect(listed(host)).toEqual([
      'Waits for you 1',
      'KAN-2',
      'In review 1',
      'KAN-4',
      'In progress 1',
      'KAN-1',
      'Backlog 1',
      'KAN-5',
    ])
    expect(rows(host)[0]).toMatchObject({ headingTone: TONE.attention })
    expect(rows(host)[1]).toMatchObject({ under: 'Go on?', nowTone: TONE.attention })
    // Under its column's title a row doesn't say the column again.
    expect(rows(host)[3].under).toBe('Backend Engineer')
    await host.itemPress('list', 't4')
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-4' } })
  })

  it('each part of the sentence opens its choice, and the choice is kept', async () => {
    const started = await open()
    const { host } = started
    await choose(started, 'show', 'Every ticket')
    expect(listed(host)).toContain('KAN-3')
    await choose(started, 'who', 'Backend Engineer')
    expect(sentenceOf(host, 'sentence')).toBe('Every ticket, with Backend Engineer, by what needs me.')
    expect(listed(host)).toEqual(['In review 1', 'KAN-4', 'Done 1', 'KAN-3'])
    await choose(started, 'by', 'The newest')
    // In an order of its own, no sections; each row says its column.
    expect(listed(host)).toEqual(['KAN-4', 'KAN-3'])
    expect(rows(host)[0].under).toBe('In review, Backend Engineer')
    await host.tick(500)
    const again = await start({ fake: world(), storage: Object.fromEntries(host.storage) })
    expect(sentenceOf(again.host, 'sentence')).toBe('Every ticket, with Backend Engineer, by the newest.')
    expect(listed(again.host)).toEqual(['KAN-4', 'KAN-3'])
  })

  it('a filter with no place in the sentence is said in it, and its words open the filters', async () => {
    const { host } = await open({ storage: { filters: { labels: ['frontend'] } } })
    expect(sentenceOf(host, 'sentence')).toBe('Open tickets, with anyone, labelled frontend, by what needs me.')
    await host.select('sentence', 'labels')
    expect(topCard(host)?.name).toBe('filters')
  })

  it('choosing: the ⋮ turns the boxes on, a touch chooses, and the bar does it to all of them', async () => {
    const started = await open()
    const { host, answers } = started
    await host.press('choose')
    expect(rows(host)[1]).toMatchObject({ picking: true, chosen: false })
    expect(host.prop('chosen-count', 'text')).toBe('Choose tickets')
    await host.itemPress('list', 't4')
    await host.itemPress('list', 't5')
    expect(host.deck).toHaveLength(1)
    expect(host.prop('chosen-count', 'text')).toBe('2 chosen')
    answers.menus.push('Low')
    await host.press('bar-priority')
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toEqual([
      { id: 't4', priority: 'low', actor: 'user' },
      { id: 't5', priority: 'low', actor: 'user' },
    ])
    expect(host.toasts.at(-1)).toEqual({ text: '2 tickets: low priority', kind: 'success' })
    // Done: nothing is chosen any more, and the boxes go.
    expect(host.findAll('list-bar')).toHaveLength(0)
    expect(rows(host)[1]).toMatchObject({ picking: false })
  })

  it('a long press chooses too', async () => {
    const { host, answers } = await open()
    answers.menus.push('Choose')
    await host.itemLongPress('list', 't4')
    await host.settle()
    expect(rows(host).find((r) => r.key === 't4')).toMatchObject({ chosen: true, picking: true })
  })
})

describe('the list on a wide screen', () => {
  it('says how many and how many wait, without sections, each row with its columns', async () => {
    const { host } = await open({ env: WIDE })
    expect(sentenceOf(host, 'sentence')).toBe('Show open tickets of every project, with anyone, by what needs me.')
    expect(host.prop('list-count', 'text')).toBe('4 tickets')
    expect(host.prop('list-waits', 'text')).toBe('1 waits for you')
    expect(listed(host)).toEqual(['KAN-2', 'KAN-4', 'KAN-1', 'KAN-5'])
    expect(rows(host)[0]).toMatchObject({ now: 'Go on?', waits: true })
    expect(rows(host)[1]).toMatchObject({ now: 'In review', who: 'Backend Engineer' })
  })

  it('a touch on a mark filters, another on the same part shows all again', async () => {
    const { host } = await open({ env: WIDE })
    expect(host.prop('mark-now', 'labels')).toEqual(['Waits for you', 'In review', 'In progress', 'To do', 'Backlog'])
    await host.select('mark-now', 1)
    expect(listed(host)).toEqual(['KAN-4'])
    expect(sentenceOf(host, 'sentence')).toContain('Show tickets in In review')
    await host.select('mark-now', host.prop('mark-now', 'selected') as number)
    expect(listed(host)).toHaveLength(4)
    const labels = host.prop('mark-who', 'labels') as string[]
    await host.select('mark-who', labels.indexOf('Nobody yet'))
    expect(listed(host)).toEqual(['KAN-5'])
    // The others stay in the mark, to go from one to another.
    expect(host.prop('mark-who', 'labels')).toEqual(labels)
    await host.select('mark-who', labels.indexOf('Tech Lead'))
    expect(listed(host)).toEqual(['KAN-1'])
  })

  it('what moved is a mark too', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'Old', status: 'todo', updated_at: T(-30 * 24 * HOUR) })
    fake.add({ title: 'Fresh', status: 'todo', updated_at: T(-HOUR) })
    const { host } = await open({ fake, env: WIDE })
    expect(host.prop('mark-moved', 'labels')).toEqual(['In the last 7 days', 'Before that'])
    await host.select('mark-moved', 1)
    expect(listed(host)).toEqual(['KAN-1'])
    expect(sentenceOf(host, 'sentence')).toContain('that moved over 7 days ago')
  })

  it('J and K move, X chooses, Enter opens; Back keeps the place', async () => {
    const { host } = await open({ env: WIDE })
    const at = () => rows(host).find((r) => r.selected)?.ticketKey
    expect(at()).toBeUndefined()
    await host.shortcut('j')
    await host.shortcut('j')
    expect(at()).toBe('KAN-4')
    await host.shortcut('x')
    expect(host.prop('chosen-count', 'text')).toBe('1 chosen')
    await host.shortcut('k')
    await host.shortcut('k')
    await host.shortcut('k')
    expect(at()).toBe('KAN-2')
    await host.shortcut('enter')
    await host.settle()
    expect(topCard(host)).toMatchObject({ params: { key: 'KAN-2' } })
    // On the ticket J goes to the next one; the list's keys are off under it.
    await host.back()
    expect(at()).toBe('KAN-2')
  })

  it('chooses all of the list, moves them one after the other in its order, and keeps chosen the ones that failed', async () => {
    const started = await open({ env: WIDE })
    const { host, fake, answers } = started
    await host.toggle('choose-all')
    expect(host.prop('chosen-count', 'text')).toBe('4 chosen')
    fake.overrides['ticket::move'] = (p) => {
      if (p.id === 't4') throw new Error('KAN-4 is locked')
      const { 'ticket::move': _, ...rest } = fake.overrides
      const all = fake.overrides
      fake.overrides = rest
      try {
        return fake.answer('kanban::ticket::move', p)
      } finally {
        fake.overrides = all
      }
    }
    answers.menus.push('Done')
    await host.press('bar-move')
    await host.settle()
    expect(callsOf(host, 'ticket::move').map((p) => [p.id, p.status])).toEqual([
      ['t2', 'done'],
      ['t4', 'done'],
      ['t1', 'done'],
      ['t5', 'done'],
    ])
    expect(host.prop('chosen-count', 'text')).toBe('1 chosen')
    expect(host.toasts.at(-1)?.text).toContain('KAN-4 is locked')
  })

  it('assigns and labels several, and Back from the picker changes nothing', async () => {
    const { host } = await open({ env: WIDE })
    await check(host, 't4')
    await check(host, 't5')
    await host.press('bar-assign')
    await host.back()
    await host.settle()
    expect(host.prop('chosen-count', 'text')).toBe('2 chosen')
    expect(callsOf(host, 'ticket::update')).toEqual([])
    await host.press('bar-assign')
    await host.itemPress(onTop(host, 'pick-list'), 'tech-lead')
    await host.settle()
    expect(callsOf(host, 'ticket::update').map((p) => [p.id, p.assignee])).toEqual([
      ['t4', 'tech-lead'],
      ['t5', 'tech-lead'],
    ])
  })

  it('what went while the person was choosing, or while the ones before were written, is left alone', async () => {
    const { host, fake } = await open({ env: WIDE })
    for (const id of ['t2', 't4', 't5']) await check(host, id)
    await host.press('bar-assign')
    await fake.elsewhere('ticket::delete', { id: 't2' })
    fake.overrides['ticket::update'] = (p) => {
      delete fake.overrides['ticket::update']
      fake.answer('kanban::ticket::delete', { id: 't5' })
      return fake.answer('kanban::ticket::update', p)
    }
    await host.itemPress(onTop(host, 'pick-list'), 'tech-lead')
    await host.settle()
    expect(callsOf(host, 'ticket::update').map((p) => p.id)).toEqual(['t4'])
    expect(host.toasts.at(-1)).toEqual({ text: 'KAN-4 with Tech Lead', kind: 'success' })
    expect([fake.get('KAN-2')?.assignee, fake.get('KAN-5')?.assignee]).toEqual(['frontend-engineer', null])

    // None is left: it says so, and writes nothing.
    await check(host, 't4')
    await host.press('bar-assign')
    await fake.elsewhere('ticket::delete', { id: 't4' })
    await host.itemPress(onTop(host, 'pick-list'), 'backend-engineer')
    await host.settle()
    expect(callsOf(host, 'ticket::update')).toHaveLength(1)
    expect(host.toasts.at(-1)?.text).toBe('Nothing changed: KAN-4 is no longer here')
  })

  it('after it, only what is still there and was chosen is: not one that went, and what was chosen meanwhile is', async () => {
    const { host, fake } = await open({ env: WIDE })
    await check(host, 't4')
    fake.hold('ticket::update')
    await host.press('bar-assign')
    await host.itemPress(onTop(host, 'pick-list'), 'tech-lead')
    await host.settle()
    await check(host, 't2')
    await fake.elsewhere('ticket::move', { id: 'KAN-4', status: 'done' })
    fake.waiting('ticket::update')[0].reject(new Error('KAN-4 is locked'))
    await host.settle()
    expect(host.prop('chosen-count', 'text')).toBe('1 chosen')
    await fake.elsewhere('ticket::move', { id: 'KAN-4', status: 'in_review' })
    expect(
      rows(host)
        .filter((r) => r.chosen)
        .map((r) => r.ticketKey),
    ).toEqual(['KAN-2'])
  })

  it('deletes several only after the confirmation', async () => {
    const { host, answers } = await open({ env: WIDE })
    await check(host, 't4')
    await check(host, 't5')
    await host.press('bar-delete')
    await host.settle()
    expect(host.dialogs.at(-1)).toMatchObject({ title: 'Delete 2 tickets?', destructive: true })
    expect(callsOf(host, 'ticket::delete')).toEqual([])
    answers.confirms.push(true)
    await host.press('bar-delete')
    await host.settle()
    expect(callsOf(host, 'ticket::delete')).toHaveLength(2)
    expect(listed(host)).toEqual(['KAN-2', 'KAN-1'])
  })
})

describe('what is done to several on a phone', () => {
  it('has room for the three used most, and the rest behind one sign', async () => {
    const { host, answers } = await open({ env: { width: 320 } })
    await host.press('choose')
    await check(host, 't4')
    const bar = host.find('list-bar').id
    const signs = host.findAll({ type: 'IconButton' }, { within: bar }).filter((n) => n.props?.visible !== false)
    expect(signs.map((n) => n.props?.testTag)).toEqual([
      'bar-move',
      'bar-assign',
      'bar-priority',
      'bar-more',
      'bar-clear',
    ])
    // 36 each and the gaps leave the words a fifth of the page.
    const gap = Number(host.prop('list-bar', 'gap'))
    expect(320 - 32 - signs.length * 36 - signs.length * gap).toBeGreaterThan(64)
    answers.menus.push('Delete…')
    answers.confirms.push(true)
    await host.press('bar-more')
    await host.settle()
    expect(callsOf(host, 'ticket::delete')).toHaveLength(1)
  })
})

describe('the list when things are not as usual', () => {
  it('opened while the first rows are on their way, it still gets every ticket', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 70; i++) fake.add({ title: `Ticket ${i}`, status: 'todo' })
    fake.hold('board::get')
    const { host } = await start({ fake })
    await host.select('views', 3)
    fake.release('board::get')
    await host.settle()
    await host.tick(50)
    expect(listed(host).filter((k) => k.startsWith('KAN-'))).toHaveLength(70)
    expect(callsOf(host, 'board::get').map((p) => p.limit)).toEqual([50, 100])
  })

  it('a read of the whole board that another one overtook doesn’t keep it waiting', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 70; i++) fake.add({ title: `Ticket ${i}`, status: 'todo' })
    const { host } = await start({ fake })
    fake.hold('board::get')
    await host.press('search-toggle')
    await host.type('search', 'Ticket')
    await host.tick(300)
    await host.type('search', '')
    await host.tick(300)
    await host.emit('lane:todo', 'refresh')
    await host.select('views', 3)
    while (fake.waiting('board::get').length) {
      fake.release('board::get')
      await host.settle()
    }
    await host.tick(50)
    expect(host.findAll('list-loading')).toHaveLength(0)
    expect(listed(host).filter((k) => k.startsWith('KAN-'))).toHaveLength(70)
  })

  it.each([false, true])(
    'a read that failed is said, with nothing turning under it (overtaken: %s)',
    async (overtaken) => {
      const fake = new FakeKanban()
      // Of the first rows of a column none is open: the list has nothing to show without the rest.
      for (let i = 0; i < 70; i++) fake.add({ title: `Ticket ${i}`, status: 'done' })
      const { host } = await start({ fake })
      fake.hold('board::get')
      await host.select('views', 3)
      expect(host.findAll('list-loading')).toHaveLength(1)
      if (overtaken) {
        // The projects changed: the board is read again, and that read is the one that counts.
        await fake.announce('plan.updated')
        await host.tick(1_500)
      }
      fake.waiting('board::get').at(-1)?.reject(unanswered())
      await host.settle()
      expect(host.findAll('board-error')).toHaveLength(1)
      expect(host.findAll('list-loading')).toHaveLength(0)
      expect(host.findAll('list-empty')).toHaveLength(0)
    },
  )

  it('everything done: it says so, and shows every ticket by a touch', async () => {
    const fake = new FakeKanban()
    fake.add({ title: 'One', status: 'done' })
    fake.add({ title: 'Two', status: 'canceled' })
    const { host } = await open({ fake })
    expect(host.find('list-empty').props).toMatchObject({
      title: 'Everything is done',
      description: '2 tickets are not in this list.',
    })
    await host.press('show-all')
    expect(listed(host)).toEqual(['Done 1', 'KAN-1', 'Canceled 1', 'KAN-2'])
    // On a wide screen the marks over the columns come back with the tickets.
    const big = await open({ fake, env: WIDE })
    expect(shown(big.host, 'list-marks')).toBe(false)
    await big.host.press('show-all')
    expect(shown(big.host, 'list-marks')).toBe(true)
  })

  it('nothing waits: it says so', async () => {
    const { host } = await open({ fake: sample(), storage: { look: { show: 'waits', by: 'needs' } } })
    expect(host.find('list-empty').props).toMatchObject({ title: 'Nothing waits for you' })
  })

  it('a ticket chosen here and deleted elsewhere is no longer counted', async () => {
    const { host, fake } = await open({ env: WIDE })
    await check(host, 't4')
    await check(host, 't5')
    await fake.elsewhere('ticket::delete', { id: 't4' })
    expect(host.prop('chosen-count', 'text')).toBe('1 chosen')
  })

  it('what a filter hides is no longer chosen, and the bar does nothing to it', async () => {
    const { host, answers, fake } = await open({ env: WIDE })
    await check(host, 't4')
    await check(host, 't5')
    await choose({ host, answers }, 'show', 'Tickets in In progress')
    expect(listed(host)).not.toContain('KAN-4')
    expect(host.findAll('list-bar')).toHaveLength(0)
    await choose({ host, answers }, 'show', 'Every ticket')
    expect(host.findAll('list-bar')).toHaveLength(0)
    // Nor does a deleted one come back chosen.
    await check(host, 't4')
    await fake.elsewhere('ticket::delete', { id: 't4' })
    expect(host.findAll('list-bar')).toHaveLength(0)
    await fake.elsewhere('ticket::restore', { id: 't4' })
    expect(listed(host)).toContain('KAN-4')
    expect(host.findAll('list-bar')).toHaveLength(0)
  })

  it('offline: the bar rests', async () => {
    const { host } = await open({ env: WIDE })
    await check(host, 't4')
    await host.env({ online: false })
    expect(host.prop('bar-move', 'enabled')).toBe(false)
    expect(host.prop('bar-delete', 'enabled')).toBe(false)
  })

  it('3 000 tickets: all of them, read in pages, and choosing all is one step within the deadline', async () => {
    const fake = new FakeKanban()
    for (let i = 0; i < 3000; i++)
      fake.add({
        title: `Ticket number ${i}`,
        status: i % 3 ? 'todo' : 'in_progress',
        assignee: i % 2 ? 'tech-lead' : null,
      })
    const { host } = await open({ fake, env: WIDE })
    await host.tick(50)
    expect(host.failed).toBeNull()
    expect(rows(host)).toHaveLength(3000)
    expect(host.prop('list-count', 'text')).toBe('3000 tickets')
    await host.toggle('choose-all')
    expect(host.prop('chosen-count', 'text')).toBe('3000 chosen')
    await fake.elsewhere('ticket::move', { id: 'KAN-100', status: 'done' })
    await host.tick(50)
    expect(rows(host)).toHaveLength(2999)
    expect(host.failed).toBeNull()
    expect(host.exceptions).toEqual([])
  })

  it('Refresh and a ticket opened from the list leave the look as it was', async () => {
    const started = await open()
    await choose(started, 'show', 'What waits for me')
    await fromMenu(started, 'Refresh')
    expect(listed(started.host)).toEqual(['Waits for you 1', 'KAN-2'])
    await started.host.itemPress('list', 't2')
    await started.host.back()
    expect(listed(started.host)).toEqual(['Waits for you 1', 'KAN-2'])
  })
})
