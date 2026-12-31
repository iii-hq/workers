import { ProviderError } from '../types'

interface ApiError {
  status?: number
  code?: string | null
  message?: string
  headers?: { get?: (name: string) => string | null }
  error?: { error?: { message?: string }; message?: string }
}

/** The SDKs' errors in one shape. Their messages name the problem and never the key. */
export function failure(err: unknown): unknown {
  if (err instanceof ProviderError) return err
  if (err instanceof Error && (err.name === 'AbortError' || err.name === 'APIUserAbortError')) return err
  if (!(err instanceof Error)) return new ProviderError('other', String(err))
  const e = err as Error & ApiError
  const said = e.error?.error?.message ?? e.error?.message ?? e.message
  const after = Number(e.headers?.get?.('retry-after'))
  const wait = Number.isFinite(after) && after > 0 ? after * 1000 : null
  // An abort of the SDKs has no status and is not a failure of the network.
  if (/^Request was aborted/.test(e.message)) return Object.assign(new Error(e.message), { name: 'AbortError' })
  if (e.status === undefined) return new ProviderError('network', said)
  if (e.status === 401 || e.status === 403) return new ProviderError('key', said)
  if (
    e.status === 402 ||
    /credit balance|insufficient_quota|insufficient balance|exceeded your current quota/i.test(`${said} ${e.code}`)
  )
    return new ProviderError('credit', said)
  if (e.status === 429 || e.status === 408 || e.status >= 500) return new ProviderError('busy', said, wait)
  return new ProviderError('input', said)
}
