/** Pure formatting helpers for the computer page. */

import { formatRelative } from '@iii-dev/console-ui/format'

/** Epoch millis → short relative time; `—` when the worker has no timestamp. */
export function formatAge(unixMs: number): string {
  return unixMs > 0 ? formatRelative(unixMs) : '—'
}

/** Where a session's desktop runs, for people: this machine, a sandbox, or
 * the remote host:port. Never keep an unparsed URL in the rail. */
export function describeEndpoint(endpoint: string): string {
  if (!endpoint || endpoint === 'native') return 'This machine'
  if (isSandbox(endpoint)) return 'Sandbox'
  const label = shortEndpoint(endpoint)
  return label === endpoint ? 'Remote' : label
}

/** A sandbox desktop is thrown away when its session stops; others only
 * disconnect. */
export function isSandbox(endpoint: string): boolean {
  return endpoint.startsWith('sandbox:')
}

/** `native` stays as-is; a url is trimmed to host:port for the rail. */
export function shortEndpoint(endpoint: string): string {
  if (!endpoint || endpoint === 'native') return 'native'
  try {
    const url = new URL(endpoint)
    return url.host || endpoint
  } catch {
    return endpoint
  }
}

/**
 * A worker's reason as a sentence of its own: capitalized and ending in a
 * full stop, so it reads before the page's next sentence.
 */
export function asSentence(text: string): string {
  const trimmed = text.trim()
  if (!trimmed) return trimmed
  const capital = trimmed[0].toUpperCase() + trimmed.slice(1)
  return /[.!?]$/.test(capital) ? capital : `${capital}.`
}
