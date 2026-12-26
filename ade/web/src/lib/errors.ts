import { errorCode, errorMessage } from '@iii-dev/console-ui/format'

/**
 * One plain sentence out of whatever a failed call throws. The one place that
 * does this: `errors-conformance.test.ts` keeps it that way.
 *
 * The browser SDK rejects with the wire error *object*, not an `Error`, so a
 * naive `String(err)` renders `[object Object]`. The shared
 * `@iii-dev/console-ui/format` implementation unwraps the transport envelope
 * (`handler error: {json}`), keeps the handler's own code and drops the
 * transport-only ones, the same code workers use. It shows an object without
 * any reason as JSON, which is nothing to read either.
 */
export function errText(err: unknown): string {
  const text = errorMessage(err)
  if (typeof err !== 'object' || err === null || text !== asJson(err))
    return text
  const code = errorCode(err)
  return code && !TRANSPORT_CODES.has(code)
    ? `The call failed (${code})`
    : `The call failed without saying why${knownFields(err)}`
}

/** What `errorMessage` falls back to. */
function asJson(err: object): string | undefined {
  try {
    return JSON.stringify(err)
  } catch {
    return undefined
  }
}

/** They only say that a call failed, which the sentence says already. */
const TRANSPORT_CODES = new Set(['invocation_failed', 'handler_error'])

/** ` (status: 500)`: what an object without a reason still tells. Only fields
 *  that say something about the failure. */
function knownFields(err: object): string {
  const told = Object.entries(err)
    .filter(
      ([key, value]) =>
        ['status', 'type', 'name', 'kind'].includes(key) &&
        ['string', 'number'].includes(typeof value),
    )
    .map(([key, value]) => `${key}: ${String(value).slice(0, 80)}`)
  return told.length > 0 ? ` (${told.join(', ')})` : ''
}

/** The failure as an `Error`, for code that throws or shows one. */
export function toError(err: unknown): Error {
  return err instanceof Error ? err : new Error(errText(err))
}

/**
 * Whether a rejected `iii.call` says the function is not registered at
 * all — the worker that owns it is not installed (or not up yet). Callers
 * use it to stop a retry ladder: a missing worker does not come back on a
 * timer, it comes back through `engine::on-workers-changed`.
 */
export function isFunctionNotFound(err: unknown): boolean {
  return errorCode(err)?.toLowerCase() === 'function_not_found'
}
