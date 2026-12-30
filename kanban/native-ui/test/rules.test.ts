/**
 * The pure rules, in Node (the flows run them in QuickJS too): the board
 * state (writes, reads, pages, partial lanes and their totals), the drop
 * index under filters, the filters, the words and the rules of a ticket.
 */
import { describe, expect, it } from 'vitest'
import { type BoardRead, boardOf, changeOf, type Summary, type Ticket, ticketOf } from '../src/api'
import { appendPage, applyRead, applyWrite, dropIndex, type Lane, newMemo, placeMove, upsert } from '../src/board'
import { coerceFilters, EMPTY_FILTERS, facetCounts, isChangedSinceVisit, matches, updatedSince } from '../src/filters'
import { count, cut, listed, priorityRank, projectHue } from '../src/format'
import { doneWarning, linesOf, mergeLines, pickRefusal, subtaskDefaults } from '../src/rules'
import { at, card } from './pure'

const lane = (id: string, rows: Summary[], total = rows.length): Lane => ({ id, label: id, rows, total })
const ids = (l: Lane | undefined) => l?.rows.map((r) => r.id)
const by = (lanes: Lane[], id: string) => lanes.find((l) => l.id === id)

describe('the board state', () => {
  const base = () => [
    lane('todo', [card('t1', 'todo', 1), card('t2', 'todo', 2), card('t3', 'todo', 3)]),
    lane('done', [card('t4', 'done', 1), card('t5', 'done', 2)], 40),
  ]

  it('a moved card goes to its position and both lanes are renumbered; totals follow', () => {
    const next = upsert(base(), card('t1', 'done', 2, { updated_at: at(50) }), { moved: true })
    expect(ids(by(next, 'todo'))).toEqual(['t2', 't3'])
    expect(by(next, 'todo')?.rows.map((r) => r.order)).toEqual([1, 2])
    expect(ids(by(next, 'done'))).toEqual(['t4', 't1', 't5'])
    expect(by(next, 'done')?.rows.map((r) => r.order)).toEqual([1, 2, 3])
    expect([by(next, 'todo')?.total, by(next, 'done')?.total]).toEqual([2, 41])
  })

  it('a card past the rows of a partial lane only counts; in a whole lane it is appended', () => {
    // Moved to position 30 of Done (40 cards, 2 shown): not drawn.
    let next = upsert(base(), card('t1', 'done', 30, { updated_at: at(50) }), { moved: true })
    expect(ids(by(next, 'done'))).toEqual(['t4', 't5'])
    expect(by(next, 'done')?.total).toBe(41)
    // A status change by update goes to the end of a whole lane.
    next = upsert(base(), card('t4', 'todo', 9, { updated_at: at(60) }), {})
    expect(ids(by(next, 'todo'))).toEqual(['t1', 't2', 't3', 't4'])
    expect(by(next, 'done')?.total).toBe(39)
  })

  it('a card the app does not hold leaves the lane its event names, and enters by its number', () => {
    const lanes = base()
    // Unknown t9 moves from Done (unseen part) into To do at position 2.
    let next = upsert(lanes, card('t9', 'todo', 2, { updated_at: at(70) }), { moved: true, from: 'done' })
    expect(ids(by(next, 'todo'))).toEqual(['t1', 't9', 't2', 't3'])
    expect([by(next, 'todo')?.total, by(next, 'done')?.total]).toEqual([4, 39])
    // A reorder inside the unseen part of Done: no lane change, nothing drawn.
    next = upsert(lanes, card('t8', 'done', 20, { updated_at: at(71) }), { moved: true })
    expect(next.map((l) => l.total)).toEqual([3, 40])
    // Created at the end of a partial lane: counted, not drawn.
    next = upsert(lanes, card('t7', 'done', 41, { updated_at: at(72) }), { entered: true })
    expect([ids(by(next, 'done')), by(next, 'done')?.total]).toEqual([['t4', 't5'], 41])
    // Deleted: out of its lane.
    next = upsert(lanes, card('t2', 'todo', 2, { updated_at: at(73), deleted_at: at(73) }), {})
    expect([ids(by(next, 'todo')), by(next, 'todo')?.total]).toEqual([['t1', 't3'], 2])
  })

  it('a card counted but not drawn leaves the lane that counted it, once', () => {
    const placed = new Map<string, string>()
    // Moved to the end of the partial Done: counted there, not drawn, remembered.
    let next = placeMove(base(), 't1', 'done', undefined, placed)
    expect([by(next, 'todo')?.total, by(next, 'done')?.total, placed.get('t1')]).toEqual([2, 41, 'done'])
    // Its answer names the column it came from; the placed lane wins, so nothing counts twice.
    next = upsert(next, card('t1', 'done', 41, { updated_at: at(90) }), { moved: true, from: 'todo' }, placed)
    expect([by(next, 'todo')?.total, by(next, 'done')?.total]).toEqual([2, 41])
    // A later move out of Done takes it from there, and the lane it left is renumbered.
    next = upsert(next, card('t1', 'todo', 1, { updated_at: at(91) }), { moved: true }, placed)
    expect([ids(by(next, 'todo')), by(next, 'done')?.total, placed.has('t1')]).toEqual([['t1', 't2', 't3'], 40, false])
  })

  it('applies a write once, and never a version older than one it has, nor one from before a deletion', () => {
    const memo = newMemo()
    let lanes = base()
    lanes = applyWrite(lanes, card('t1', 'todo', 1, { title: 'new', updated_at: at(10) }), memo)
    expect(by(lanes, 'todo')?.rows[0].title).toBe('new')
    const same = applyWrite(lanes, card('t1', 'todo', 1, { title: 'old', updated_at: at(9) }), memo)
    expect(same).toBe(lanes)
    lanes = applyWrite(lanes, card('t2', 'todo', 2, { updated_at: at(20), deleted_at: at(20) }), memo)
    expect(ids(by(lanes, 'todo'))).toEqual(['t1', 't3'])
    // A late event of before the deletion does not bring it back; a restore does.
    expect(applyWrite(lanes, card('t2', 'todo', 2, { updated_at: at(15) }), memo)).toBe(lanes)
    lanes = applyWrite(lanes, card('t2', 'todo', 4, { updated_at: at(30) }), memo, { entered: true })
    expect(ids(by(lanes, 'todo'))).toEqual(['t1', 't3', 't2'])
  })

  it('a read drops what this app saw deleted after it, and replays the writes that came while it was out', () => {
    const memo = newMemo()
    memo.tombstones.set('t2', Date.parse(at(30)))
    const read: BoardRead = boardOf({
      columns: [
        { id: 'todo', label: 'To do', tickets: [card('t1', 'todo', 1), card('t2', 'todo', 2)], total: 2 },
        { id: 'done', label: 'Done', tickets: [], total: 0 },
      ],
      updated_at: at(40),
    })
    const lanes = applyRead(
      read,
      [{ summary: card('t1', 'done', 1, { updated_at: at(45) }), kind: { moved: true, from: 'todo' } }],
      memo,
    )
    expect(ids(by(lanes, 'todo'))).toEqual([])
    expect(ids(by(lanes, 'done'))).toEqual(['t1'])
    expect([by(lanes, 'todo')?.total, by(lanes, 'done')?.total]).toEqual([0, 1])
  })

  it('a page appends the rows after the ones held, skipping repeats and older versions', () => {
    const memo = newMemo()
    memo.versions.set('t7', Date.parse(at(99)))
    const lanes = base()
    const next = appendPage(
      lanes,
      'done',
      [card('t5', 'done', 2), card('t6', 'done', 3), card('t7', 'done', 4)],
      40,
      memo,
      false,
    )
    expect(ids(by(next, 'done'))).toEqual(['t4', 't5', 't6'])
    expect(by(next, 'done')?.total).toBe(40)
    // A write touched the lane meanwhile: its count is the newer one.
    const touched = appendPage(lanes, 'done', [card('t6', 'done', 3)], 12, newMemo(), true)
    expect(by(touched, 'done')?.total).toBe(40)
  })

  it('maps a drop among the visible cards to the column index the worker wants (console UI fullIndex)', () => {
    const column = ['a', 'b', 'c', 'd', 'e'].map((id, i) => card(id, 'todo', i + 1))
    // Filters show b and d; X dropped between them goes before d: index 3.
    expect(dropIndex(column, ['b', 'd'], 1, 'x')).toBe(3)
    expect(dropIndex(column, ['b', 'd'], 2, 'x')).toBe(4)
    expect(dropIndex(column, ['b', 'd'], 0, 'x')).toBe(1)
    expect(dropIndex(column, [], 0, 'x')).toBe(5)
    // A reorder: the dragged card is out of both.
    expect(dropIndex(column, ['a', 'b', 'c', 'd', 'e'], 0, 'c')).toBe(0)
    expect(dropIndex(column, ['b', 'c', 'd'], 2, 'c')).toBe(3)
  })

  it('the optimistic move places the card and renumbers; the end of a partial lane only counts', () => {
    let next = placeMove(base(), 't3', 'todo', 0)
    expect(ids(by(next, 'todo'))).toEqual(['t3', 't1', 't2'])
    next = placeMove(base(), 't1', 'done')
    expect([ids(by(next, 'done')), by(next, 'done')?.total]).toEqual([['t4', 't5'], 41])
    next = placeMove(base(), 't4', 'todo')
    expect(ids(by(next, 'todo'))).toEqual(['t1', 't2', 't3', 't4'])
    expect(placeMove(base(), 'nope', 'todo', 0)).toEqual(base())
  })
})

describe('reading worker data entry by entry', () => {
  it('skips bad cards and keeps the good ones', () => {
    const read = boardOf({
      columns: [
        {
          id: 'todo',
          label: 7,
          tickets: [
            null,
            'x',
            { id: 'a', key: 'KAN-1', status: 'todo', labels: 'no', comment_count: '3' },
            { key: 'KAN-2' },
            { id: 'b', key: 'KAN-3', status: 'done' },
          ],
        },
        { id: '' },
        'junk',
      ],
      priorities: 'high',
    })
    expect(read.columns.map((c) => [c.id, c.label, c.rows.map((r) => r.key), c.total])).toEqual([
      ['todo', 'todo', ['KAN-1'], 1],
    ])
    expect(read.columns[0].rows[0]).toMatchObject({ labels: [], comment_count: 0, title: '', pills: [] })
    expect(read.priorities).toEqual([])
    expect(boardOf(null).columns).toEqual([])
  })

  it('reads a ticket and an event defensively', () => {
    expect(ticketOf({ id: 'a' })).toBeNull()
    const t = ticketOf({
      id: 'a',
      key: 'KAN-1',
      status: 'todo',
      comments: [{ id: 'c1', body: 'hi' }, { body: 'no id' }],
      activity: [
        { id: 'x', type: 'ticket.created', changes: [{ field: 'status', to: 'todo' }, 'bad'] },
        { type: 'no id' },
      ],
      children: [{ id: 'k', key: 'KAN-2' }, {}],
    }) as Ticket
    expect([t.comments.length, t.activity.length, t.activity[0].changes.length, t.children.length]).toEqual([
      1, 1, 1, 1,
    ])
    expect(t.comments[0].author).toBe('user')
    expect(changeOf({ event: 'config.updated' })).toMatchObject({ event: 'config.updated', ticket: null })
    expect(changeOf({ event: 'ticket.moved', ticket: { id: 'a' } })).toBeNull()
    expect(
      changeOf({
        event: 'ticket.moved',
        at: at(5),
        ticket: { id: 'a', key: 'KAN-1', status: 'done' },
        activity: {
          id: 'e5',
          seq: 5,
          type: 'ticket.moved',
          at: at(5),
          changes: [{ field: 'status', from: 'todo', to: 'done' }],
        },
      })?.from,
    ).toBe('todo')
    // An older activity entry is not this write's.
    expect(
      changeOf({
        event: 'ticket.moved',
        at: at(6),
        ticket: { id: 'a', key: 'KAN-1', status: 'done' },
        activity: {
          id: 'e5',
          seq: 5,
          type: 'ticket.moved',
          at: at(5),
          changes: [{ field: 'status', from: 'todo', to: 'done' }],
        },
      })?.from,
    ).toBeNull()
  })
})

describe('filters', () => {
  const ctx = { lastVisit: at(10), now: Date.parse(at(100)), own: new Map([['own', at(50)]]) }
  const rows = [
    card('t1', 'todo', 1, { title: 'Acentuação fix', labels: ['a', 'b'], assignee: 'x' }),
    card('t2', 'todo', 20, { key: 'KAN-20', labels: ['b'], project_id: 'p' }),
    card('own', 'todo', 50, { key: 'KAN-50' }),
  ]
  it('matches text without a regex, keys by number, accents folded', () => {
    const q = (text: string) => rows.filter((r) => matches(r, { ...EMPTY_FILTERS, q: text }, ctx)).map((r) => r.id)
    expect(q('acentuacao')).toEqual(['t1'])
    expect(q('#2')).toEqual(['t2'])
    expect(q('(.*)+$')).toEqual([])
    expect(q('KAN-5')).toEqual(['own'])
  })
  it('a title is made ready to search once, however many letters are typed', () => {
    let looks = 0
    const row = card('t9', 'todo', 1)
    Object.defineProperty(row, 'title', { get: () => (++looks ? 'Rotação das chaves' : '') })
    const found = ['r', 'ro', 'rotacao', 'chaves', 'nada'].map((q) => matches(row, { ...EMPTY_FILTERS, q }, ctx))
    expect(found).toEqual([true, true, true, true, false])
    expect(looks).toBe(1)
  })
  it('counts facets and keeps own writes out of "since your last visit"', () => {
    expect([...facetCounts(rows, { ...EMPTY_FILTERS, labels: ['a'] }, ctx, 'labels')]).toEqual([
      ['a', 1],
      ['b', 2],
    ])
    expect(rows.map((r) => isChangedSinceVisit(r, ctx))).toEqual([false, true, false])
    expect(facetCounts(rows, EMPTY_FILTERS, ctx, 'projects').get('')).toBe(2)
  })
  it('reads stored filters defensively', () => {
    expect(coerceFilters('x')).toEqual(EMPTY_FILTERS)
    expect(coerceFilters({ q: 3, labels: ['a', 2], updated: 'decade', labelMode: 'all' })).toEqual({
      ...EMPTY_FILTERS,
      labels: ['a'],
      labelMode: 'all',
    })
  })
})

describe('words', () => {
  it('names priorities and counts', () => {
    expect(
      ['low', 'medium', 'high', 'urgent'].map((p) => priorityRank(p, ['low', 'medium', 'high', 'urgent'])),
    ).toEqual([-1, -1, 1, 0])
    expect([count(999), count(1204), count(12_400)]).toEqual(['999', '1.2k', '12k'])
  })

  it('counts every window back from now: a day of the script is not a day of the person', () => {
    const now = Date.parse('2026-10-23T00:30:00Z')
    const ctx = { lastVisit: null, now }
    expect((['any', 'today', 'week', 'older'] as const).map((w) => updatedSince(w, ctx))).toEqual([
      null,
      now - 24 * 3_600_000,
      now - 7 * 24 * 3_600_000,
      now - 7 * 24 * 3_600_000,
    ])
  })

  it('cuts at a word, lists with an and, and keeps amber and green for what they say', () => {
    expect(cut('Sign every payload', 40)).toBe('Sign every payload')
    expect(cut('Sign every payload that leaves', 20)).toBe('Sign every payload…')
    expect(cut('x'.repeat(30), 10)).toBe(`${'x'.repeat(9)}…`)
    // Never half of a character.
    expect([...cut('👩‍💻'.repeat(20), 10)].length).toBeLessThanOrEqual(10)
    expect([listed([]), listed(['a']), listed(['a', 'b']), listed(['a', 'b', 'c'])]).toEqual([
      '',
      'a',
      'a and b',
      'a, b and c',
    ])
    expect(['blue', 'amber', 'green', '#123456', null].map(projectHue)).toEqual([
      'blue',
      'none',
      'none',
      'none',
      'none',
    ])
  })
  it('the Done warning, subtask defaults and the pick rules follow the console', () => {
    const cols = [
      { id: 'review', label: 'In review' },
      { id: 'done', label: 'Done' },
      { id: 'x', label: 'Canceled' },
    ]
    const children = [
      { id: 'a', key: 'KAN-2', title: '', status: 'review', deleted_at: null, project_id: null, release_id: null },
      { id: 'b', key: 'KAN-3', title: '', status: 'x', deleted_at: null, project_id: null, release_id: null },
    ]
    expect(doneWarning({ status: 'done', children, deleted_at: null }, 'done', 'x', cols)).toEqual({
      open: [children[0]],
      back: cols[0],
    })
    expect(doneWarning({ status: 'review', children, deleted_at: null }, 'done', 'x', cols)).toBeNull()
    const projects = [{ id: 'p', name: 'P', color: null, lead: null, run: false, archived: true, total: 0, done: 0 }]
    const releases = [{ id: 'r', name: 'R', target_at: null, released: false, status: 'planned', total: 0, done: 0 }]
    expect(subtaskDefaults({ key: 'KAN-1', project_id: 'p', release_id: 'r' }, projects, releases, 'backlog')).toEqual({
      parent: 'KAN-1',
      status: 'backlog',
      release: 'r',
    })
    const keys = new Map([['p1', 'KAN-1']])
    const parents = new Set(['p1'])
    expect(pickRefusal(card('p1', 'todo', 1), 'me', 'attach', parents, keys)).toBe('has its own subtasks')
    expect(pickRefusal(card('c', 'todo', 1, { parent_id: 'p1' }), 'me', 'parent', parents, keys)).toBe(
      'a subtask of KAN-1',
    )
    expect(pickRefusal(card('me', 'todo', 1), 'me', 'parent', parents, keys)).toBe('this ticket')
    expect(pickRefusal(card('ok', 'todo', 1), 'me', 'parent', parents, keys)).toBeNull()
  })
})

describe('a list two people write at once', () => {
  const was = ['One', 'Two', 'Three']

  it('is lines as the worker keeps them: on one line each, none blank, none twice', () => {
    expect(linesOf('  One \n\none\nTwo\t of  them\n')).toEqual(['One', 'Two of them'])
  })

  it.each([
    ['nobody else wrote', ['One', 'New', 'Three'], was, ['One', 'New', 'Three']],
    [
      'one was added at the end',
      ['One', 'Two', 'Three', 'Mine'],
      [...was, 'Theirs'],
      ['One', 'Two', 'Three', 'Mine', 'Theirs'],
    ],
    ['one was added in between', ['One', 'Three'], ['One', 'Theirs', 'Two', 'Three'], ['One', 'Theirs', 'Three']],
    ['one was taken out by them', ['One', 'Two', 'Three', 'Mine'], ['One', 'Three'], ['One', 'Three', 'Mine']],
    [
      'they reworded the one I left',
      ['One', 'Two', 'Mine'],
      ['One', 'Two, said better', 'Three'],
      ['One', 'Mine', 'Two, said better'],
    ],
    ['both added the same', ['One', 'Two', 'Three', 'same'], [...was, 'Same'], ['One', 'Two', 'Three', 'Same']],
    ['I put them in another order', ['Three', 'One', 'Two'], [...was, 'Theirs'], ['Three', 'Theirs', 'One', 'Two']],
    ['I took everything out', [], [...was, 'Theirs'], ['Theirs']],
    ['they took everything out', ['One', 'Two', 'Three', 'Mine'], [], ['Mine']],
    ['only the case of one is mine', ['ONE', 'Two', 'Three'], [...was, 'Theirs'], ['ONE', 'Two', 'Three', 'Theirs']],
  ])('%s', (_, mine, now, out) => {
    expect(mergeLines(was, mine, now)).toEqual(out)
  })
})
