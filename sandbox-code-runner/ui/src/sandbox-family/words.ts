/**
 * The words on the row of a `sandbox::*` call. Every sentence says that it
 * was in a sandbox: "Deleted a.ts" alone reads as a file of this machine, and
 * for the same reason no file is a link. Read loosely: the arguments may
 * still be streaming in, and a shape nobody knows only costs the words.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import {
  type ActionForms,
  actionTitle,
  type CallState,
  callState,
  failedEntries,
  namedFiles,
  withoutSecrets,
} from '@iii-dev/console-ui/row-words'
import { formatExecCommand } from './format'
import { parseSandboxErrorDisplay, unwrapEnvelope } from './parsers'
import { runFailure, withoutRuntimeIds } from './run-words'

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const text = (value: unknown): string | undefined => (typeof value === 'string' && value.trim() ? value.trim() : undefined)
const strings = (value: unknown): string[] => list(value).filter((entry): entry is string => typeof entry === 'string')

const RUN: ActionForms = ['run', 'running', 'ran']
const EDIT: ActionForms = ['edit', 'editing', 'edited']
const LIST: ActionForms = ['list', 'listing', 'listed']

/** The languages the daemon knows by name (run.rs `interpreter_for`). */
const SCRIPTS = new Map<unknown, string>([
  ...['node', 'js', 'javascript'].map((lang) => [lang, 'JavaScript code'] as const),
  ...['python', 'py'].map((lang) => [lang, 'Python code'] as const),
  ...['shell', 'sh', 'bash'].map((lang) => [lang, 'a shell script'] as const),
])

/** Calls on files that name them in `path`, or `src` and `dst`. */
const FILE_ACTIONS: Record<string, ActionForms> = {
  'sandbox::fs::stat': ['check', 'checking', 'checked'],
  'sandbox::fs::read': ['read', 'reading', 'read'],
  'sandbox::fs::write': ['write', 'writing', 'wrote'],
  'sandbox::fs::rm': ['delete', 'deleting', 'deleted'],
  'sandbox::fs::mv': ['move', 'moving', 'moved'],
  'sandbox::fs::chmod': ['change who may use', 'changing who may use', 'changed who may use'],
}

const clean = (line: string) => withoutRuntimeIds(withoutSecrets(line))

function failureLine(message: FunctionCallMessage): string | undefined {
  const display = parseSandboxErrorDisplay(message.output)
  if (display?.variant === 'wire') {
    // The daemon ends a command past its time with an error, not an answer.
    if (display.error.code === 'S200') return 'timed out'
    return clean(display.error.message)
  }
  const { error } = fields(message.output)
  const line = text(error) ?? text(fields(error).message)
  return line && clean(line)
}

/** The command as the opened card writes it. */
function commandLine(input: Fields): string | undefined {
  const line = formatExecCommand({
    cmd: text(input.cmd),
    args: strings(input.args),
    argv: strings(input.argv),
  }).trim()
  return line ? withoutSecrets(line) : undefined
}

/** The fleet page selects the sandbox `context` names (SandboxPage.tsx). */
function sandboxLink(named: string, id: unknown): Pick<FunctionCallRowSummary, 'link'> {
  const sandboxId = text(id)
  return sandboxId ? { link: { text: named, to: { page: 'sandbox', context: { sandboxId } } } } : {}
}

export function sandboxRowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  const input = fields(unwrapEnvelope(message.input))
  const output = fields(unwrapEnvelope(message.output))
  const called = callState(message)
  // The daemon's own error can come back as the answer (errors.rs).
  const state: CallState =
    called === 'done' && parseSandboxErrorDisplay(message.output)?.variant === 'wire' ? 'failed' : called
  const done = state === 'done'
  const say = (forms: ActionForms, thing: string, ended: CallState = state): FunctionCallRowSummary => {
    const line = state === 'failed' || state === 'stopped' ? failureLine(message) : undefined
    return {
      title: actionTitle(ended, forms, thing),
      ...(line ? { subtitle: line } : {}),
      ...(ended === 'failed' ? { failed: true } : {}),
    }
  }
  const ran = (thing: string): FunctionCallRowSummary => {
    const words = say(RUN, `${thing} in a sandbox`)
    const failure = done ? runFailure(output) : undefined
    return failure ? { ...words, subtitle: failure, failed: true } : words
  }
  const folder = text(input.path)

  switch (message.functionId) {
    case 'sandbox::exec': {
      const command = commandLine(input)
      return command ? ran(command) : null
    }
    case 'sandbox::run':
      return typeof input.code === 'string' ? ran(SCRIPTS.get(input.lang) ?? 'code') : null
    case 'sandbox::create': {
      const name = text(input.name)
      const image = text(input.image)
      if (!name && !image) return null
      const thing = name ? `the sandbox ${name}` : `a sandbox with ${withoutSecrets(image ?? '')}`
      return {
        ...say(['create', 'creating', 'created'], thing),
        ...(done ? sandboxLink(name ?? 'a sandbox', output.sandbox_id) : {}),
      }
    }
    case 'sandbox::stop':
      return say(
        ['stop', 'stopping', 'stopped'],
        // Its files go with it: said before the person agrees.
        `a sandbox${state === 'waiting' ? ' and delete its files' : ''}`,
        done && output.stopped === false ? 'failed' : state,
      )
    case 'sandbox::list':
      return { ...say(LIST, 'sandboxes'), ...(done ? { link: { text: 'sandboxes', to: { page: 'sandbox' } } } : {}) }
    case 'sandbox::fs::ls':
      return folder ? say(LIST, `a sandbox’s files in ${folder}`) : null
    case 'sandbox::fs::mkdir':
      if (!folder) return null
      return done && output.created === false
        ? { title: `Found the folder ${folder} already in a sandbox` }
        : say(['create', 'creating', 'created'], `the folder ${folder} in a sandbox`)
    case 'sandbox::fs::grep': {
      const pattern = text(input.pattern)
      return pattern
        ? say(
            ['search a sandbox', 'searching a sandbox', 'searched a sandbox'],
            `for “${withoutSecrets(pattern)}”${folder ? ` in ${folder}` : ''}`,
          )
        : null
    }
    case 'sandbox::fs::sed': {
      const thing = namedFiles(list(input.files))?.thing ?? (folder ? `files in ${folder}` : undefined)
      if (!thing) return null
      // A replacement can fail inside a call that succeeded.
      const failure = done ? failedEntries(output.results) : undefined
      if (done && !failure && output.total_replacements === 0)
        return { title: `Found nothing to change in ${thing} in a sandbox` }
      return {
        ...say(EDIT, `${thing} in a sandbox`, failure?.all ? 'failed' : state),
        ...(failure ? { failed: true } : {}),
        ...(failure?.line ? { subtitle: clean(failure.line) } : {}),
      }
    }
    default: {
      const forms = FILE_ACTIONS[message.functionId]
      if (!forms) return null
      const moves = message.functionId === 'sandbox::fs::mv'
      const stayed = done && output.moved === false
      // A moved file is where it went, one that did not move where it was.
      const file = namedFiles([moves ? (done && !stayed ? input.dst : input.src) : input.path])?.thing
      if (!file) return null
      if (message.functionId === 'sandbox::fs::rm' && done && output.removed === false)
        return { title: `Found no ${file} to delete in a sandbox` }
      const all = state === 'waiting' && input.recursive === true ? ' and everything in it' : ''
      return say(forms, `${file}${all} in a sandbox`, stayed ? 'failed' : state)
    }
  }
}
