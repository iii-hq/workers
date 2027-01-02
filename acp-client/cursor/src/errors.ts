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

//! Adapted from T3 Code's limitFailure.ts, Copyright (c) 2026 T3 Tools Inc. MIT License, see README.md.
const USAGE_LIMIT_CODE = /^\w*_usage_limit$/i
const RATE_LIMIT_CODE = /^(?:resource_exhausted|rate_limited(?:_changeable)?|\w*_rate_limit(?:_exceeded)?)$/i
const PRICING_CODE = /^usage_pricing_required(?:_changeable)?$/i
const USAGE_LIMIT_MESSAGE = /\b(?:usage limits?|out of usage|increase limits for faster responses)\b/i

/** A run can end with just a code and sentence. The pricing code also covers models outside the plan. */
function limitOf(error: unknown, sentence: string) {
  const raw = field(error, 'code')
  const code = typeof raw === 'string' ? raw : ''
  const rate = field(error, 'name') === 'RateLimitError' || field(error, 'status') === 429 || RATE_LIMIT_CODE.test(code)
  const spent = USAGE_LIMIT_CODE.test(code) || ((rate || PRICING_CODE.test(code)) && USAGE_LIMIT_MESSAGE.test(sentence))
  if (!rate && !spent) return
  const wait = field(error, 'retryAfterMs')
  const reset = field(field(error, 'rateLimit'), 'reset')
  const at = typeof wait === 'number' ? Date.now() + wait : typeof reset === 'number' ? reset * 1000 : Number.NaN
  return {
    usage_limit: spent,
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
  const limit = limitOf(error, sentence)
  if (limit) return new RequestError(-32603, sentence, limit)
  return name === 'AgentNotFoundError' ? notFound(sentence) : failed(sentence)
}
