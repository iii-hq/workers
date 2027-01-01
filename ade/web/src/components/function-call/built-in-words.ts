/**
 * The words on the rows of the calls the console draws itself: one plain
 * sentence each, in the tense of the call, with a link to the thing it names.
 * Read loosely on purpose: a call's arguments may still be streaming in, and
 * a shape nobody knows only costs the words, never the row.
 */

import {
  type ActionForms,
  actionTitle,
  callState,
  failedEntries,
  intentTitle,
  namedFiles,
} from '@iii-dev/console-ui/row-words'
import { unwrapEnvelope } from '@/components/chat/sandbox/parsers'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRowSummary } from '@/types/injectable-ui'

type Fields = Record<string, unknown>
type Words = FunctionCallRowSummary | null

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Fields)
    : {}
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

const inputOf = (message: FunctionCallMessage) => fields(message.input)
const outputOf = (message: FunctionCallMessage) =>
  fields(unwrapEnvelope(message.output))

const CREATE: ActionForms = ['create', 'creating', 'created']
const DELETE: ActionForms = ['delete', 'deleting', 'deleted']
const EDIT: ActionForms = ['edit', 'editing', 'edited']
const FETCH: ActionForms = ['fetch', 'fetching', 'fetched']
const LIST: ActionForms = ['list', 'listing', 'listed']
const LOOK_UP: ActionForms = ['look up', 'looking up', 'looked up']
const MOVE: ActionForms = ['move', 'moving', 'moved']
const READ: ActionForms = ['read', 'reading', 'read']
const REMOVE: ActionForms = ['remove', 'removing', 'removed']
const SAVE: ActionForms = ['save', 'saving', 'saved']
const SEARCH: ActionForms = ['search', 'searching', 'searched']
const START: ActionForms = ['start', 'starting', 'started']

const say = (message: FunctionCallMessage, forms: ActionForms, thing: string) =>
  ({ title: actionTitle(callState(message), forms, thing) }) satisfies Words

/* ── coder::* ───────────────────────────────────────────────────────── */

function aboutFiles(
  message: FunctionCallMessage,
  forms: ActionForms,
  pathsFor: readonly unknown[] | ((done: boolean) => readonly unknown[]),
  line?: unknown,
): Words {
  // A batch can fail inside a call that succeeded.
  const failure =
    callState(message) === 'done'
      ? // Why an edit failed is in the opened row.
        failedEntries(outputOf(message).results, { quote: forms !== EDIT })
      : undefined
  const state = failure?.all ? 'failed' : callState(message)
  const done = state === 'done'
  const files = namedFiles(
    typeof pathsFor === 'function' ? pathsFor(done) : pathsFor,
  )
  if (!files) return null
  const summary: FunctionCallRowSummary = {
    title: actionTitle(state, forms, files.thing),
  }
  if (failure?.line) summary.subtitle = failure.line
  if (failure) summary.failed = true
  // Only a file that is surely there: not one that is gone, that never came
  // to be, or whose name is still being written.
  if (files.link && done && forms !== DELETE) {
    summary.link =
      typeof line === 'number'
        ? { ...files.link, to: { ...files.link.to, line } }
        : files.link
  }
  return summary
}

function inFolder(path: unknown): string {
  const folder = text(path)
  return folder && folder !== '.' ? ` in ${folder}` : ''
}

export function coderRowSummary(message: FunctionCallMessage): Words {
  const input = inputOf(message)
  // The worker takes one file without the list too.
  const files = Array.isArray(input.files) ? input.files.map(fields) : [input]
  switch (message.functionId) {
    case 'coder::create-file':
      return aboutFiles(
        message,
        CREATE,
        files.map((file) => file.path),
      )
    case 'coder::update-file':
      return aboutFiles(
        message,
        EDIT,
        files.map((file) => file.path),
      )
    case 'coder::delete-file':
      return aboutFiles(message, DELETE, list(input.paths))
    case 'coder::move':
      return aboutFiles(
        message,
        MOVE,
        // Where it is now, or still is when it did not move.
        (done) => files.map((file) => (done ? file.to : file.from)),
      )
    case 'coder::read-file': {
      const target = list(input.paths)
      const first = fields(target[0])
      return aboutFiles(
        message,
        READ,
        text(input.path)
          ? [input.path]
          : target.map((entry) => text(entry) ?? fields(entry).path),
        input.line_from ?? first.line_from,
      )
    }
    case 'coder::search':
      return {
        title: intentTitle(message, SEARCH, `files${inFolder(input.path)}`),
        // Why is in the opened row.
        ...(callState(message) === 'failed' ? { subtitle: 'failed' } : {}),
      }
    case 'coder::tree':
    case 'coder::list-folder':
      return say(message, LIST, `files${inFolder(input.path)}`)
    case 'coder::info':
      return say(message, LOOK_UP, 'which folders it can use')
    default:
      return null
  }
}

/* ── web::* ─────────────────────────────────────────────────────────── */

/** An address without its sign-in and its query. */
function shownAddress(url: string): string {
  try {
    const { host, pathname } = new URL(
      /^\w+:\/\//.test(url) ? url : `https://${url}`,
    )
    return `${host}${pathname === '/' ? '' : pathname}`
  } catch {
    // Still being written, or never one: no telling which part is what.
    return ''
  }
}

export function webRowSummary(message: FunctionCallMessage): Words {
  const input = inputOf(message)
  const url = text(input.url)
  if (message.functionId !== 'web::fetch' || !url) return null
  const shown = shownAddress(url)
  if (!shown) return null
  const method = text(input.method)?.toUpperCase() ?? 'GET'
  const a = `${/^[AEIOU]/.test(method) ? 'an' : 'a'} ${method}`
  const forms: ActionForms =
    method === 'GET'
      ? FETCH
      : [`send ${a} to`, `sending ${a} to`, `sent ${a} to`]
  const answer = callState(message) === 'done' ? outputOf(message) : {}
  // Its own errors come back as an answer, and so does a server's "no".
  const failed = answer.ok === false
  const refused = typeof answer.status === 'number' && answer.status >= 400
  const { error } = fields(message.output)
  const reason = failed
    ? text(answer.message)
    : callState(message) === 'failed'
      ? (text(error) ?? text(fields(error).message))
      : undefined
  const line = refused
    ? `HTTP ${answer.status} ${text(answer.status_text) ?? ''}`.trim()
    : // It can name the address again, query and all.
      reason?.replace(
        /https?:\/\/[^\s)]+/g,
        (address) => shownAddress(address) || 'an address',
      )
  return {
    title: actionTitle(failed ? 'failed' : callState(message), forms, shown),
    ...(line ? { subtitle: line } : {}),
    ...(failed || refused ? { failed: true } : {}),
    // A click fetches it as a page, query and all: only what was read that
    // way, never what a person refused or was not asked about yet.
    ...(method === 'GET' && !failed && callState(message) === 'done'
      ? { link: { text: shown, to: { url } } }
      : {}),
  }
}

/* ── engine::*, router::* ───────────────────────────────────────────── */

export function engineRowSummary(message: FunctionCallMessage): Words {
  const input = inputOf(message)
  // What it looked for is in the opened row.
  const find = (thing: string) =>
    text(input.search)
      ? { title: intentTitle(message, SEARCH, thing) }
      : say(message, LIST, thing)
  switch (message.functionId) {
    case 'engine::functions::list':
      return find('functions')
    case 'engine::functions::info': {
      const ids = [input.function_id, ...list(input.function_ids)].flatMap(
        (id) => text(id) ?? [],
      )
      if (ids.length === 0) return null
      return say(
        message,
        LOOK_UP,
        ids.length === 1 ? (ids[0] as string) : `${ids.length} functions`,
      )
    }
    case 'engine::observers::list':
      return say(message, LIST, 'observers')
    case 'engine::observers::get':
      return say(message, LOOK_UP, 'an observer')
    case 'engine::observers::dispose':
    case 'harness::unobserve':
      return callState(message) === 'done' &&
        (outputOf(message).disposed === false ||
          outputOf(message).removed === false)
        ? {
            title: 'Found no observer to remove',
            subtitle: 'There is none with that id',
          }
        : say(message, REMOVE, 'an observer')
    case 'engine::workers::list':
      return find('workers')
    case 'engine::workers::info': {
      const name = text(input.name)
      return name ? say(message, LOOK_UP, `the worker ${name}`) : null
    }
    default:
      return null
  }
}

export function routerRowSummary(message: FunctionCallMessage): Words {
  return message.functionId === 'router::models::list'
    ? say(message, LIST, 'models')
    : null
}

/* ── harness ────────────────────────────────────────────────────────── */

export function harnessRowSummary(message: FunctionCallMessage): Words {
  if (message.functionId === 'submit_result')
    return say(message, ['hand in', 'handing in', 'handed in'], 'the result')
  if (message.functionId !== 'harness::spawn') return null
  // In quotes, as a name, and without quotes of its own.
  const name = text(fields(inputOf(message).display).name)
    ?.replace(/["“”„‟″]/g, '')
    .trim()
  const summary = say(
    message,
    START,
    name ? `the sub-agent “${name}”` : 'a sub-agent',
  )
  const session = text(outputOf(message).child_session_id)
  return name && session
    ? { ...summary, link: { text: name, to: { session } } }
    : summary
}

/* ── state::* ───────────────────────────────────────────────────────── */

const STATE_ACTIONS: Record<string, ActionForms> = {
  'state::get': READ,
  'state::set': SAVE,
  'state::update': ['update', 'updating', 'updated'],
  'state::delete': DELETE,
}

export function stateRowSummary(message: FunctionCallMessage): Words {
  const input = inputOf(message)
  const scope = text(input.scope)
  if (message.functionId === 'state::list_groups')
    return say(message, LIST, 'the groups in state')
  if (message.functionId === 'state::list')
    return scope ? say(message, LIST, `${scope} in state`) : null
  const forms = STATE_ACTIONS[message.functionId]
  const key = text(input.key)
  if (!forms || !key) return null
  return say(message, forms, `${scope ? `${scope} / ` : ''}${key} in state`)
}
