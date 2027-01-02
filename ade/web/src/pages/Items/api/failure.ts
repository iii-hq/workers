import { errorMessage } from '@iii-dev/console-ui/format'
import type { Problem, ProblemCode } from '../types'

const CODES: readonly ProblemCode[] = [
  'not_signed_in',
  'forbidden',
  'missing_scope',
  'saml',
  'not_found',
  'rate_limited',
  'unavailable',
  'timeout',
  'unsupported',
  'invalid',
  'head_moved',
  'base_moved',
  'half_done',
  'merge_unknown',
  'offline',
  'changed',
  'needs_approval',
  'unclear',
]

/** Said when the worker went away in the middle, or was never heard. */
const LOST = [
  'unavailable',
  'STREAM_CLOSED',
  'invocation_stopped',
  'invocation_error',
  'interrupted',
  'ECONNRESET',
]
const KNOWN: readonly string[] = [...new Set([...CODES, ...LOST])]

/** At the start or behind the engine's own words: "has changed: …" is none. */
const CODE_FIRST = new RegExp(`(?:^|: )(${KNOWN.join('|')}): `)

/** The engine's own words for "it failed", which say nothing more. */
const ENGINE_FIRST = /^(?:(?:invocation_failed|handler error): )+/

const TIMED_OUT = /time(d)?[ _]?out/i

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const isText = (value: unknown): value is string =>
  typeof value === 'string' && value !== ''
const isKnown = (code: unknown): code is string =>
  isText(code) && (KNOWN.includes(code) || TIMED_OUT.test(code))

interface Failure {
  /** One of `KNOWN`, else the worker's or the engine's own; `null`: none. */
  code: string | null
  message: string
  more?: Pick<Problem, 'retry_at' | 'sign_in_url'>
}

/**
 * The code of a failure and its sentence without it. A code it has as a field
 * counts before one that the sentence only speaks of.
 */
function named(text: string, own: unknown): Failure {
  const found = isKnown(own) ? null : CODE_FIRST.exec(text)
  const code = found?.[1] ?? (isKnown(own) ? own : null)
  if (!code) return { code: isText(own) ? own : null, message: text }
  let message = found ? text.slice(found.index + found[0].length) : text
  // Some say it twice.
  while (message.startsWith(`${code}: `))
    message = message.slice(code.length + 2)
  return { code, message }
}

/** A code that says no more than that it failed is none. */
const codeIn = (whole: Record<string, unknown>) =>
  whole.code === 'invocation_failed' ? null : whole.code

/**
 * iii's Node SDK passes on nothing of a failure but its message. So some
 * workers put all of it in there, as JSON: `{ failure | error, message? }`.
 * A service's own answer can stand at the end of a message in the same way.
 */
function unpacked(text: string): Failure | null {
  const [, before, json] = /^([^{]*)(\{.*\})\s*$/s.exec(text) ?? []
  let packed: unknown
  try {
    packed = json && JSON.parse(json)
  } catch {
    // Words that only look like it.
  }
  if (!isObject(packed)) return null
  const { failure, error, message, detail } = packed
  const whole = [failure, error].find(isObject)
  const front = named(before, null)
  // A function's name in front says nothing to a person; a sentence does.
  const words = front.message.replace(/:?\s*$/, '')
  const start = words.includes(' ') ? words : ''
  const spoken = [
    message,
    failure,
    whole?.said,
    whole?.message,
    error,
    detail,
  ].find(isText)
  const own = codeIn(whole ?? packed)
  const said = spoken ? named(spoken, own) : null
  const code = front.code ?? said?.code ?? null
  if (!said)
    return start
      ? { code, message: start }
      : {
          code: code ?? (isText(own) ? own : 'unavailable'),
          message: 'Its worker failed and didn’t say how.',
        }
  // What a service said can be JSON once more.
  const sentence = unpacked(said.message)?.message ?? said.message
  return {
    // It says why, but not whether anything was done.
    code: code ?? ('failure' in packed || 'error' in packed ? 'unclear' : null),
    message: start ? `${start}: ${sentence}` : sentence,
    more: {
      ...(isText(whole?.retry_at) ? { retry_at: whole.retry_at } : {}),
      ...(isText(whole?.sign_in_url) ? { sign_in_url: whole.sign_in_url } : {}),
    },
  }
}

function failureOf(error: unknown): Failure {
  const { code: own, message } = isObject(error)
    ? (error as { code?: unknown; message?: unknown })
    : { code: null, message: error }
  const text = (isText(message) ? message : errorMessage(error)).replace(
    ENGINE_FIRST,
    '',
  )
  const packed = unpacked(text)
  if (!packed) return named(text, own)
  const outer = isText(own) ? own : null
  return { ...packed, code: isKnown(outer) ? outer : (packed.code ?? outer) }
}

/** A failed call in the words of an answer's `problems`. */
export function problemOf(error: unknown): Problem {
  const { code: own, message, more } = failureOf(error)
  if (own?.toLowerCase() === 'function_not_found')
    return {
      code: 'unavailable',
      message: 'Its worker isn’t running at the moment.',
    }
  // A sentence can speak of a time-out that isn't its own.
  const isLate = TIMED_OUT.test(
    own === null || own === 'invocation_failed' ? message : own,
  )
  const code =
    CODES.find((name) => name === own) ?? (isLate ? 'timeout' : 'unavailable')
  return { code, message, ...more }
}

/**
 * No answer came back, or the worker got none itself: a write may have been
 * done all the same. Any other code is a refusal, also one not known here.
 */
export function gotNoAnswer(error: unknown): boolean {
  const { code } = problemOf(error)
  if (code === 'timeout' || code === 'unclear') return true
  // `offline`: no connection was made, so nothing was sent.
  if (code !== 'unavailable') return false
  const { code: own } = failureOf(error)
  return own === null || LOST.includes(own)
}
