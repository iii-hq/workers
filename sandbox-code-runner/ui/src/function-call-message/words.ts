/**
 * The words on the row of a `sandbox-code-runner::*` call. Read loosely: the
 * arguments may still be streaming in, and a shape nobody knows only costs
 * the words. No runtime id is ever named: whoever holds one can use it. The
 * code that ran and what it printed are in the opened card.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState, intentTitle } from '@iii-dev/console-ui/row-words'
import { runFailure, withoutRuntimeIds } from '../sandbox-family/run-words'

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? withoutRuntimeIds(value.trim()) : undefined

const RUN: ActionForms = ['run', 'running', 'ran']
const ADD: ActionForms = ['add', 'adding', 'added']
const REMOVE: ActionForms = ['remove', 'removing', 'removed']
const CLOSE: ActionForms = ['close', 'closing', 'closed']

const LANGUAGES = new Map<unknown, string>([
  ['node', 'JavaScript code'],
  ['python', 'Python code'],
])

/** The worker's error codes (error.rs) that say more than that it failed. */
const REASONS = new Map<string | undefined, string>([
  ['timeout', 'timed out'],
  ['runtime_not_found', 'That code runtime is not there'],
  ['expired', 'That code runtime is gone'],
  ['capacity', 'No code runtime was free'],
])

/** Why the call failed, and the worker's code for it. The rest of
    the error is in the opened card. */
function failureOf(message: FunctionCallMessage): { code?: string; line: string } {
  // The error sits beside the result's envelope or in it.
  const { error } = { ...fields(unwrapEnvelope(message.output)), ...fields(message.output) }
  const said = text(error) ?? text(fields(error).message) ?? ''
  const code = /\bcode-runner::(\w+):/.exec(said)?.[1]
  return { code, line: REASONS.get(code) ?? 'failed' }
}

export function runnerRowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  const input = fields(message.input)
  const output = fields(unwrapEnvelope(message.output))
  const called = callState(message)
  const state = called === 'done' && 'error' in output ? 'failed' : called
  const done = state === 'done'
  const failure = state === 'failed' ? failureOf(message) : undefined
  // `refused`: the call went through, and its answer says that it did not work.
  const say = (forms: ActionForms, thing: string, refused = false): FunctionCallRowSummary => ({
    title: actionTitle(refused ? 'failed' : state, forms, thing),
    ...(failure ? { subtitle: failure.line } : {}),
    ...(refused || state === 'failed' ? { failed: true } : {}),
  })
  switch (message.functionId) {
    case 'sandbox-code-runner::run': {
      const thing = `${LANGUAGES.get(input.lang) ?? 'code'} in a sandbox`
      const words = { ...say(RUN, thing), title: intentTitle({ ...message, description: text(message.description) }, RUN, thing, state) }
      if (state === 'stopped') return { ...words, subtitle: 'stopped before it ended' }
      const reason = done ? runFailure(output) : undefined
      return reason ? { ...words, subtitle: reason, failed: true } : words
    }
    case 'sandbox-code-runner::register_function': {
      const id = text(input.function_id)
      return id ? say(ADD, `the function ${id}`, done && output.registered === false) : null
    }
    case 'sandbox-code-runner::teardown': {
      const namespace = text(input.namespace)?.replace(/::$/, '')
      if (!namespace && !text(input.runtime_id)) return null
      if (failure?.code === 'runtime_not_found')
        return {
          title: namespace ? `Found no functions of ${namespace} to remove` : 'Found no code runtime to close',
          subtitle: 'There is none with that name or id',
        }
      const kept = done && output.torn_down === false
      if (namespace) return say(REMOVE, `the functions of ${namespace}`, kept)
      // What is registered in it goes too: said before the person agrees.
      const also = state === 'waiting' ? ' and remove its functions' : ''
      return say(CLOSE, `a code runtime${also}`, kept)
    }
    case 'sandbox-code-runner::list_runtimes':
      return say(['list', 'listing', 'listed'], 'code runtimes')
    default:
      return null
  }
}
