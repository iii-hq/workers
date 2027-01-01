/** Unknown data made safe to send and honest to read. */

const MAX_STRING = 256 * 1024
const MAX_TOTAL = 1024 * 1024
const MAX_DEPTH = 8

/**
 * Characters nobody sees, or that look like a plain space: controls, format and
 * direction marks, half characters, blanks, variation selectors (but the one
 * that colours an emoji). Line breaks and tabs are left alone.
 */
const UNSEEN =
  /(?![\n\t ]|\r\n)[\p{Cc}\p{Cf}\p{Cs}\p{Z}\u115f\u1160\u2800\u3164\uffa0]|\u034f|[\u17b4\u17b5]|[\u{fe00}-\u{fe0e}\u{e0100}-\u{e01ef}]|(?<!\p{Extended_Pictographic})\ufe0f/gu

/** `text` with each character that can't be seen written as `<U+202E>`. */
export function visible(text: string): string {
  return text.replace(UNSEEN, (c) => `<U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}>`)
}

/** At most `max` characters, and how many are missing. */
export function cut(text: string, max = MAX_STRING): string {
  if (text.length <= max) return text.toWellFormed()
  return `${text.slice(0, max).toWellFormed()}… [${text.length - max} more characters not shown]`
}

/** On one line, with its line breaks as signs. */
export function oneLine(text: string, max: number): string {
  return cut(visible(text).replace(/\r?\n/g, ' ⏎ ').replaceAll('\t', ' ⇥ '), max)
}

/** `value` as JSON can hold it, never throwing: getters, cycles and any size included. */
export function plain(value: unknown, room = { left: MAX_TOTAL }, depth = 0): unknown {
  room.left -= 8
  try {
    if (typeof value === 'string') {
      const text = cut(visible(value), Math.min(MAX_STRING, Math.max(room.left, 0)))
      room.left -= text.length
      return text
    }
    if (typeof value === 'bigint') return String(value)
    if (typeof value !== 'object' || value === null) {
      return typeof value === 'function' || typeof value === 'symbol' ? undefined : value
    }
    if (ArrayBuffer.isView(value)) return `[${value.byteLength} bytes]`
    if (depth >= MAX_DEPTH) return '[nested too deeply to show]'
    const entries: [string, unknown][] = []
    for (const key of Object.keys(value)) {
      if (room.left <= 0) {
        entries.push(['…', '[more not shown]'])
        break
      }
      room.left -= key.length
      entries.push([cut(visible(key), 1000), plain((value as Record<string, unknown>)[key], room, depth + 1)])
    }
    return Array.isArray(value) ? entries.map(([, item]) => item) : Object.fromEntries(entries)
  } catch {
    return '[unreadable]'
  }
}
