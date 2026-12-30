/**
 * Why a database call failed, in one line for its row. The worker answers with
 * JSON inside a sentence, and a database quotes the values it stumbled over
 * ("Duplicate entry 'ann@example.com'"): the row shows neither. The opened
 * card has the full error.
 */

import { asRecord, asString } from './parsers'

const PLAIN: Record<string, string> = {
  POOL_TIMEOUT: 'No connection became free in time',
  QUERY_TIMEOUT: 'It took too long',
  STATEMENT_NOT_FOUND: 'The prepared statement is gone or has expired',
  TRANSACTION_NOT_FOUND: 'The transaction has ended or timed out',
  UNKNOWN_DB: 'There is no database connection with that name',
  MISSING_DB: 'The call does not say which database to use',
}

/** Quotes after these words hold a name, all others may hold a value. */
const NAMES =
  /\b(?:table|column|relation|constraint|index|view|schema|database|function|type|role|connection|isolation|driver|key)s?\s$/i

export function withoutValues(message: string): string {
  const line = message
    // First, so that no pattern below walks long runs of spaces.
    .replace(/\s+/g, ' ')
    // `database::query: remote error (invocation_failed): handler error: …`, or the function alone.
    .replace(/^(?:[\w-]+(?:::[\w-]+)+: )?(?:(?:remote error \(\w+\): |invocation_failed:\s*)?handler error:\s*)?/i, '')
    // MySQL's driver puts the server's words between a ` and a '.
    .replace(/^Server error: `ERROR \w+ \(\d+\): ([\s\S]*)'$/, '$1')
    // Postgres' detail names the row, SQLite repeats the whole statement.
    .replace(/;\s*(?:detail|hint):[\s\S]*$/, '')
    .replace(/\s+in\s[\s\S]* at offset \d+/, '')
    .replace(/\s+in '(?:field list|[a-z ]+ clause)'/, '')
    .replace(/\s+/g, ' ')
    .trim()
  for (const quote of line.matchAll(/(?<!\w)(['"`])[^'"`]*\1?/g)) {
    if (quote[0].length > 1 && !NAMES.test(line.slice(0, quote.index))) return `${line.slice(0, quote.index)}•••`
  }
  return line
}

/** The worker's own error out of whatever wraps it: an object, or JSON after "handler error:". */
function errorBody(value: unknown, depth = 0): { code?: string; message?: string } {
  const record = asRecord(value)
  const code = asString(record.code)
  const message = asString(value) ?? asString(record.message) ?? asString(record.reason)
  // As an object, or as a string that was put into JSON once more.
  const at = message?.search(/"?\{\\?"code\\?"/) ?? -1
  if (message === undefined || at < 0 || depth > 3) return { code, message }
  try {
    return errorBody(JSON.parse(message.slice(at)), depth + 1)
  } catch {
    // Cut short: what is left of it could hold a value.
    return {}
  }
}

export function failureLine(error: unknown): string | undefined {
  const { code, message } = errorBody(error)
  return (code && PLAIN[code]) || (message && withoutValues(message)) || undefined
}
