import { RequestError } from '@agentclientprotocol/sdk'

/** ACP's code for "sign in first". */
export const SIGN_IN = -32000
/** ACP's codes, with a whole sentence as the message: the worker shows it as it is. */
export const signInNeeded = (sentence: string) => new RequestError(SIGN_IN, sentence)
export const refused = (sentence: string) => new RequestError(-32602, sentence)
export const failed = (sentence: string) => new RequestError(-32603, sentence)
const notFound = (sentence: string) => new RequestError(-32002, sentence)

export const unknownSession = () => notFound('Grok Build (Cursor) has no open session with this id.')

function field(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>)[key] : undefined
}

/**
 * What Cursor says about a limit beside its sentence, under the names iii has
 * for it: whether the plan is used up, so that trying again is no use, and
 * when it is over, where the error has a time.
 */
function limitOf(error: unknown): { usage_limit: boolean; resets_at_ms?: number } {
  const wait = field(error, 'retryAfterMs')
  const reset = field(field(error, 'rateLimit'), 'reset')
  const at = typeof wait === 'number' ? Date.now() + wait : typeof reset === 'number' ? reset * 1000 : Number.NaN
  return {
    usage_limit: field(error, 'isRetryable') === false,
    ...(Number.isFinite(at) ? { resets_at_ms: Math.round(at) } : {}),
  }
}

/**
 * What the SDK threw, or the error a run ended with, as an ACP error that has
 * Cursor's own sentence and, for a limit, its time. The rest may hold a request.
 */
export function fromCursor(error: unknown): RequestError {
  if (error instanceof RequestError) return error
  const said = typeof error === 'string' ? error : field(error, 'message')
  const sentence =
    typeof said === 'string' && said.trim() ? said.toWellFormed() : 'Cursor ended this without saying why.'
  const name = field(error, 'name')
  if (name === 'AuthenticationError' || field(error, 'status') === 401 || field(error, 'code') === 'unauthenticated') {
    return signInNeeded(sentence)
  }
  if (name === 'RateLimitError') return new RequestError(-32603, sentence, limitOf(error))
  return name === 'AgentNotFoundError' ? notFound(sentence) : failed(sentence)
}
