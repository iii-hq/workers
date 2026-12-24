/**
 * The words on the row of a `kanban::*` call: which ticket, project or release it was and what became of it, with
 * a link to its page. Read loosely: the arguments may still be streaming in, and a shape nobody knows only costs
 * the words. No React, so the test runs it alone.
 */

import type { FunctionCallMessage, FunctionCallRenderer, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState } from '@iii-dev/console-ui/row-words'
import { convertWords, planWords } from './plan-words'
import {
  columnName,
  count,
  type Fields,
  fields,
  LIST,
  listed,
  plural,
  readable,
  text,
  UPDATE,
  type Words,
} from './words-shared'

// The page ids of `shared.tsx`, repeated so this module loads without the console.
const BOARD_PAGE = 'kanban-board'
const TICKET_PAGE = 'kanban-ticket'

const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])

const ASSIGN: ActionForms = ['assign', 'assigning', 'assigned']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const MOVE: ActionForms = ['move', 'moving', 'moved']
const READ: ActionForms = ['read', 'reading', 'read']

/** A sentence about one ticket. `exists: false`: that the call succeeded does not prove `ref` is there to open. */
function aboutTicket(
  message: FunctionCallMessage,
  forms: ActionForms,
  ref: unknown,
  {
    ticket = {},
    exists = true,
    before = '',
    after = '',
  }: {
    ticket?: Fields
    exists?: boolean
    before?: string
    after?: string
  } = {},
): FunctionCallRowSummary {
  const state = callState(message)
  const name = text(ticket.title) ?? readable(ref) ?? 'a ticket'
  const title = actionTitle(state, forms, `${before}${name}${after}`)
  const id = text(ticket.key) ?? (exists ? text(ref) : undefined)
  return state === 'done' && id && !ticket.deleted_at
    ? { title, link: { text: name, to: { page: TICKET_PAGE, context: { id } } } }
    : { title }
}

const given = (input: Fields, keys: readonly string[]) => keys.some((key) => input[key] != null && input[key] !== false)

// `null` clears these; for any other field it means "leave it".
const CLEARABLE = ['assignee', 'parent', 'project', 'release']

function updated(message: FunctionCallMessage, input: Fields, ticket: Fields): Words {
  const changed = Object.keys(input).filter(
    (key) =>
      !['id', 'actor', 'compact'].includes(key) &&
      !key.startsWith('_') &&
      input[key] !== undefined &&
      (input[key] !== null || CLEARABLE.includes(key)),
  )
  const only = changed.length === 1 ? changed[0] : undefined
  const status = text(input.status)
  if (only === 'status' && status)
    return aboutTicket(message, MOVE, input.id, { ticket, after: ` to ${columnName(status)}` })
  if (only === 'assignee') {
    const assignee = text(input.assignee)
    return assignee
      ? aboutTicket(message, ASSIGN, input.id, { ticket, after: ` to ${assignee === 'user' ? 'a person' : assignee}` })
      : aboutTicket(message, ['unassign', 'unassigning', 'unassigned'], input.id, { ticket })
  }
  // Moving a ticket can start an agent or close the work: never leave it out.
  return aboutTicket(message, UPDATE, input.id, {
    ticket,
    after: status ? `, status ${columnName(status)}` : '',
  })
}

function lookedUp(message: FunctionCallMessage, input: Fields, output: Fields): Words {
  const keys = list(input.keys)
  const found = list(output.tickets).map(fields)
  const missing = list(output.missing).flatMap((key) => text(key) ?? [])
  if (callState(message) !== 'done' || !Array.isArray(output.tickets))
    return keys.length === 1
      ? aboutTicket(message, LOOK_UP, keys[0], { exists: false })
      : { title: actionTitle(callState(message), LOOK_UP, 'tickets') }
  if (found.length === 0)
    return { title: missing.length === 1 ? `Found no ticket ${missing[0]}` : 'Found none of the tickets' }
  const words =
    found.length === 1
      ? aboutTicket(message, LOOK_UP, undefined, { ticket: found[0] })
      : { title: actionTitle('done', LOOK_UP, plural(found.length, 'ticket')) }
  return missing.length > 0 ? { ...words, subtitle: `Found no ${missing.join(', ')}` } : words
}

function ticketWords(message: FunctionCallMessage, input: Fields, output: Fields): Words {
  const done = callState(message) === 'done'
  switch (message.functionId) {
    case 'kanban::ticket::create':
      return text(input.title)
        ? aboutTicket(message, ['create', 'creating', 'created'], input.title, {
            ticket: output,
            // The title is no address: only the answer has one.
            exists: false,
            before: 'the ticket ',
          })
        : null
    case 'kanban::ticket::get':
      return aboutTicket(message, READ, input.id, { ticket: output })
    case 'kanban::ticket::update':
      return updated(message, input, output)
    case 'kanban::ticket::move': {
      const status = text(output.status) ?? text(input.status)
      return aboutTicket(message, MOVE, input.id, {
        ticket: output,
        after: status ? ` to ${columnName(status)}` : '',
      })
    }
    case 'kanban::ticket::delete': {
      // Its page would only show what was thrown away.
      const { title } = aboutTicket(message, ['delete', 'deleting', 'deleted'], input.id, { ticket: output })
      return { title }
    }
    case 'kanban::ticket::restore':
      return aboutTicket(message, ['restore', 'restoring', 'restored'], input.id, { ticket: output })
    case 'kanban::ticket::lookup':
      return lookedUp(message, input, output)
    case 'kanban::ticket::links':
      return aboutTicket(message, LOOK_UP, input.id, { before: 'the tickets linked to ' })
    case 'kanban::ticket::list': {
      const status = text(input.status)
      return listed(message, 'ticket', count(output.tickets), {
        total: output.total,
        where: status ? ` in ${columnName(status)}` : '',
        filtered: given(input, ['assignee', 'updated_since', 'parent_id', 'project_id', 'release_id']),
      })
    }
    case 'kanban::comment::create':
      return aboutTicket(message, ['comment on', 'commenting on', 'commented on'], input.ticket_id, {
        ticket: fields(output.ticket),
      })
    case 'kanban::comment::list': {
      const comments = count(output.comments)
      if (!done || comments === undefined)
        return aboutTicket(message, READ, input.ticket_id, { exists: false, before: 'the comments on ' })
      if (comments > 0)
        return aboutTicket(message, READ, input.ticket_id, { before: `${plural(comments, 'comment')} on ` })
      // An unknown ticket is answered the same way, so no link.
      const filtered = given(input, ['author', 'exclude_author', 'parent_id', 'root_only', 'since'])
      return { title: `Found no ${filtered ? 'matching ' : ''}comments on ${readable(input.ticket_id) ?? 'a ticket'}` }
    }
    case 'kanban::activity::list': {
      if (!text(input.ticket_id)) return { title: actionTitle(callState(message), READ, "the board's history") }
      const entries = count(output.activity)
      return done && entries === 0
        ? { title: `Found no matching history of ${readable(input.ticket_id) ?? 'a ticket'}` }
        : aboutTicket(message, READ, input.ticket_id, { exists: (entries ?? 0) > 0, before: 'the history of ' })
    }
    case 'kanban::question::answer': {
      const forms: ActionForms =
        input.dismissed === true ? ['dismiss', 'dismissing', 'dismissed'] : ['answer', 'answering', 'answered']
      const words = aboutTicket(message, forms, input.ticket_id, { before: 'a question on ' })
      return done && output.outcome === 'not_delivered'
        ? { ...words, subtitle: 'It did not reach the chat that asked', failed: true }
        : words
    }
    case 'kanban::question::record':
      return aboutTicket(message, ['note', 'noting', 'noted'], input.ticket_id, { before: 'a decision on ' })
    default:
      return null
  }
}

export function kanbanRowSummary(message: FunctionCallMessage): Words {
  const input = fields(unwrapEnvelope(message.input))
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  if (message.functionId.startsWith('kanban::project::')) return planWords(message, 'project', input, output)
  if (message.functionId.startsWith('kanban::release::')) return planWords(message, 'release', input, output)
  switch (message.functionId) {
    case 'kanban::board::get': {
      const title = actionTitle(state, READ, 'the board')
      return state === 'done' ? { title, link: { text: 'the board', to: { page: BOARD_PAGE } } } : { title }
    }
    case 'kanban::config::info':
      return { title: actionTitle(state, LOOK_UP, "the board's settings") }
    case 'kanban::agent::list': {
      // It answers "unavailable" when it could not ask for them.
      const reason = output.source === 'unavailable' ? text(output.error) : undefined
      return state === 'done' && reason
        ? { title: actionTitle('failed', LIST, 'agents'), subtitle: reason, failed: true }
        : listed(message, 'agent', count(output.agents))
    }
    case 'kanban::question::list': {
      const kind = input.state === 'open' || input.state === 'answered' ? `${input.state} ` : ''
      const filtered = given(input, ['project', 'release', 'cursor']) || (!kind && given(input, ['state']))
      return listed(message, `${kind}question`, count(output.questions), { filtered })
    }
    case 'kanban::label::convert':
      return convertWords(message, input, output)
    default:
      return ticketWords(message, input, output)
  }
}

// Calls no card claims. The ticket renderer would draw some of them as a table if it did.
const WORDS_ONLY = [
  'kanban::config::info',
  'kanban::label::convert',
  'kanban::question::answer',
  'kanban::question::list',
  'kanban::question::record',
  'kanban::ticket::links',
  'kanban::ticket::lookup',
]

/** Words for those calls; the console keeps drawing them. */
export function createWordsRenderer(): FunctionCallRenderer {
  return {
    id: 'kanban/page.js#words',
    isMatch: (functionId) => WORDS_ONLY.includes(functionId),
    tryRender: () => null,
    rowSummary: kanbanRowSummary,
  }
}
