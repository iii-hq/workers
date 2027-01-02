import { expect, it } from 'vitest'
import type { QueuedMessagePreview } from '@/lib/backend/types'
import type { UserMessage } from '@/types/chat'
import {
  canGoNow,
  editableRows,
  editsInPlace,
  heldRows,
  orderAfterMove,
  orderAfterRead,
  queuedStripRows,
  runsOn,
  sentNowNotice,
} from './held-queue'

const server = (id: string, held?: true): QueuedMessagePreview => ({
  id,
  text: id,
  queuedAt: 1,
  held,
})
const draft = (id: string): UserMessage => ({
  id,
  role: 'user',
  content: id,
  createdAt: 1,
})
const ids = (rows: { id: string }[]) => rows.map((row) => row.id)

it('an idle chat keeps the held rows, and those released but not taken', () => {
  const rows = [server('a', true), server('b'), server('c')]
  expect(ids(heldRows(rows))).toEqual(['a'])
  expect(ids(heldRows(rows, [server('b', true)]))).toEqual(['a', 'b'])
  // Behind an open question, or between two turns: not sent.
  const later = { ...server('d'), afterTurn: true }
  expect(ids(heldRows([later, server('e')]))).toEqual(['d'])
  // Nothing dropped: the same list, so nothing renders again.
  const held = [server('a', true)]
  expect(heldRows(held)).toBe(held)
})

it('the strip shows the drafts of this tab first, each row once', () => {
  const rows = [server('other'), server('mine'), server('arrived')]
  expect(
    ids(queuedStripRows([draft('mine')], rows, [draft('arrived')], [])),
  ).toEqual(['mine', 'other'])
})

it('in the order of the queue, what is written now comes last', () => {
  const rows = [server('a', true), server('b', true)]
  expect(
    queuedStripRows([draft('new'), draft('b')], rows, [], ['a', 'b']),
  ).toEqual([
    { id: 'a', text: 'a', held: true },
    { id: 'b', text: 'b', held: true },
    { id: 'new', text: 'new' },
  ])
})

it('a row keeps its place while others are delivered', () => {
  expect(orderAfterRead([], [server('a')])).toEqual([])
  const order = orderAfterRead([], [server('a', true), server('b', true)])
  expect(order).toEqual(['a', 'b'])
  expect(orderAfterRead(order, [server('b'), server('new')])).toEqual([
    'a',
    'b',
    'new',
  ])
  // Moved while held.
  expect(orderAfterRead(order, [server('b', true), server('a', true)])).toEqual(
    ['b', 'a'],
  )
})

it('an order arranged here gives way to the one the queue has', () => {
  const read = [server('b'), server('a')]
  expect(orderAfterMove([], read, ['a', 'b'])).toEqual([])
  expect(orderAfterMove(['a', 'b'], read, ['a', 'b'])).toEqual(['b', 'a'])
  // Delivered and not in the chat yet, and one that is gone.
  expect(
    orderAfterMove(['x', 'a', 'gone', 'b'], read, ['x', 'a', 'b']),
  ).toEqual(['x', 'b', 'a'])
})

// Prevents: a strip that shows a message behind the `/clear` it stands before,
// and so in the wrong session.
it('a `/clear` puts the rows in the order of the queue, held or not', () => {
  const rows = [server('a'), { ...server('clear'), text: '/clear' }]
  expect(orderAfterRead([], rows)).toEqual(['a', 'clear'])
})

it.each([
  ['words only', 'plums', 'red plums', true],
  ['emptied', 'plums', '', false],
  ['a skill before', '/skill:cook plums', 'plums', false],
  ['a skill now', 'plums', '/skill:cook plums', false],
  ['a mention now', 'plums', 'plums #file(a.md)', false],
])('saves an edit in place: %s', (_name, content, text, expected) => {
  expect(editsInPlace({ content }, { text, attachments: [] })).toBe(expected)
  expect(editsInPlace({ content }, { text, attachments: [{}] })).toBe(false)
})

it('drafts can be edited, and held rows that are text alone', () => {
  const stored = [
    { ...server('a', true), plain: true },
    { ...server('file', true), plain: false },
    { ...server('skill', true), plain: true, text: '/skill:plan it' },
    { ...server('waits'), plain: true },
    { ...server('clear', true), plain: true, text: '/clear' },
    server('mine', true),
  ]
  const strip = queuedStripRows([draft('mine')], stored, [], ids(stored))
  expect(editableRows(strip, [draft('mine')], stored, false)).toEqual([
    { id: 'a', text: 'a', attachments: [] },
    { id: 'mine', text: 'mine', attachments: [] },
  ])
})

it('takes in one that waits behind a question, not one a turn may take', () => {
  const waits = [{ ...server('a'), plain: true, afterTurn: true }]
  const strip = [{ id: 'a', text: 'a' }]
  expect(editableRows(strip, [], waits, true)).toHaveLength(1)
  expect(editableRows(strip, [], waits, false)).toEqual([])
})

it.each([
  ['one that waits, in iii', { afterTurn: true }, true, 'iii', true],
  ['one behind an open question', { afterTurn: true }, false, 'iii', true],
  ['a paused one while nothing runs', { held: true }, false, 'waits', true],
  // It joins at the next step by itself.
  ['one that joins, in iii', {}, true, 'iii', false],
  ['one another harness turned away', {}, true, 'steers', true],
  ['one no turn there can take', { held: true }, true, 'waits', false],
  ['words said aloud there', { aloud: true }, true, 'steers', false],
  ['one about to start by itself', {}, false, 'steers', false],
] as const)(
  'offers Send now for %s: %o',
  (_name, more, running, harness, expected) => {
    expect(canGoNow({ ...server('a'), ...more }, running, harness)).toBe(
      expected,
    )
  },
)

it('says what Send now did only when it is not what the button says', () => {
  for (const sent of ['joined', 'started', 'held'] as const) {
    expect(sentNowNotice(sent)).toBeNull()
  }
  expect(sentNowNotice('next')).toContain('goes first')
  expect(sentNowNotice('unconfirmed')).toContain('stays paused')
  // A lost answer claims neither.
  expect(sentNowNotice(null)).toContain('could not tell')
})

it('names the model of a waiting message as the picker does', () => {
  const options = [
    { id: 'openai::gpt-6-astra', label: 'gpt-6-astra (preview)' },
  ]
  const name = (model?: string, effort?: string | null) =>
    runsOn({ model, effort }, options)
  expect(name('openai::gpt-6-astra')).toBe('GPT-6 Astra')
  expect(name('openai::gpt-6-astra', 'high')).toBe('GPT-6 Astra · High')
  expect(name('openai::gpt-6-astra', null)).toBe('GPT-6 Astra')
  expect(name('gpt-6-astra')).toBe('GPT-6 Astra')
  expect(name('acp::some-model', 'low')).toBe('some-model · Low')
  expect(name()).toBeUndefined()
  expect(runsOn(undefined, options)).toBeUndefined()
})
