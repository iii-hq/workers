import { RequestError } from '@agentclientprotocol/sdk'

/** ACP's codes, with a whole sentence as the message: the worker shows it as it is. */
export const signInNeeded = (sentence: string) => new RequestError(-32000, sentence)
export const refused = (sentence: string) => new RequestError(-32602, sentence)
export const failed = (sentence: string) => new RequestError(-32603, sentence)
const notFound = (sentence: string) => new RequestError(-32002, sentence)

export const unknownSession = () => notFound('Grok Build (Cursor) has no open session with this id.')

function field(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>)[key] : undefined
}

/**
 * What the SDK threw, or the error a run ended with, as an ACP error that has
 * Cursor's own sentence and nothing else of it: the rest may hold a request.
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
  return name === 'AgentNotFoundError' ? notFound(sentence) : failed(sentence)
}
