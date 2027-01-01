/**
 * An open ticket and its questions, as pure rules: following the events it
 * hears without reading it again, the conversation they make, the questions
 * and what answers them, and the checklist read out of a description.
 */
import { describe, expect, it } from 'vitest'
import { conversation, type Who } from '../src/activity'
import type { Ask, ChangeEvent, OpenAsk, Outcome, Ticket } from '../src/api'
import {
  answersOf,
  applyAsk,
  endWords,
  headline,
  isOwn,
  lead,
  plainAnswer,
  quickAnswers,
  refusal,
  sharesOf,
  wholeAnswer,
} from '../src/asks'
import { doneMeans } from '../src/checklist'
import { type Around, follow } from '../src/follow'
import { stagesOf } from '../src/stages'
import { at, BOARD, COLUMNS, card, comment, entry, said, ticket } from './pure'

const around: Around = {
  done: 'done',
  canceled: 'canceled',
  stages: stagesOf(BOARD),
  card: (id) => (id === 'p' ? card('p', 'todo', 1) : undefined),
}

/** An event carries the card alone, never the ticket's words. */
function event(name: string, t: Ticket, fields: Partial<ChangeEvent> = {}): ChangeEvent {
  const { description, created_by, parent, children, progress, comments, activity, activity_total, ...rest } = t
  const { waited_by, waited_more, ...summary } = rest
  return { event: name, ticket: summary, comment: null, activity: null, from: null, at: t.updated_at, ...fields }
}

const ask = (options: string[] = ['7 days', '30 days'], question = 'How long?'): Ask => ({
  session_id: 's',
  why: '',
  asked_at: 5000,
  items: [
    {
      header: 'Overlap',
      question,
      multi: false,
      free: true,
      options: options.map((label) => ({ label, description: '', recommended: false })),
    },
  ],
})
const openAsk = (id: string, ticketId = 't1', fields: Partial<OpenAsk> = {}): OpenAsk => ({
  ...ask(),
  id,
  ticket_id: ticketId,
  author: 'be',
  ...fields,
})

describe('an open ticket follows what it hears', () => {
  const start = ticket({ activity: [entry(1, 'ticket.created')], updated_at: at(1) })

  it('takes the next activity with its comment, its fields and its description', () => {
    const c = comment('c2', { created_at: at(2) })
    let now = follow(
      start,
      event('comment.created', { ...start, updated_at: at(2) }, { activity: said(2, c), comment: c }),
      around,
    )
    expect(now.missing).toBe(false)
    expect([now.ticket.comments.map((x) => x.id), now.ticket.activity_total]).toEqual([['c2'], 2])
    const change = entry(3, 'ticket.updated', [{ field: 'description', from: '', to: 'New words' }])
    now = follow(
      now.ticket,
      event('ticket.updated', { ...start, title: 'New', updated_at: at(3) }, { activity: change }),
      around,
    )
    expect(now).toMatchObject({ missing: false, ticket: { title: 'New', description: 'New words', activity_total: 3 } })
    // The comments stay: an event's card carries none.
    expect(now.ticket.comments).toHaveLength(1)
  })

  it('a gap in the numbers, or an event that says too little, asks for a read and shows what it has', () => {
    const later = { ...start, status: 'done', updated_at: at(9) }
    expect(follow(start, event('ticket.moved', later, { activity: entry(4, 'ticket.moved') }), around)).toMatchObject({
      missing: true,
      ticket: { status: 'done' },
    })
    expect(follow(start, event('ticket.moved', later), around).missing).toBe(true)
    expect(follow(start, event('comment.created', later, { activity: said(2, comment('c2')) }), around).missing).toBe(
      true,
    )
    const long = entry(2, 'ticket.updated', [{ field: 'description', from: null, to: null }])
    expect(follow(start, event('ticket.updated', later, { activity: long }), around).missing).toBe(true)
  })

  it('heard twice, or after the read that held it: nothing', () => {
    const c = comment('c2', { created_at: at(2) })
    const e = event('comment.created', { ...start, updated_at: at(2) }, { activity: said(2, c), comment: c })
    const once = follow(start, e, around).ticket
    const twice = follow(once, e, around)
    expect(twice.missing).toBe(false)
    expect(twice.ticket.comments).toHaveLength(1)
    expect(follow(once, event('ticket.moved', { ...start, status: 'done', updated_at: at(1) }), around).ticket).toBe(
      once,
    )
  })

  it('its subtasks and its parent change with their own events', () => {
    const child = (id: string, status: string, fields = {}) => ({
      ...ticket(),
      ...card(id, status, 1, { parent_id: 't1', ...fields }),
    })
    let t = follow(start, event('ticket.created', child('t3', 'todo')), around).ticket
    t = follow(t, event('ticket.created', child('t2', 'done')), around).ticket
    expect([t.children.map((c) => c.key), t.progress]).toEqual([['KAN-2', 'KAN-3'], { done: 1, total: 2 }])
    // Canceled doesn't count; one that was detached or deleted leaves.
    t = follow(t, event('ticket.moved', child('t3', 'canceled')), around).ticket
    expect(t.progress).toEqual({ done: 1, total: 1 })
    t = follow(t, event('ticket.updated', child('t3', 'canceled', { parent_id: null })), around).ticket
    t = follow(t, event('ticket.deleted', child('t2', 'done', { deleted_at: at(9) })), around).ticket
    expect([t.children, t.progress]).toEqual([[], { done: 0, total: 0 }])
    const other = follow(t, event('ticket.moved', child('t8', 'done', { parent_id: 'someone else' })), around).ticket
    expect(other).toBe(t)
  })

  it('a parent the app holds is named at once; another has to be read', () => {
    const to = (parent: string) =>
      follow(
        start,
        event(
          'ticket.updated',
          { ...start, parent_id: parent, updated_at: at(2) },
          {
            activity: entry(2, 'ticket.updated', [{ field: 'parent', from: null, to: 'KAN-9' }]),
          },
        ),
        around,
      )
    expect(to('p')).toMatchObject({ missing: false, ticket: { parent: { id: 'p' } } })
    expect(to('unknown')).toMatchObject({ missing: true, ticket: { parent: null } })
  })
})

describe('the conversation', () => {
  const who: Who = {
    name: (id) => (id === 'user' ? 'You' : 'Tech Lead'),
    hue: () => 'purple',
    person: () => false,
    asker: () => 'Backend Engineer',
  }
  const talk = (t: Ticket, unfolded: string[] = []) => conversation(t, COLUMNS, who, true, new Set(unfolded))

  it('threads replies under their root and folds what changed between them', () => {
    const t = ticket({
      comments: [
        comment('c1', { created_at: at(2) }),
        comment('c2', { author: 'user', created_at: at(3) }),
        comment('r1', { parent_id: 'c1', author: 'user', created_at: at(4) }),
      ],
      activity: [
        entry(1, 'ticket.created', [{ field: 'status', from: null, to: 'todo' }]),
        entry(2, 'comment.created', [], { comment_id: 'c1' }),
        entry(3, 'comment.created', [], { comment_id: 'c2' }),
        entry(4, 'comment.created', [], { comment_id: 'r1' }),
        entry(5, 'subtask.added', [{ field: 'subtask', from: null, to: 'KAN-2' }]),
        entry(6, 'subtask.added', [{ field: 'subtask', from: null, to: 'KAN-3' }]),
        entry(7, 'ticket.updated', [
          { field: 'labels', from: ['a'], to: ['a', 'b'] },
          { field: 'assignee', from: null, to: 'tech-lead' },
        ]),
      ],
    })
    expect(talk(t).map((r) => [r.key, r.isReply, r.text])).toEqual([
      ['a:e1', false, 'Tech Lead created this in To do'],
      ['c:c1', false, 'c1'],
      ['c:r1', true, 'r1'],
      ['c:c2', false, 'c2'],
      ['r:e5', false, '2 changes. Tech Lead added the label b, assigned this to Tech Lead'],
    ])
    expect(
      talk(t, ['e5'])
        .slice(4)
        .map((r) => r.text),
    ).toEqual([
      '2 changes',
      'Tech Lead added 2 subtasks, KAN-2 to KAN-3',
      'Tech Lead added the label b, assigned this to Tech Lead',
    ])
    expect(talk(t)[2]).toMatchObject({ root: 'c1', comment: 'r1', who: 'You', icon: 'user-round', hue: 'none' })
  })

  it('a question is said plainly, and how it ended by who ended it', () => {
    const closed = (outcome: string, text: string, author: string) => {
      const q = comment('q', {
        question: ask(undefined, 'How long do both keys work? Longer is safer.'),
        body: '⛔ Needs you',
      })
      const a = comment('a', { parent_id: 'q', author, answer: { text, outcome: outcome as never } })
      return talk(ticket({ comments: [q, a] })).map((r) => [r.who, r.text])
    }
    expect(closed('answered', 'Overlap: 30 days', 'user')).toEqual([
      ['Backend Engineer', '**How long do both keys work?**\n\nLonger is safer.'],
      ['You', '30 days'],
    ])
    expect(closed('withdrawn', '', 'harness')[1]).toEqual(['Backend Engineer', 'The question was taken back'])
    expect(closed('expired_default', '', 'harness')[1]).toEqual([
      'Backend Engineer',
      'Nobody answered in time, so it went on by itself',
    ])
    expect(closed('dismissed', '', 'user')[1]).toEqual(['You', 'You let it decide'])
    // Words with lines keep them here; on one line, where there is one.
    const long = 'First step: this\n\n- one\n- two\n\n```\n  code\n```'
    expect(closed('answered', `Overlap: ${long}`, 'user')[1]).toEqual(['You', long])
    expect(endWords({ text: 'Overlap: a\n\nb', outcome: 'answered' }, 'You')).toBe('You answered: Overlap: a; b')
  })

  it('several answers are a paragraph each', () => {
    const [first] = ask().items
    const items = ['One', 'Two', 'Three'].map((header) => ({ ...first, header }))
    expect(wholeAnswer('One: a\nTwo: b\nOne: again\nThree: (skipped)', items)).toBe(
      'One: a\n\nTwo: b\nOne: again\n\nThree: (skipped)',
    )
    expect(wholeAnswer('Said in the Chat\nin two lines', [])).toBe('Said in the Chat\nin two lines')
  })

  it('nothing said, a bad date, an activity nobody knows: still rows', () => {
    expect(talk(ticket())).toEqual([])
    const odd = ticket({ activity: [entry(1, 'ticket.sung', [], { at: 'soon' })] })
    expect(talk(odd)[0]).toMatchObject({ text: 'Tech Lead ticket.sung', at: null, hasAt: false })
  })
})

describe('questions', () => {
  it('a card answers one question with up to three short options', () => {
    const quick = (options: string[]) => quickAnswers({ ...openAsk('q'), ...ask(options) })?.map((o) => o.label) ?? null
    expect(quick(['7 days', '30 days', '90 days'])).toEqual(['7 days', '30 days', '90 days'])
    expect(quick(['Yes, and tell the receivers'])).toHaveLength(1)
    expect(quick(['a', 'b', 'c', 'd'])).toBeNull()
    expect(quick([])).toBeNull()
    expect(quick(['Keep both for a month', 'Drop the old one'])).toBeNull()
    expect(quick(['Same', 'Same'])).toBeNull()
    const two = openAsk('q', 't1', { items: [...ask().items, ...ask().items] })
    expect([quickAnswers(two), headline(two)]).toEqual([null, 'How long? And 1 more'])
    expect(quickAnswers(openAsk('q', 't1', { items: [{ ...ask().items[0], multi: true }] }))).toBeNull()
    expect(quickAnswers(openAsk('q', 't1', { items: [] }))).toBeNull()
  })

  it('answers share a card alike, by their words when one needs more, and are left to the ticket when cut', () => {
    const shares = (labels: string[], width: number) =>
      sharesOf(
        labels.map((label) => ({ label })),
        width,
      )
    expect(shares(['7 days', '30 days', '90 days'], 238)).toEqual([1, 1, 1])
    expect(shares(['Both', 'Only the new one'], 296)).toEqual([1, 1])
    const [both, only] = shares(['Both', 'Only the new one'], 238) as [number, number]
    // 232 dp for the two of them: the long one has room for its words, and so has the other.
    expect((232 * only) / (both + only)).toBeGreaterThan(136)
    expect((232 * both) / (both + only)).toBeGreaterThan(53)
    expect(shares(['Keep both a month', 'Drop the old one'], 238)).toBeNull()
    expect(shares(['Yes, and tell the receivers'], 238)).toEqual([1])
  })

  it('the question and what was said after it', () => {
    expect(lead('How long? A longer time is safer.')).toEqual({ ask: 'How long?', more: 'A longer time is safer.' })
    expect(lead('Pick one\nThe first is cheaper')).toEqual({ ask: 'Pick one', more: 'The first is cheaper' })
    expect(lead('  Is a?b fine?  ')).toEqual({ ask: 'Is a?b fine?', more: '' })
    expect(lead('')).toEqual({ ask: '', more: '' })
  })

  it('what is sent is one answer per question, in order', () => {
    const items = [
      { ...ask().items[0], header: 'One' },
      { ...ask().items[0], header: 'Two', multi: true },
      { ...ask().items[0], header: 'Three' },
    ]
    expect(
      answersOf(items, [
        { options: ['7 days'], other: ' ' },
        { options: ['7 days', '30 days'], other: ' or more ' },
        undefined,
      ]),
    ).toEqual([
      { header: 'One', choice: '7 days' },
      { header: 'Two', choices: ['7 days', '30 days'], other: 'or more' },
      { header: 'Three', skipped: true },
    ])
    // One choice, or words: never both.
    expect(answersOf(items.slice(0, 1), [{ options: ['7 days'], other: 'mine' }])).toEqual([
      { header: 'One', other: 'mine' },
    ])
  })

  it('opens and closes with the events, and says when it needs to read', () => {
    const t = ticket({ open_questions: 1 })
    const q = comment('q1', { question: ask() })
    const asks = applyAsk(new Map(), event('comment.created', t, { comment: q }), new Set())
    expect([...(asks ?? [])].map(([id]) => id)).toEqual(['q1'])
    // Its answer closes it; heard again after that, it stays closed.
    const a = comment('a1', { parent_id: 'q1', answer: { text: 'x', outcome: 'answered' } })
    const none = applyAsk(
      asks ?? new Map(),
      event('comment.created', { ...t, open_questions: 0 }, { comment: a }),
      new Set(),
    )
    expect(none?.size).toBe(0)
    expect(
      applyAsk(new Map(), event('comment.created', { ...t, open_questions: 0 }, { comment: q }), new Set(['q1']))?.size,
    ).toBe(0)
    // A ticket with more than the app knows of.
    expect(applyAsk(new Map(), event('ticket.updated', t), new Set())).toBeNull()
    // Nothing about questions: the same map, so nothing is drawn again.
    const same = new Map([['q9', openAsk('q9', 'other')]])
    expect(applyAsk(same, event('ticket.updated', { ...t, open_questions: 0 }), new Set())).toBe(same)
    expect(
      applyAsk(new Map([['q1', openAsk('q1')]]), event('ticket.deleted', { ...t, deleted_at: at(3) }), new Set())?.size,
    ).toBe(0)
  })

  it('knows its own answer by what was written down of it', () => {
    const item = (header: string, multi = false) => ({ ...ask(['Demo', 'Staging', 'Studio']).items[0], header, multi })
    const items = [item('When'), item('Where', true), item('Why')]
    const answers = answersOf(items, [
      { options: ['Demo'], other: '' },
      { options: ['Studio', 'Demo'], other: ' and mine ' },
      undefined,
    ])
    const got = (text: string, outcome: Outcome = 'answered') => isOwn({ text, outcome }, items, answers)
    // The harness writes the choices in the question's order; the worker, for an agent that is gone, as they were given.
    expect(got('When: Demo\nWhere: Demo, Studio, and mine\nWhy: (skipped)')).toBe(true)
    expect(got('When: Demo\nWhere: Studio, Demo, and mine\nWhy: (skipped)', 'not_delivered')).toBe(true)
    expect(got('When: Staging\nWhere: Demo, Studio, and mine\nWhy: (skipped)')).toBe(false)
    expect(got('When: Demo')).toBe(false)
    expect(got('When: Demo\nWhere: Demo, Studio, and mine\nWhy: (skipped)', 'expired_default')).toBe(false)
    expect(got('When: Demo\nWhere: Demo, Studio, and mine\nWhy: (skipped)', 'unknown')).toBe(false)
    // Let the agent decide.
    expect(isOwn({ text: 'Decide it yourself', outcome: 'dismissed' }, items, null)).toBe(true)
    expect(isOwn({ text: 'Let the agent decide.', outcome: 'not_delivered' }, items, null)).toBe(true)
    expect(isOwn({ text: 'When: Demo', outcome: 'answered' }, items, null)).toBe(false)
  })

  it('refusals and endings are words for a person', () => {
    expect(refusal('question/conflict: already answered by chat')).toBe('It was already answered in the Chat')
    expect(refusal('already answered by expiry')).toBe('It stopped waiting and went on by itself')
    expect(refusal('already answered')).toBe('It was already answered somewhere else')
    expect(refusal('the question was withdrawn by the asker')).toBe('The question was taken back')
    expect(refusal('disk is full')).toBe('disk is full')
    expect(plainAnswer('Overlap: 30 days')).toBe('30 days')
    expect(plainAnswer('One: a\nTwo: b')).toBe('One: a; Two: b')
    expect(endWords({ text: 'Overlap: 30 days', outcome: 'answered' }, 'Someone')).toBe('Someone answered: 30 days')
  })
})

describe('done means', () => {
  it('is the checklist, with the words around it kept', () => {
    expect(doneMeans('Intro.\n\n- [x] One\n- [ ] Two\n  goes on\n\nOutro.')).toEqual({
      criteria: [
        { text: 'One', met: true },
        { text: 'Two goes on', met: false },
      ],
      rest: 'Intro.\n\nOutro.',
    })
  })

  it('prefers the one under a title that names it, whose title goes with it', () => {
    const text = '## Steps\n\n- [ ] Read\n\n## Acceptance criteria\n\n1. [X] Works\n\n## Notes\n\nMore.'
    expect(doneMeans(text)).toEqual({
      criteria: [{ text: 'Works', met: true }],
      rest: '## Steps\n\n- [ ] Read\n\n## Notes\n\nMore.',
    })
    expect(doneMeans('**Done means:**\r\n- [ ] A')).toEqual({ criteria: [{ text: 'A', met: false }], rest: '' })
  })

  it('nothing where there is none: words, a plain list, a list in code, boxes without words', () => {
    for (const text of ['', 'Words', '- one\n- two', '```\n- [ ] not this\n```', '- [ ]\n- [x]   ', 'a [ ] b'])
      expect(doneMeans(text)).toBeNull()
  })

  it('a list shown as code is none, and one under another list is', () => {
    for (const text of [
      'Example:\n\n    - [ ] not this',
      '\t- [ ] not this',
      '- one\n\n      - [ ] not this',
      'Words\n\n    - [ ] a\n    - [ ] b\n\nMore',
    ])
      expect(doneMeans(text)).toBeNull()
    const both = 'Example:\n\n    - [ ] not this\n\n## Done\n\n- [ ] This'
    expect(doneMeans(both)).toEqual({
      criteria: [{ text: 'This', met: false }],
      rest: 'Example:\n\n    - [ ] not this',
    })
    const texts = (text: string) => doneMeans(text)?.criteria.map((c) => c.text)
    expect(texts('- Parent\n    - [ ] a\n      - [x] b')).toEqual(['a', 'b'])
    expect(texts('1. Parent\n\n   - [ ] a\n\n   - [ ] b')).toEqual(['a', 'b'])
    expect(texts('- [ ] a\n    - [ ] b\n\t- [ ] c')).toEqual(['a', 'b', 'c'])
  })

  it('a link that says where it goes under the list still goes there', () => {
    const text =
      '- [ ] Check [docs][D]\n- [x] Read [the plan]\n- [ ] Nothing\n\n[d]: https://a.example\n[the plan]: /plan "Plan"'
    expect(doneMeans(text)).toEqual({
      criteria: [
        { text: 'Check [docs][D]\n\n[d]: https://a.example', met: false },
        { text: 'Read [the plan]\n\n[the plan]: /plan "Plan"', met: true },
        { text: 'Nothing', met: false },
      ],
      rest: '',
    })
    expect(doneMeans(`Before [docs][d].\n\n${text}`)?.rest).toBe(
      'Before [docs][d].\n\n[d]: https://a.example\n[the plan]: /plan "Plan"',
    )
  })

  it('the name of such a link is the same in capitals and with other spaces', () => {
    const text =
      '- [ ] Check [docs][My   ref]\n- [ ] Read [ the\tplan ]\n\n[my ref]: https://a.example\n[The  plan]: /plan'
    expect(doneMeans(text)?.criteria.map((c) => c.text)).toEqual([
      'Check [docs][My   ref]\n\n[my ref]: https://a.example',
      'Read [ the\tplan ]\n\n[The  plan]: /plan',
    ])
  })

  it('a hostile description takes no time', () => {
    const started = performance.now()
    doneMeans(`# ${' '.repeat(50_000)}x\n- [ ] a`)
    doneMeans(`**${'*'.repeat(50_000)}\n- [ ] a`)
    doneMeans(`${'- [ ] a\n'.repeat(5000)}${' '.repeat(50_000)}b`)
    expect(performance.now() - started).toBeLessThan(200)
  })
})
