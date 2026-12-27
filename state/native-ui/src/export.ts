/**
 * Rows as one JSON file in base64, which is what the host saves. Made a piece
 * at a time: the VM stops a script that works for long without a pause.
 */

import { hasUnsafeNumber } from './json'
import type { Entry } from './shape'

/** The host takes a message of 8 MiB: the file in base64, with room for the rest of the request. */
const MAX_DATA = 8 * 1024 * 1024 - 64 * 1024
const PIECE = 24_000

const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'

/** UTF-8, then base64: the VM has no `btoa`. `rest` carries the bytes that did not fill a group of three. */
export function encode(text: string, rest: number[], last: boolean): string {
  const bytes = rest.splice(0)
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0
    if (code < 0x80) bytes.push(code)
    else if (code < 0x800) bytes.push(0xc0 | (code >> 6), 0x80 | (code & 63))
    else if (code < 0x10000) bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63))
    else bytes.push(0xf0 | (code >> 18), 0x80 | ((code >> 12) & 63), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63))
  }
  const whole = last ? bytes.length : bytes.length - (bytes.length % 3)
  let out = ''
  for (let i = 0; i < whole; i += 3) {
    const [a, b, c] = [bytes[i], bytes[i + 1], bytes[i + 2]]
    out += ALPHABET[a >> 2] + ALPHABET[((a & 3) << 4) | ((b ?? 0) >> 4)]
    out += b === undefined ? '=' : ALPHABET[((b & 15) << 2) | ((c ?? 0) >> 6)]
    out += c === undefined ? '=' : ALPHABET[c & 63]
  }
  rest.push(...bytes.slice(whole))
  return out
}

export interface Exported {
  data: string
  /** Values the worker did not send, left out. */
  left: number
  /** Some number was too large to hold exactly. */
  rounded: boolean
}

/** A key per line; null when it would not fit. `pause` gives the VM back its time. */
export async function exportRows(rows: readonly Entry[], pause: () => Promise<void>): Promise<Exported | null> {
  const out: string[] = []
  const rest: number[] = []
  let [piece, size, left, rounded] = ['{', 0, 0, false]
  let first = true
  /** Whether it still fits. */
  const add = (text: string, last: boolean): boolean => {
    const data = encode(text, rest, last)
    out.push(data)
    size += data.length
    return size <= MAX_DATA
  }
  for (const entry of rows) {
    if (entry.omitted !== undefined) {
      left++
      continue
    }
    rounded ||= hasUnsafeNumber(entry.value)
    piece += `${first ? '' : ','}\n  ${JSON.stringify(entry.key)}: ${JSON.stringify(entry.value)}`
    first = false
    while (piece.length >= PIECE) {
      // Not through a pair of surrogates.
      const end = PIECE + (/[\ud800-\udbff]/.test(piece[PIECE - 1]) ? 1 : 0)
      if (!add(piece.slice(0, end), false)) return null
      piece = piece.slice(end)
      await pause()
    }
  }
  if (!add(`${piece}\n}\n`, true)) return null
  return { data: out.join(''), left, rounded }
}
