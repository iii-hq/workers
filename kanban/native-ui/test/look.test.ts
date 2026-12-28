/**
 * What the board and the list show, as pure rules: what each column stands
 * for, the list's order and sections, its sentence, the marks over its
 * columns, a ticket as a row, and the sentence of a ticket's state.
 */
import { describe, expect, it } from 'vitest'
import type { OpenAsk } from '../src/api'
import { EMPTY_FILTERS } from '../src/filters'
import {
  coerceLook,
  DEFAULT_LOOK,
  faceHue,
  movedParts,
  type Names,
  nowParts,
  ordered,
  type Scene,
  sectionsOf,
  sentenceOf,
  whoParts,
} from '../src/look'
import { createRowCache, type RowContext, ticketRow, WAITS } from '../src/rows'
import { stateSentence } from '../src/says'
import { asideOf, blockOf, squareOf, stagesOf } from '../src/stages'
import { at, BOARD, COLUMNS, card, ticket } from './pure'

const read = (parts: ReturnType<typeof sentenceOf>) =>
  parts
    .map((p) => (typeof p === 'string' ? p : p.text))
    .join(' ')
    .replace(/\u00a0/g, ' ')
    .replace(/ ([.,])/g, '$1')

const names: Names = {
  person: (id) => ({ fe: 'Frontend Engineer', be: 'Backend Engineer' })[id] ?? id,
  project: (id) => (id === 'p1' ? 'Webhooks v2' : 'a project that is gone'),
  release: (id) => (id === 'r1' ? 'Phase 2' : 'a release that is gone'),
  milestone: (id) => ({ m2: 'Signed payloads', m3: 'Security audit' })[id] ?? 'a milestone that is gone',
}

describe('the stages of a board', () => {
  const stages = (columns: { id: string; stage?: string }[], done = 'done', canceled: string | null = 'canceled') =>
    Object.fromEntries(stagesOf({ columns: columns.map((c) => ({ ...c, label: c.id })), done, canceled }))

  it('are read from the columns that come with the worker', () => {
    expect(Object.fromEntries(stagesOf(BOARD))).toEqual({
      backlog: 'todo',
      todo: 'todo',
      in_progress: 'doing',
      in_review: 'review',
      done: 'done',
      canceled: 'canceled',
    })
    expect(asideOf(BOARD)).toEqual(['backlog', 'canceled'])
  })

  it('of other boards: one open column, two, columns of any name, no canceled', () => {
    expect(stages([{ id: 'open' }, { id: 'done' }], 'done', null)).toEqual({ open: 'todo', done: 'done' })
    expect(stages([{ id: 'a' }, { id: 'b' }, { id: 'done' }])).toEqual({ a: 'todo', b: 'doing', done: 'done' })
    expect(stages([{ id: 'a' }, { id: 'b' }, { id: 'c' }, { id: 'd' }, { id: 'done' }])).toEqual({
      a: 'todo',
      b: 'doing',
      c: 'doing',
      d: 'review',
      done: 'done',
    })
    // Nothing stands aside where there is one column to do.
    expect(
      asideOf({
        columns: [
          { id: 'a', label: 'A' },
          { id: 'done', label: 'Done' },
        ],
        done: 'done',
        canceled: null,
      }),
    ).toEqual([])
    expect(stages([], 'done', null)).toEqual({})
  })

  it('the configuration’s own word wins, unless it is not one', () => {
    expect(
      stages([{ id: 'a', stage: 'doing' }, { id: 'b', stage: 'todo' }, { id: 'c', stage: 'soon' }, { id: 'done' }]),
    ).toEqual({ a: 'doing', b: 'todo', c: 'review', done: 'done' })
  })

  it('a block never says it in colour alone: each stage has its own shape', () => {
    const shapes = (['todo', 'doing', 'review', 'done'] as const).map((s) => blockOf(s, 'none')[0].state)
    expect(new Set(shapes).size).toBe(4)
    expect(squareOf('none')).toEqual([{ state: 'past' }])
  })
})

describe('the list’s way of looking', () => {
  const rows = [
    card('t1', 'backlog', 1, { created_at: at(1), updated_at: at(90), priority: 'low' }),
    card('t2', 'todo', 1, { created_at: at(2), updated_at: at(20), priority: 'urgent' }),
    card('t3', 'in_progress', 1, { created_at: at(3), updated_at: at(30), priority: 'nobody knows' }),
    card('t4', 'in_review', 1, { created_at: at(4), updated_at: at(40), priority: 'high' }),
    card('t5', 'done', 1, { created_at: at(5), updated_at: at(50) }),
    card('t6', 'todo', 2, { created_at: at(6), updated_at: at(60), open_questions: 1 }),
    card('t7', 'done', 2, { created_at: at(7), updated_at: at(10), open_questions: 1 }),
  ]
  const scene: Scene = {
    columns: COLUMNS,
    stages: stagesOf(BOARD),
    priorities: ['low', 'medium', 'high', 'urgent'],
    waits: new Map([
      ['t6', 100],
      ['t7', 200],
    ]),
    busy: new Set(),
  }
  const order = (by: Parameters<typeof ordered>[1]) => ordered(rows, by, scene).map((t) => t.id)

  it('by what needs the person: the newest question first, then what is nearest to done, the backlog after what is next', () => {
    expect(order('needs')).toEqual(['t7', 't6', 't4', 't3', 't2', 't1', 't5'])
  })

  it('by what moved last, by priority (one nobody configured last), by the newest', () => {
    expect(order('moved')).toEqual(['t1', 't6', 't5', 't4', 't3', 't2', 't7'])
    expect(order('priority')).toEqual(['t2', 't4', 't6', 't5', 't7', 't1', 't3'])
    expect(order('newest')).toEqual(['t7', 't6', 't5', 't4', 't3', 't2', 't1'])
  })

  it('a bad date sorts last and never throws', () => {
    const odd = card('t9', 'todo', 1, { updated_at: 'yesterday', created_at: '' })
    expect(ordered([odd, ...rows], 'moved', scene).at(-1)?.id).toBe('t9')
    expect(ordered([odd, ...rows], 'newest', scene).at(-1)?.id).toBe('t9')
  })

  it('stands in sections: what waits, then a column each', () => {
    const sections = sectionsOf(ordered(rows, 'needs', scene), scene)
    expect(sections.map((s) => [s.title, s.waits, s.rows.map((r) => r.id)])).toEqual([
      ['Waits for you', true, ['t7', 't6']],
      ['In review', false, ['t4']],
      ['In progress', false, ['t3']],
      ['To do', false, ['t2']],
      ['Backlog', false, ['t1']],
      ['Done', false, ['t5']],
    ])
    expect(sectionsOf([], scene)).toEqual([])
  })

  it('is read back from what was kept, whatever that is', () => {
    expect(coerceLook({ show: 'column:todo', by: 'newest' })).toEqual({ show: 'column:todo', by: 'newest' })
    for (const junk of [null, 3, 'x', { show: 'everything', by: 7 }, { show: 'column:' }])
      expect(coerceLook(junk)).toEqual(DEFAULT_LOOK)
  })

  it('is said in one sentence, whose parts are the choices', () => {
    const say = (f: Partial<typeof EMPTY_FILTERS>, look = DEFAULT_LOOK, short = false) =>
      read(sentenceOf(look, { ...EMPTY_FILTERS, ...f }, COLUMNS, names, short))
    expect(say({ projects: ['p1'] })).toBe('Show open tickets of Webhooks v2, with anyone, by what needs me.')
    expect(say({ projects: ['p1'] }, DEFAULT_LOOK, true)).toBe('Open tickets, with anyone, by what needs me.')
    expect(say({ assignees: ['fe', ''] }, { show: 'waits', by: 'newest' })).toBe(
      'Show what waits for me of every project, with Frontend Engineer and nobody yet, by the newest.',
    )
    expect(say({ assignees: ['user', 'fe', 'be'] })).toContain('with me and 2 more')
    // The filters that have no place of their own are said too: nothing hides tickets in silence.
    expect(
      say({
        priorities: ['high'],
        labels: ['api', 'ux'],
        labelMode: 'any',
        releases: ['r1'],
        updated: 'week',
        q: 'sign',
      }),
    ).toBe(
      'Show open tickets of every project, with anyone, with priority High, labelled any of api and ux, in release Phase 2, that moved in the last 7 days, saying “sign”, by what needs me.',
    )
    // A column that is gone shows what is open.
    expect(say({}, { show: 'column:qa', by: 'needs' })).toContain('open tickets')
    // A name of 90 characters doesn't fill the sentence.
    const long = sentenceOf(DEFAULT_LOOK, { ...EMPTY_FILTERS, q: 'x'.repeat(90) }, COLUMNS, names, false)
    expect(read(long).length).toBeLessThan(130)
  })

  it('the marks count what each touch asks for', () => {
    const now = nowParts(rows, 'open', scene, 'none')
    expect(now.map((p) => [p.id, p.label, p.value])).toEqual([
      ['waits', 'Waits for you', 2],
      ['column:in_review', 'In review', 1],
      ['column:in_progress', 'In progress', 1],
      ['column:todo', 'To do', 2],
      ['column:backlog', 'Backlog', 1],
    ])
    // Only what waits is amber, and no part is green.
    expect(now.filter((p) => p.hue === 'amber' || p.tone === 'attention').map((p) => p.id)).toEqual(['waits'])
    expect(now.some((p) => p.hue === 'green' || p.tone === 'success')).toBe(false)
    expect(nowParts(rows, 'all', scene, 'none').map((p) => p.id)).toContain('column:done')
    // One project: what is worked on has its colour.
    expect(nowParts(rows, 'open', scene, 'blue').find((p) => p.id === 'column:in_progress')?.hue).toBe('blue')
    expect(nowParts([], 'open', scene, 'none')).toEqual([])
  })

  it('who has how many: the busiest first, the person by “You”, nobody last', () => {
    const with_ = [null, 'fe', 'be', 'be', 'user', null, null].map((assignee, i) =>
      card(`x${i}`, 'todo', i, { assignee }),
    )
    const parts = whoParts(with_, (id) => ({ name: names.person(id), hue: 'teal' }))
    expect(parts.map((p) => [p.label, p.value])).toEqual([
      ['Backend Engineer', 2],
      ['Frontend Engineer', 1],
      ['You', 1],
      ['Nobody yet', 3],
    ])
    // A Meter holds 16 parts, whatever the board does.
    const many = Array.from({ length: 40 }, (_, i) => card(`m${i}`, 'todo', i, { assignee: `a${i}` }))
    expect(whoParts(many, (id) => ({ name: id, hue: 'none' })).length).toBeLessThanOrEqual(16)
  })

  it('what moved this week and what did not', () => {
    const now = Date.parse(at(0)) + 8 * 24 * 3_600_000
    const old = card('o', 'todo', 1, { updated_at: at(0) })
    const fresh = card('f', 'todo', 1, { updated_at: new Date(now - 3_600_000).toISOString() })
    expect(movedParts([old, fresh, fresh], now).map((p) => [p.id, p.value])).toEqual([
      ['week', 2],
      ['older', 1],
    ])
    expect(movedParts([fresh], now)).toHaveLength(1)
    expect(movedParts([card('n', 'todo', 1, { updated_at: 'nonsense' })], now).map((p) => p.id)).toEqual(['older'])
  })

  it('no face is amber or green', () => {
    for (const color of ['amber', 'green', null, '#ff0000', 'blue'])
      for (const name of ['Frontend Engineer', 'Reviewer', 'عامل'])
        expect(['amber', 'green', 'none']).not.toContain(faceHue(name, color))
    expect(faceHue('Backend Engineer', 'teal')).toBe('teal')
  })
})

describe('a ticket as a row', () => {
  const ask = (options: string[], fields: Partial<OpenAsk> = {}): OpenAsk => ({
    id: 'q1',
    ticket_id: 't1',
    author: 'be',
    session_id: 's',
    why: '',
    asked_at: 5000,
    items: [
      {
        header: 'Overlap',
        question: 'How long do both keys work? A longer time is safer.',
        multi: false,
        free: true,
        options: options.map((label) => ({ label, description: '', recommended: label === options[1] })),
      },
    ],
    ...fields,
  })
  const context = (fields: Partial<RowContext> = {}): RowContext => ({
    match: { lastVisit: at(10), now: Date.parse(at(50)) + 2 * 3_600_000, own: new Map() },
    agents: new Map([['be', { name: 'Backend Engineer', color: 'teal' }]]),
    projects: new Map([['p1', { name: 'Webhooks v2', color: 'blue' }]]),
    columns: new Map(COLUMNS.map((c) => [c.id, c.label])),
    stages: stagesOf(BOARD),
    keys: new Map([['p', 'KAN-9']]),
    subs: new Map([['t1', { done: 1, total: 3 }]]),
    priorities: ['low', 'medium', 'high', 'urgent'],
    oneProject: false,
    asks: new Map(),
    sending: new Map(),
    selected: 'KAN-1',
    chosen: new Set(),
    milestones: new Map([
      ['m2', { id: 'm2', n: 2, name: 'Signed payloads' }],
      ['m3', { id: 'm3', n: 3, name: 'Security audit' }],
      ['m4', { id: 'm4', n: 4, name: 'Dashboard GA' }],
    ]),
    today: 20_727,
    needs: new Map(),
    work: new Map(),
    ...fields,
  })

  it('computes what it shows', () => {
    const row = ticketRow(
      card('t1', 'in_progress', 1, {
        pills: [
          { icon: 'unknown-glyph', text: 'Prod' },
          { icon: 'calendar', text: 'Fri' },
        ],
        priority: 'urgent',
        assignee: 'be',
        project_id: 'p1',
        updated_at: at(50),
      }),
      context(),
    )
    expect(row).toMatchObject({
      kind: 0,
      line: 'Prod',
      lineIcon: 'tag',
      priority: 'Urgent priority',
      priorityTone: 'danger',
      changed: true,
      subs: '1 of 3',
      whoHue: 'teal',
      selected: true,
      under: 'In progress, Backend Engineer, Webhooks v2',
      now: 'In progress',
    })
    // A subtask says whose it is before what an agent put on it.
    expect(
      ticketRow(card('t2', 'todo', 1, { parent_id: 'p', pills: [{ icon: 'tag', text: 'x' }] }), context()).line,
    ).toBe('Part of KAN-9')
  })

  it('one that waits is the question, with its short answers; the advice is the filled one', () => {
    const t = card('t1', 'in_progress', 1, { open_questions: 1, assignee: 'be' })
    const row = ticketRow(t, context({ asks: new Map([['t1', [ask(['7 days', '30 days'])]]]) }))
    expect(row).toMatchObject({
      kind: 1,
      line: 'How long do both keys work?',
      nowTone: 'attention',
      at: 5000,
      hasAt: true,
      a0: '7 days',
      a1: '30 days',
      hasA2: false,
      k0: 'secondary',
      k1: 'primary',
      free: true,
      opens: false,
    })
    // On its way: that button turns, the others wait.
    expect(
      ticketRow(
        t,
        context({ asks: new Map([['t1', [ask(['7 days', '30 days'])]]]), sending: new Map([['q1', '7 days']]) }),
      ),
    ).toMatchObject({ l0: true, l1: false, free: false })
    // Too many, too long, or words: the ticket asks it.
    for (const options of [['a', 'b', 'c', 'd'], ['A very long answer that fits no button', 'b'], []])
      expect(ticketRow(t, context({ asks: new Map([['t1', [ask(options)]]]) }))).toMatchObject({
        opens: true,
        hasA0: false,
      })
    // The words of the question didn't come: it still says that it waits.
    expect(ticketRow(t, context())).toMatchObject({ kind: 1, line: WAITS, opens: true })
  })

  it('is kept while what it shows stays, and forgotten with its ticket', () => {
    const rowOf = createRowCache()
    const base = {}
    const a = card('a', 'todo', 1)
    const first = rowOf(a, context(), base)
    expect(rowOf(a, context(), base)).toBe(first)
    expect(rowOf(a, context({ chosen: new Set(['a']) }), base)).not.toBe(first)
    // A window that gets narrow gives it its buttons.
    expect(rowOf(a, context({ acts: true }), base)).not.toBe(rowOf(a, context(), base))
    rowOf(card('b', 'todo', 2), context(), base)
    expect(rowOf.size()).toBe(2)
    rowOf.prune(new Set(['a']))
    expect(rowOf.size()).toBe(1)
  })
})

describe('the sentence of a ticket', () => {
  const say = (fields: Parameters<typeof ticket>[0], still = false) =>
    stateSentence(ticket(fields), COLUMNS, names, still, 20_727)

  it('says its state, whose it is, and only where it belongs', () => {
    expect(
      read(say({ status: 'in_review', assignee: 'be', priority: 'high', project_id: 'p1', release_id: 'r1' })),
    ).toBe('In review with Backend Engineer, high priority, of Webhooks v2, in release Phase 2.')
    expect(read(say({ status: 'todo', priority: '' }))).toBe('To do with nobody yet, no priority.')
    expect(read(say({ status: 'todo', assignee: 'user', project_id: 'gone' }))).toBe(
      'To do with you, medium priority, of a project that is gone.',
    )
  })

  it('is words alone when the ticket can’t change', () => {
    expect(say({}).some((p) => typeof p !== 'string')).toBe(true)
    expect(say({}, true).every((p) => typeof p === 'string')).toBe(true)
  })
})
