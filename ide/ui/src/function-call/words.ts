/**
 * The words on the row of a `shell::*` call: what a command was for or which
 * file it was, in the tense of the call. The command, what it printed and what
 * was searched for are in the opened card. Read loosely: the
 * arguments may still be streaming in, and a shape nobody knows only costs the
 * words.
 */

import type {
  FunctionCallMessage,
  FunctionCallRowSummary,
} from '@iii-dev/console-ui'
import {
  type ActionForms,
  actionTitle,
  type CallState,
  callState,
  commandFailure,
  failedEntries,
  intentTitle,
  namedFiles,
} from '@iii-dev/console-ui/row-words'
import { parseShellErrorDisplay, unwrapEnvelope } from './parsers'

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Fields)
    : {}
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

const RUN: ActionForms = ['run', 'running', 'ran']
const START: ActionForms = ['start', 'starting', 'started']
const READ: ActionForms = ['read', 'reading', 'read']
const EDIT: ActionForms = ['edit', 'editing', 'edited']
const DELETE: ActionForms = ['delete', 'deleting', 'deleted']

type Ending = Pick<FunctionCallRowSummary, 'subtitle' | 'failed'>

/** How a command or a search ended when it did not go well. Of an error the row
    has the worker's code, the opened card the rest. */
function commandEnd(message: FunctionCallMessage): Ending {
  const state = callState(message)
  if (state === 'stopped') return { subtitle: 'stopped before it ended' }
  if (state === 'declined') return { subtitle: 'declined' }
  if (state === 'failed') {
    const display = parseShellErrorDisplay(message.output)
    const code = display?.variant === 'wire' ? display.error.code : undefined
    return {
      subtitle: /^[A-Z]\d{3}$/.test(code ?? '') ? `failed · ${code}` : 'failed',
    }
  }
  const failure =
    state === 'done'
      ? commandFailure(fields(unwrapEnvelope(message.output)))
      : undefined
  return failure ? { subtitle: failure, failed: true } : {}
}

/** How a background job ended, when it did not do so well. */
function jobEnd(job: Fields): Ending {
  if (job.status === 'failed') {
    // Without an exit code it never got one, or a signal ended it.
    const why =
      typeof job.exit_code === 'number' ? commandFailure(job) : undefined
    return { subtitle: why ? `It failed: ${why}` : 'It failed', failed: true }
  }
  if (job.status !== 'killed') return {}
  // Only the worker's own note, its last line, tells a limit from somebody
  // who ended it.
  const note = text(job.stderr)?.split('\n').at(-1)?.trim() ?? ''
  return /^engine error:.*(?:S200|timed? ?out)|^background job exceeded/i.test(
    note,
  )
    ? { subtitle: 'It ran out of time', failed: true }
    : { subtitle: 'It was ended before it was done' }
}

/** A batch can fail inside a call that succeeded. */
function batchState(
  message: FunctionCallMessage,
  quote = true,
): { state: CallState; failed?: true; subtitle?: string } {
  const state = callState(message)
  const failure =
    state === 'done'
      ? failedEntries(fields(unwrapEnvelope(message.output)).results, { quote })
      : undefined
  if (!failure) return { state }
  return {
    state: failure.all ? 'failed' : state,
    failed: true,
    ...(failure.line ? { subtitle: failure.line } : {}),
  }
}

function aboutFiles(
  message: FunctionCallMessage,
  forms: ActionForms,
  input: Fields,
  paths: readonly unknown[],
): FunctionCallRowSummary | null {
  const files = namedFiles(paths)
  if (!files) return null
  const { state, ...failure } = batchState(message, forms !== EDIT)
  const title = actionTitle(state, forms, files.thing)
  if (failure.failed) return { title, ...failure }
  // A sandbox's file is not one the IDE can open; a deleted one is gone.
  const kind = fields(input.target).kind
  const here = kind === undefined || kind === 'host'
  return files.link && here && state === 'done' && forms !== DELETE
    ? { title, link: files.link }
    : { title }
}

/** Why the call failed, for a console that leaves it to the page to say. */
function failureLine(message: FunctionCallMessage): string | undefined {
  const display = parseShellErrorDisplay(message.output)
  const { error } = fields(message.output)
  const line =
    (display?.variant === 'wire' ? text(display.error.message) : undefined) ??
    text(error) ??
    text(fields(error).message)
  return line
}

export function shellRowSummary(
  message: FunctionCallMessage,
): FunctionCallRowSummary | null {
  const summary = wordsFor(message)
  if (!summary || summary.subtitle) return summary
  const state = callState(message)
  const subtitle =
    state === 'failed' || state === 'stopped' || state === 'declined'
      ? // The error is in the opened card.
        message.functionId === 'shell::fs::sed'
        ? commandEnd(message).subtitle
        : failureLine(message)
      : undefined
  return subtitle ? { ...summary, subtitle } : summary
}

function wordsFor(
  message: FunctionCallMessage,
): FunctionCallRowSummary | null {
  const input = fields(message.input)
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  const say = (forms: ActionForms, thing: string) => ({
    title: actionTitle(state, forms, thing),
  })
  const folder = text(input.path)
  const inFolder = folder && folder !== '.' ? ` in ${folder}` : ''
  switch (message.functionId) {
    case 'shell::exec':
      return {
        title: intentTitle(message, RUN, 'a command'),
        ...commandEnd(message),
      }
    case 'shell::exec_bg':
      return {
        title: intentTitle(message, START, 'a command in the background'),
        ...commandEnd(message),
      }
    case 'shell::status': {
      const words = say(
        ['check', 'checking', 'checked'],
        'a background command',
      )
      return state === 'done'
        ? { ...words, ...jobEnd(fields(output.job)) }
        : words
    }
    case 'shell::kill':
      return state === 'done' && output.killed === false
        ? {
            title: 'Found no background command to end',
            subtitle: 'It was not running',
          }
        : say(['end', 'ending', 'ended'], 'a background command')
    case 'shell::list':
      return say(['list', 'listing', 'listed'], 'background commands')
    case 'shell::fs::ls':
      return say(['list', 'listing', 'listed'], `files${inFolder}`)
    case 'shell::fs::stat':
      return aboutFiles(message, ['check', 'checking', 'checked'], input, [
        input.path,
      ])
    case 'shell::fs::read':
      return aboutFiles(message, READ, input, [input.path])
    case 'shell::fs::write': {
      const files = list(input.files).map((file) => fields(file).path)
      return aboutFiles(
        message,
        ['write', 'writing', 'wrote'],
        input,
        files.length > 0 ? files : [input.path],
      )
    }
    case 'shell::fs::rm':
      return aboutFiles(message, DELETE, input, [input.path])
    case 'shell::fs::chmod':
      return aboutFiles(
        message,
        [
          'change who may use',
          'changing who may use',
          'changed who may use',
        ],
        input,
        [input.path],
      )
    case 'shell::fs::mkdir':
      if (folder && state === 'done' && output.already_existed === true) {
        return { title: `Found the folder ${folder} already there` }
      }
      return folder
        ? say(['create', 'creating', 'created'], `the folder ${folder}`)
        : null
    case 'shell::fs::mv':
      return aboutFiles(message, ['move', 'moving', 'moved'], input, [
        state === 'done' ? input.dst : input.src,
      ])
    case 'shell::fs::grep':
      return {
        title: intentTitle(
          message,
          ['search', 'searching', 'searched'],
          `files${inFolder}`,
        ),
        ...commandEnd(message),
      }
    case 'shell::fs::sed': {
      const files = list(input.files)
      const { state: ended, ...failure } = batchState(message, false)
      if (state === 'done' && !failure.failed && output.total_replacements === 0) {
        const thing = namedFiles(files)?.thing ?? (folder && `files in ${folder}`)
        return thing ? { title: `Found nothing to change in ${thing}` } : null
      }
      if (files.length > 0) return aboutFiles(message, EDIT, input, files)
      if (!folder) return null
      return { title: actionTitle(ended, EDIT, `files in ${folder}`), ...failure }
    }
    default:
      return null
  }
}
