/**
 * Marks at the end of what is written. The app's field does not say where its caret is or what is selected, so a mark
 * goes around the last word. After a space it begins where one writes on, and pressed again it ends.
 */
import { format, type Mark, marksAt, newLine } from '../../ui/src/format'

export type { Mark }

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

export const labelOf = (mark: Mark) => MARKS.find((m) => m.mark === mark)?.label ?? ''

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

/** What a person typed, after `before`: a new line at the end of a list or a quote goes on with it, or ends it. */
export const goesOn = (before: string, typed: string): string =>
  (typed === `${before}\n` && newLine(atEnd(before))?.text) || typed

export function withMark(text: string, mark: Mark): string {
  if (!isPair(mark)) return format(atEnd(text), mark).text
  const put = PAIRS[mark]
  // Nothing was written in it: it goes away again.
  if (isOn(text, mark)) return text.endsWith(put) ? text.slice(0, -put.length) : `${text.trimEnd()}${put}`
  const word = /\S*$/.exec(text)?.[0] ?? ''
  const before = text.slice(0, text.length - word.length)
  // Around it already: they go. Nothing to put them around: they begin.
  const isMarked = word.length > 2 * put.length && word.startsWith(put) && word.endsWith(put)
  if (isMarked) return before + word.slice(put.length, -put.length)
  // What other marks begin before the word stays outside, as it ends after it.
  const [, open, rest] = /^([(*_~`]*)(.*)$/s.exec(word) ?? ['', '', word]
  if (!/[\p{L}\p{N}]/u.test(rest)) return `${text}${/[^\s(*_~`]$/.test(text) ? ' ' : ''}${put}`
  return open && rest.endsWith(open) ? `${before}${put}${word}${put}` : `${before}${open}${put}${rest}${put}`
}

/** Ends the marks that were begun with a button and left open, in the line that each stands in. */
export function closed(text: string, begun: ReadonlySet<Mark>): string {
  const ends = [...begun].filter(isPair)
  const close = (line: string) =>
    (/^\s*```/.test(line) ? [] : ends)
      .filter((mark) => isOn(line, mark))
      // The last one that began ends first.
      .sort((a, b) => line.lastIndexOf(PAIRS[b]) - line.lastIndexOf(PAIRS[a]))
      .reduce((done, mark) => {
        const put = PAIRS[mark]
        return done.trimEnd().endsWith(put) ? done.trimEnd().slice(0, -put.length) : `${done.trimEnd()}${put}`
      }, line)
  return ends.length > 0 ? text.split('\n').map(close).join('\n').trim() : text
}

/** Null: that is no address. */
export function withLink(text: string, typed: string, word = lastWord(text)): string | null {
  const address = /^(https?:\/\/|mailto:)/i.test(typed.trim()) ? typed.trim() : `https://${typed.trim()}`
  if (!/^(https?:\/\/[^\s/()]+\.?[^\s()]*|mailto:[^\s()]+@[^\s()]+)$/i.test(address)) return null
  return word ? `${text.slice(0, -word.length)}[${word.replace(/\s+/g, ' ')}](${address})` : `${text}${address}`
}

/** The word a link is put on. */
export const lastWord = (text: string) => /[^\s[\]()]+$/.exec(text)?.[0] ?? ''
