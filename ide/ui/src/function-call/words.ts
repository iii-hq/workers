/**
 * The words on the row of a `shell::*` call: what ran or which file it was,
 * in the tense of the call. Read loosely: the arguments may still be
 * streaming in, and a shape nobody knows only costs the words.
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
  failedEntries,
  namedFiles,
} from '@iii-dev/console-ui/row-words'
import { formatShellCommand } from './format'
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

/** The line as the opened card writes it, quotes included. */
function commandLine(input: Fields): string | undefined {
  const command = text(input.command)
  if (!command) return undefined
  const args = Array.isArray(input.args)
    ? input.args.filter((arg): arg is string => typeof arg === 'string')
    : null
  return withoutSecrets(formatShellCommand({ command, args }))
}

/** A row is on screen without anyone opening it: the usual ways to hand a
    command a credential are covered. The opened card shows the command. */
export function withoutSecrets(command: string): string {
  return (
    command
      .slice(0, 1000)
      // A header in quotes, then one without.
      .replace(
        /((["'])[\w-]*(?:authorization|cookie|token|api-key|secret)\s*:\s*)(?:(?!\2).)+/gi,
        '$1•••',
      )
      .replace(
        /((?:^|\s)[\w-]*(?:authorization|cookie|token|api-key|secret):)[^\s'"]+/gi,
        '$1•••',
      )
      // The sign-in of an address, and curl's.
      .replace(/(:\/\/)[^\s/@'"]+@/g, '$1•••@')
      .replace(
        /(\bcurl\b.*?\s(?:-u|--user)[ =]?(["'])[^:'"]+:)(?:(?!\2).)+/g,
        '$1•••',
      )
      .replace(
        /(\bcurl\b.*?\s(?:-u|--user)[ =]?[^\s:'"]+:)[^\s'"]+/g,
        '$1•••',
      )
      // --token x, API_KEY=x, AWS_SECRET_ACCESS_KEY=x
      .replace(
        /((?:(?<![\w-])--?(?!-|no-)[\w-]*(?:token|secret|password|passwd|api-?key)(?:=|\s+(?!-))|\b\w*(?:token|secret|password|passwd|api_?key|secret_\w*key|private_key)=))("[^"]*"|'[^']*'|[^\s'"]+)/gi,
        '$1•••',
      )
  )
}

/** Why a command that ended did not succeed; undefined when it did. */
function commandFailure(output: Fields): string | undefined {
  const { exit_code: exit, timed_out: timedOut } = output
  if (timedOut === true) return 'timed out'
  // Null is a command a signal ended.
  if (exit === null) return 'killed'
  if (typeof exit !== 'number' || exit === 0) return undefined
  const said = [output.stderr, output.stdout]
    .flatMap((stream) => text(stream)?.split('\n') ?? [])
    .find((line) => line.trim())
  return said ? `exit ${exit} · ${withoutSecrets(said.trim())}` : `exit ${exit}`
}

/** A batch can fail inside a call that succeeded. */
function batchState(
  message: FunctionCallMessage,
): { state: CallState; failed?: true; subtitle?: string } {
  const state = callState(message)
  const failure =
    state === 'done'
      ? failedEntries(fields(unwrapEnvelope(message.output)).results)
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
  const { state, ...failure } = batchState(message)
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
  return line && withoutSecrets(line)
}

export function shellRowSummary(
  message: FunctionCallMessage,
): FunctionCallRowSummary | null {
  const summary = wordsFor(message)
  if (!summary || summary.subtitle) return summary
  const state = callState(message)
  const subtitle =
    state === 'failed' || state === 'stopped' || state === 'declined'
      ? failureLine(message)
      : undefined
  return subtitle ? { ...summary, subtitle } : summary
}

function wordsFor(
  message: FunctionCallMessage,
): FunctionCallRowSummary | null {
  const input = fields(unwrapEnvelope(message.input))
  const output = fields(unwrapEnvelope(message.output))
  const state = callState(message)
  const say = (forms: ActionForms, thing: string) => ({
    title: actionTitle(state, forms, thing),
  })
  const folder = text(input.path)
  const inFolder = folder && folder !== '.' ? ` in ${folder}` : ''
  switch (message.functionId) {
    case 'shell::exec': {
      const command = commandLine(input)
      if (!command) return null
      const failure =
        state === 'done'
          ? commandFailure(output)
          : undefined
      return failure
        ? { ...say(RUN, command), subtitle: failure, failed: true }
        : say(RUN, command)
    }
    case 'shell::exec_bg': {
      const command = commandLine(input)
      return command ? say(START, `${command} in the background`) : null
    }
    case 'shell::status': {
      const words = say(
        ['check', 'checking', 'checked'],
        'a background command',
      )
      const job = fields(output.job)
      return state === 'done' && job.status === 'failed'
        ? {
            ...words,
            subtitle: `It failed: ${commandFailure(job) ?? 'no reason given'}`,
            failed: true,
          }
        : words
    }
    case 'shell::kill':
      return state === 'done' && output.killed === false
        ? {
            title: 'Found no background command to end',
            subtitle: text(output.reason) ?? 'It was not running',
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
      return folder
        ? say(['create', 'creating', 'created'], `the folder ${folder}`)
        : null
    case 'shell::fs::mv':
      return aboutFiles(message, ['move', 'moving', 'moved'], input, [
        state === 'done' ? input.dst : input.src,
      ])
    case 'shell::fs::grep': {
      const pattern = text(input.pattern)
      return pattern
        ? say(
            ['search', 'searching', 'searched'],
            `for “${pattern}”${inFolder}`,
          )
        : null
    }
    case 'shell::fs::sed': {
      const files = list(input.files)
      if (files.length > 0) return aboutFiles(message, EDIT, input, files)
      if (!folder) return null
      const { state: ended, ...failure } = batchState(message)
      return { title: actionTitle(ended, EDIT, `files in ${folder}`), ...failure }
    }
    default:
      return null
  }
}
