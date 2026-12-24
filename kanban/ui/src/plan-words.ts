/** The words on the row of a `kanban::project::*`, `kanban::release::*` or `kanban::label::convert` call. */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { type ActionForms, actionTitle, callState } from '@iii-dev/console-ui/row-words'
import { count, type Fields, fields, listed, plural, readable, text, UPDATE, type Words } from './words-shared'

type Kind = 'project' | 'release'

// The page ids of `shared.tsx`, repeated so this module loads without the console.
const PLAN_PAGE: Record<Kind, string> = { project: 'kanban-projects', release: 'kanban-releases' }

const PLAN_FORMS: Record<string, ActionForms> = {
  create: ['create', 'creating', 'created'],
  update: UPDATE,
  archive: ['archive', 'archiving', 'archived'],
  restore: ['restore', 'restoring', 'restored'],
  ship: ['mark', 'marking', 'marked'],
  reopen: ['reopen', 'reopening', 'reopened'],
  delete: ['delete', 'deleting', 'deleted'],
}

/** `kanban::project::*` and `kanban::release::*`. */
export function planWords(message: FunctionCallMessage, kind: Kind, input: Fields, output: Fields): Words {
  const action = message.functionId.split('::')[2] ?? ''
  if (action === 'list') return listed(message, kind, count(output[`${kind}s`]))
  const forms = PLAN_FORMS[action]
  if (!forms) return null
  const state = callState(message)
  const entity = action === 'ship' ? fields(output.release) : output
  const name = text(entity.name) ?? (action === 'create' ? text(input.name) : readable(input.id))
  if (action === 'create' && !name) return null
  let thing = name ? `the ${kind} ${name}` : `a ${kind}`
  if (action === 'ship') {
    thing += ' as released'
    // Where its open tickets go is part of what a person approves.
    if (state === 'waiting' && 'move_open_to' in input) {
      const target = readable(input.move_open_to)
      thing += target ? ` and move its open tickets to ${target}` : ' and move its open tickets out of it'
    }
  }
  const words: FunctionCallRowSummary = { title: actionTitle(state, forms, thing) }
  const moved = count(output.moved)
  if (action === 'ship' && moved) words.subtitle = `${plural(moved, 'open ticket')} moved out of it`
  const id = text(entity.id)
  if (state === 'done' && name && id) words.link = { text: name, to: { page: PLAN_PAGE[kind], context: { id } } }
  return words
}

export function convertWords(message: FunctionCallMessage, input: Fields, output: Fields): Words {
  const label = text(input.label)
  const kind = input.into
  if (!label || (kind !== 'project' && kind !== 'release')) return null
  const state = callState(message)
  const entity = fields(output.entity)
  const name = text(entity.name) ?? readable(input.id) ?? text(input.name)
  const target = name ? `the ${kind} ${name}` : `a ${kind}`
  if (input.dry_run === true) {
    const change = `what turning the label ${label} into ${target} would change`
    return { title: actionTitle(state, ['check', 'checking', 'checked'], change) }
  }
  // Everything it changes is part of what a person approves.
  const also = [
    input.replace === true && `take its tickets out of any other ${kind}`,
    input.remove_label === true && 'remove the label',
    input.mark_released_if_done === true && 'mark it released if all is done',
  ].filter(Boolean)
  const more = state === 'waiting' && also.length > 0 ? `, and ${also.join(', ')}` : ''
  const words: FunctionCallRowSummary = {
    title: actionTitle(state, ['turn', 'turning', 'turned'], `the label ${label} into ${target}${more}`),
  }
  const changed = count(output.tickets)
  if (state === 'done' && changed !== undefined)
    words.subtitle = changed === 0 ? 'No ticket changed' : `${plural(changed, 'ticket')} changed`
  const id = text(entity.id)
  // The whole phrase: a label often has the name of what it became.
  if (state === 'done' && name && id) words.link = { text: target, to: { page: PLAN_PAGE[kind], context: { id } } }
  return words
}
