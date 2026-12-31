/**
 * Marks at the end of what is written. The app's field does not say where its caret is, so a mark goes where one
 * writes on: pressed once it begins, pressed again it ends.
 */
import { format, type Mark, marksAt } from '../../ui/src/format'

const PAIRS = { bold: '**', italic: '_', strike: '~~', code: '`' } as const
type Pair = keyof typeof PAIRS
const isPair = (mark: Mark): mark is Pair => mark in PAIRS

/** In the order they are offered. */
export const MARKS: readonly { mark: Mark; label: string }[] = [
  { mark: 'bold', label: 'Bold' },
  { mark: 'italic', label: 'Italic' },
  { mark: 'strike', label: 'Strike' },
  { mark: 'code', label: 'Code' },
  { mark: 'quote', label: 'Quote' },
  { mark: 'list', label: 'List' },
  { mark: 'link', label: 'Link' },
]

const atEnd = (text: string) => ({ text, from: text.length, to: text.length })

/** Whether what is written next stands inside the mark. */
export function isOn(text: string, mark: Mark): boolean {
  if (!isPair(mark)) return marksAt(atEnd(text)).has(mark)
  const put = PAIRS[mark]
  const line = text.slice(text.lastIndexOf('\n') + 1)
  let count = 0
  for (let at = line.indexOf(put); at >= 0; at = line.indexOf(put, at + put.length)) {
    // The one in snake_case marks nothing.
    const inWord = /[\p{L}\p{N}]$/u.test(line.slice(0, at)) && /^[\p{L}\p{N}]/u.test(line.slice(at + put.length))
    if (!inWord) count += 1
  }
  return count % 2 === 1
}

export function withMark(text: string, mark: Mark): string {
  if (!isPair(mark)) return format(atEnd(text), mark).text
  const put = PAIRS[mark]
  if (!isOn(text, mark)) return `${text}${/[^\s(*_~]$/.test(text) ? ' ' : ''}${put}`
  // Nothing was written in it: it goes away again.
  return text.endsWith(put) ? text.slice(0, -put.length) : `${text.trimEnd()}${put}`
}

/** Null: that is no address. */
export function withLink(text: string, typed: string): string | null {
  const address = /^(https?:\/\/|mailto:)/i.test(typed.trim()) ? typed.trim() : `https://${typed.trim()}`
  if (!/^(https?:\/\/[^\s/()]+\.?[^\s()]*|mailto:[^\s()]+@[^\s()]+)$/i.test(address)) return null
  const word = lastWord(text)
  return word ? `${text.slice(0, -word.length)}[${word}](${address})` : `${text}${address}`
}

/** The word a link is put on. */
export const lastWord = (text: string) => /[^\s[\]()]+$/.exec(text)?.[0] ?? ''
