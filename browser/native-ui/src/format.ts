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
  return text.replace(/^(Error|IiiError):\s*/, '')
}

export const short = (text: string, most: number): string =>
  text.length > most ? `${text.slice(0, most).trimEnd()}…` : text

/** Of an address that goes to the Chat, which takes 32,000 characters: some hold a whole page. */
export const MOST_URL = 1000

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
