/** Strings the rows and toasts show (the host formats nothing, design §5.5). */

import { IiiError } from '@iii-dev/native-ui'

const two = (n: number) => (n < 10 ? `0${n}` : String(n))

/** `14:03:27`, local time. */
export function clock(ms: number): string {
  const d = new Date(ms)
  if (Number.isNaN(d.getTime())) return ''
  return `${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`
}

/** `20261022-140327`, local time: a file name's stamp. */
export function stamp(ms: number): string {
  const d = new Date(ms)
  return `${d.getFullYear()}${two(d.getMonth() + 1)}${two(d.getDate())}-${two(d.getHours())}${two(d.getMinutes())}${two(d.getSeconds())}`
}

/** `82 of 150 MB`, or `82 MB` when the total is unknown. */
export function megabytes(done: number, total?: number): string {
  const mb = (n: number) => String(Math.round(n / 1_000_000))
  return total ? `${mb(done)} of ${mb(total)} MB` : `${mb(done)} MB`
}

/** `0:12`, `1:02:33`: how long a video is. */
export function long(ms: number): string {
  const s = Math.floor(ms / 1000)
  const [hours, minutes] = [Math.floor(s / 3600), Math.floor(s / 60) % 60]
  return `${hours ? `${hours}:${two(minutes)}` : minutes}:${two(s % 60)}`
}

/** `1.4 MB`, `820 KB`, `2.1 GB`. */
export function size(bytes: number): string {
  const [n, unit] =
    bytes < 999_500 ? [bytes / 1000, 'KB'] : bytes < 999_500_000 ? [bytes / 1e6, 'MB'] : [bytes / 1e9, 'GB']
  return `${n < 9.95 && unit !== 'KB' ? n.toFixed(1) : Math.max(1, Math.round(n))} ${unit}`
}

const MONTHS = 'Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec'.split(' ')

/** `Jan 6, 13:40`, local time. */
export function day(ms: number): string {
  const d = new Date(ms)
  return `${MONTHS[d.getMonth()]} ${d.getDate()}, ${two(d.getHours())}:${two(d.getMinutes())}`
}

/** The person-facing reason of a failed call: the engine's words, never JSON. */
export function readable(err: unknown): string {
  if (err instanceof IiiError) {
    switch (err.code) {
      case 'timeout':
        return "The engine didn't answer in time"
      case 'not_connected':
      case 'connection_lost':
        return 'The engine is not connected'
      case 'function_not_found':
        return "The browser worker isn't running on the engine"
    }
  }
  const message = err instanceof Error ? err.message : typeof err === 'string' ? err : ''
  return clean(message) || 'Something went wrong'
}

/** A message that is itself JSON (`{"message": …}` or `{"error": …}`) gives its text. */
function clean(message: string): string {
  const text = message.trim()
  if (text.startsWith('{')) {
    try {
      const v = JSON.parse(text) as Record<string, unknown>
      const inner = v.message ?? v.error
      if (typeof inner === 'string') return clean(inner)
    } catch {
      // Not JSON after all: the text as it is.
    }
  }
  // The worker's own words have that name before them.
  return text.replace(/^(Error|IiiError|handler error):\s*/, '')
}

export const short = (text: string, most: number): string =>
  text.length > most ? `${text.slice(0, most).trimEnd()}…` : text

/**
 * The address of a page as the Chat has it: without its query, its fragment and
 * a name and password in it. They can be a reset link or a sign-in's code, and
 * nobody reads the end of an address before they send it. An agent that needs
 * the rest reads it from the tab. A `data:` address is a whole page itself, and
 * the Chat takes 32,000 characters: it has the first ones.
 */
export const addressOf = (url: string): string =>
  short(/^data:/i.test(url) ? url : url.replace(/[?#].*$/s, '').replace(/^([^/]*:\/\/)[^/]*@/, '$1'), 1000)

/** The longest run of backticks in `text`: what marks it as code has one more. */
const ticks = (text: string): number => (text.match(/`+/g) ?? []).reduce((most, run) => Math.max(most, run.length), 0)

export const oneLine = (text: string): string => text.replace(/\s+/g, ' ').trim()

/** A page's words among ours, in the Chat: one line, marked as code. */
export function quoted(text: string): string {
  const line = oneLine(text)
  const most = ticks(line)
  const mark = '`'.repeat(most + 1)
  return line && (most ? `${mark} ${line} ${mark}` : `${mark}${line}${mark}`)
}

/** A page's code in the Chat, in a block that nothing in it closes. */
export function fenced(text: string, language: string): string {
  const fence = '`'.repeat(Math.max(3, ticks(text) + 1))
  return `${fence}${language}\n${text}\n${fence}`
}
