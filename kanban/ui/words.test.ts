// Outside `src` on purpose: vitest is no dependency of this package yet, and `tsc` would miss its types there.
import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { createWordsRenderer, kanbanRowSummary } from './src/words'

const ok = (details: unknown) => ({ content: [{ type: 'text', text: '…' }], details })
const denied = { error: { details: { status: 'denied', denied_by: 'user' } } }
/** A result the page has not loaded. */
const unread = { content: [], details: null }

const words = (id: string, input: unknown, output?: unknown, extra: Partial<FunctionCallMessage> = {}) =>
  kanbanRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `kanban::${id}`,
    input,
    output,
    createdAt: 0,
    ...extra,
  })

const UUID = '7d3c0f3e-51a4-4f0e-9c55-0123456789ab'
const ticket = { id: UUID, key: 'KAN-12', title: 'Ship it', status: 'done', deleted_at: null }
const opens = (text: string, page: string, id: string) => ({ text, to: { page, context: { id } } })
const ship = opens('Ship it', 'kanban-ticket', 'KAN-12')
const byKey = opens('KAN-12', 'kanban-ticket', 'KAN-12')

describe('a ticket', () => {
  const move = { id: 'KAN-12', status: 'done' }

  it('says where it moved, in the tense of the call', () => {
    expect(words('ticket::move', move, ok(ticket))).toEqual({ title: 'Moved Ship it to Done', link: ship })
    expect(words('ticket::move', move, undefined, { running: true })).toEqual({ title: 'Moving KAN-12 to Done' })
    expect(words('ticket::move', move, { error: 'no' })).toEqual({ title: 'Failed to move KAN-12 to Done' })
    expect(words('ticket::move', move, denied)).toEqual({ title: 'Declined to move KAN-12 to Done' })
    expect(words('ticket::move', move, unread)).toEqual({ title: 'Moved KAN-12 to Done', link: byKey })
  })

  it.each([
    ['ticket::create', { title: 'Ship it' }, ticket, 'Created the ticket Ship it', ship],
    ['ticket::get', { id: 'kan-12' }, ticket, 'Read Ship it', ship],
    ['ticket::update', { id: 'KAN-12', status: 'in_review' }, ticket, 'Moved Ship it to In review', ship],
    ['ticket::update', { id: 'KAN-12', assignee: 'tech-lead' }, ticket, 'Assigned Ship it to tech-lead', ship],
    ['ticket::update', { id: 'KAN-12', assignee: null }, ticket, 'Unassigned Ship it', ship],
    ['ticket::update', { id: 'KAN-12', title: 'Ship it', labels: null }, ticket, 'Updated Ship it', ship],
    ['ticket::update', { id: 'KAN-12', title: 'x', status: 'done' }, ticket, 'Updated Ship it, status Done', ship],
    ['ticket::delete', { id: UUID }, { ...ticket, deleted_at: 'now' }, 'Deleted Ship it', undefined],
    ['ticket::restore', { id: 'KAN-12' }, ticket, 'Restored Ship it', ship],
    ['comment::create', { ticket_id: 'KAN-12' }, { comment: {}, ticket }, 'Commented on Ship it', ship],
    ['comment::list', { ticket_id: 'KAN-12' }, { comments: [{}] }, 'Read 1 comment on KAN-12', byKey],
    // Also the answer for a ticket that is not there.
    ['comment::list', { ticket_id: 'KAN-12' }, { comments: [] }, 'Found no comments on KAN-12', undefined],
    ['question::record', { ticket_id: 'KAN-12' }, {}, 'Noted a decision on KAN-12', byKey],
  ])('%s %j', (id, input, output, title, link) => {
    expect(words(id, input, ok(output))).toEqual(link ? { title, link } : { title })
  })

  it('names what would be deleted, and never by an internal id', () => {
    const waiting = { pendingApproval: true }
    expect(words('ticket::delete', { id: 'KAN-12' }, undefined, waiting)?.title).toBe('Delete KAN-12')
    expect(words('ticket::delete', { id: UUID }, undefined, waiting)?.title).toBe('Delete a ticket')
  })

  it('an answer that never reached the chat failed', () => {
    const input = { ticket_id: 'KAN-12', comment_id: 'c', user: 'user' }
    expect(words('question::answer', input, ok({ outcome: 'not_delivered' }))).toEqual({
      title: 'Answered a question on KAN-12',
      subtitle: 'It did not reach the chat that asked',
      failed: true,
      link: byKey,
    })
  })
})

describe('several', () => {
  it.each([
    ['ticket::list', {}, { tickets: [ticket], total: 1 }, 'Listed 1 ticket'],
    ['ticket::list', { status: 'todo', limit: 1 }, { tickets: [ticket], total: 40 }, 'Listed 1 of 40 tickets in Todo'],
    ['ticket::list', { assignee: 'x' }, { tickets: [], total: 0 }, 'Found no matching tickets'],
    ['ticket::list', {}, { result_capped: {} }, 'Listed tickets'],
    ['project::list', {}, { projects: [{}, {}] }, 'Listed 2 projects'],
    ['question::list', { state: 'open' }, { questions: [] }, 'Found no open questions'],
    ['ticket::lookup', { keys: ['KAN-9'] }, { tickets: [], missing: ['KAN-9'] }, 'Found no ticket KAN-9'],
  ])('%s %j', (id, input, output, title) => {
    expect(words(id, input, ok(output))).toEqual({ title })
  })

  it('a lookup says which it did not find', () => {
    const output = ok({ tickets: [ticket], missing: ['KAN-9'] })
    expect(words('ticket::lookup', { keys: ['KAN-12', 'KAN-9'] }, output)).toEqual({
      title: 'Looked up Ship it',
      subtitle: 'Found no KAN-9',
      link: ship,
    })
  })

  it('agents that could not be asked for failed', () => {
    const output = ok({ source: 'unavailable', agents: [], error: 'timed out' })
    expect(words('agent::list', {}, output)).toEqual({
      title: 'Failed to list agents',
      subtitle: 'timed out',
      failed: true,
    })
  })
})

describe('projects and releases', () => {
  const release = { id: 'r1', name: '1.2' }

  it('says what was released and what happened to the rest', () => {
    const input = { id: '1.2', move_open_to: '1.3' }
    expect(words('release::ship', input, undefined, { pendingApproval: true })?.title).toBe(
      'Mark the release 1.2 as released and move its open tickets to 1.3',
    )
    expect(words('release::ship', input, ok({ release, moved: [ticket] }))).toEqual({
      title: 'Marked the release 1.2 as released',
      subtitle: '1 open ticket moved out of it',
      link: opens('1.2', 'kanban-releases', 'r1'),
    })
  })

  it('opens a project, not a deleted release', () => {
    expect(words('project::create', { name: 'Storage' }, ok({ id: 'p1', name: 'Storage' }))).toEqual({
      title: 'Created the project Storage',
      link: opens('Storage', 'kanban-projects', 'p1'),
    })
    expect(words('release::delete', { id: '1.2' }, ok({ deleted: true }))).toEqual({ title: 'Deleted the release 1.2' })
  })

  it('a trial run of a conversion changed nothing', () => {
    const input = { label: '1.2', into: 'release' }
    expect(words('label::convert', { ...input, dry_run: true }, ok({ entity: null, tickets: [] }))).toEqual({
      title: 'Checked what turning the label 1.2 into a release would change',
    })
    expect(words('label::convert', input, ok({ entity: release, tickets: [ticket] }))).toEqual({
      title: 'Turned the label 1.2 into the release 1.2',
      subtitle: '1 ticket changed',
      link: opens('the release 1.2', 'kanban-releases', 'r1'),
    })
  })
})

it('has no words without the thing, and never throws', () => {
  expect(words('ticket::create', undefined)).toBeNull()
  expect(words('project::create', {})).toBeNull()
  expect(words('label::convert', { into: 'release' })).toBeNull()
  expect(words('something::new', {}, ok({}))).toBeNull()
  expect(words('ticket::move', 'nonsense', ok([1]))).toEqual({ title: 'Moved a ticket' })
})

it('opens the board, and draws nothing itself', () => {
  expect(words('board::get', {}, ok({}))).toEqual({
    title: 'Read the board',
    link: { text: 'the board', to: { page: 'kanban-board' } },
  })
  const renderer = createWordsRenderer()
  expect(renderer.isMatch('kanban::ticket::lookup')).toBe(true)
  // The cards' renderer has this one.
  expect(renderer.isMatch('kanban::ticket::move')).toBe(false)
})
