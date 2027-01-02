/**
 * The words on the row of a `sentinel::*` call. A group of errors is "a
 * problem" here, as in the names of the worker's functions; most calls know
 * it only by its id, which says nothing to a person.
 */

import type { FunctionCallMessage, FunctionCallRenderer, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState, namedFiles } from '@iii-dev/console-ui/row-words'

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined
/** An error's title can be long, and the link needs all of it on the row. */
const short = (value: string) => (value.length > 100 ? `${value.slice(0, 99).trimEnd()}…` : value)

const LIST: ActionForms = ['list', 'listing', 'listed']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const OPEN: ActionForms = ['open', 'opening', 'opened']
const READ: ActionForms = ['read', 'reading', 'read']
const START: ActionForms = ['start', 'starting', 'started']

/** What a call does to one problem, around the words "a problem". */
const ABOUT: Record<string, [ActionForms, before?: string, after?: string]> = {
  'groups::resolve': [['mark', 'marking', 'marked'], '', ' as solved'],
  'groups::ignore': [['ignore', 'ignoring', 'ignored']],
  'groups::unignore': [['bring back', 'bringing back', 'brought back'], '', ' that was ignored'],
  'groups::reopen': [['reopen', 'reopening', 'reopened']],
  'groups::undo': [['take back', 'taking back', 'took back'], 'the last decision on '],
  'groups::history': [READ, 'the history of '],
  'occurrences::list': [LIST, 'the errors of '],
  'diagnoses::list': [LIST, 'the diagnoses of '],
  'diagnosis::record': [['record', 'recording', 'recorded'], 'a diagnosis of '],
}

export function sentinelRowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  const name = message.functionId.replace(/^sentinel::/, '')
  const state = callState(message)
  const done = state === 'done'
  const input = fields(message.input)
  const out = fields(done ? unwrapEnvelope(message.output) : undefined)
  const group = text(input.group_id)
  const say = (forms: ActionForms, thing: string) => ({ title: actionTitle(state, forms, thing) })
  const about = (forms: ActionForms, before = '', after = '', thing = 'a problem'): FunctionCallRowSummary => ({
    ...say(forms, `${before}${thing}${after}`),
    ...(done && group ? { link: { text: thing, to: { page: 'sentinel', context: { group_id: group } } } } : {}),
  })
  const inChat = (summary: { title: string }, shown: string, session: unknown): FunctionCallRowSummary => {
    const id = text(session)
    return id ? { ...summary, link: { text: shown, to: { session: id } } } : summary
  }

  const known = Object.hasOwn(ABOUT, name) ? ABOUT[name] : undefined
  if (known) return group ? about(...known) : null

  switch (name) {
    case 'status':
      return say(['check', 'checking', 'checked'], 'how Sentinel is doing')
    case 'groups::list': {
      const search = text(input.search)
      const worker = text(input.service_name)
      return say(LIST, `problems${worker ? ` of ${worker}` : ''}${search ? ` with “${search}”` : ''}`)
    }
    case 'groups::get': {
      const title = text(fields(out.group).title)
      // The failing app chose these words, so they stand in quotes.
      return group ? about(LOOK_UP, '', '', title && `“${short(title)}”`) : null
    }
    case 'groups::link':
      if (!group) return null
      if (text(input.url)) return about(['link', 'linking', 'linked'], '', ' to its fix')
      // No address takes the link off, unless it is still being written.
      return state === 'running' ? null : about(['remove', 'removing', 'removed'], 'the link to the fix of ')
    case 'evidence::get':
      return out.pruned === true
        ? { title: 'Found nothing kept about an error', subtitle: 'It was removed, or there was no room to keep it' }
        : say(READ, 'what was kept about an error')
    case 'investigate': {
      if (!group) return null
      if (out.existing === true)
        return inChat({ title: 'Found an investigation that already runs' }, 'an investigation', out.session_id)
      return input.mode === 'chat'
        ? inChat(say(OPEN, 'a chat about a problem'), 'a chat', out.session_id)
        : inChat(say(START, 'an investigation of a problem'), 'an investigation', out.session_id)
    }
    case 'investigate_many': {
      const count = Array.isArray(input.group_ids) ? input.group_ids.length : 0
      // The one this `request_id` made before. It may have ended since, or never begun.
      if (out.existing === true)
        return inChat({ title: 'Found the investigation this request already made' }, 'the investigation', out.session_id)
      return count > 1
        ? inChat(say(START, `an investigation of ${count} problems`), 'an investigation', out.session_id)
        : null
    }
    case 'investigations::get': {
      const { session_id, status, awaits_person } = fields(out.investigation)
      const words = inChat(say(LOOK_UP, 'an investigation'), 'an investigation', session_id)
      if (status === 'failed') return { ...words, subtitle: 'It failed', failed: true }
      return awaits_person === true ? { ...words, subtitle: 'It waits for your approval' } : words
    }
    case 'investigations::list':
      return say(LIST, 'investigations')
    case 'investigations::cancel': {
      // One that had ended answers as it is.
      const status = text(out.status)
      return done && status && status !== 'cancelled'
        ? { title: 'Found no running investigation to stop', subtitle: `It is ${status}` }
        : inChat(say(['stop', 'stopping', 'stopped'], 'an investigation'), 'an investigation', out.session_id)
    }
    case 'diagnosis::note': {
      const note = text(input.text)
      return note ? say(['note', 'noting', 'noted'], `“${note}”`) : null
    }
    case 'source::read': {
      const file = namedFiles([input.path])
      return file ? say(READ, file.thing) : null
    }
    case 'trace::get':
      return done && 'trace' in out && out.trace === null
        ? { title: 'Found no trace to read', subtitle: 'The engine no longer has it' }
        : say(READ, 'a trace')
    case 'logs::list': {
      const worker = text(input.service_name)
      return say(READ, `logs${worker ? ` of ${worker}` : ''}`)
    }
    default:
      return null
  }
}

/** Only the words on the row: these calls are drawn elsewhere, or not at all. */
export const sentinelWordsRenderer: FunctionCallRenderer = {
  id: 'sentinel/page.js#words',
  isMatch: (functionId) => functionId.startsWith('sentinel::'),
  tryRender: () => null,
  rowSummary: sentinelRowSummary,
}
