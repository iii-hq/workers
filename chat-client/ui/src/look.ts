/**
 * How the words in the field look while they are written: as they will in the conversation, with their marks still
 * there. Every letter stays where it is, so what comes out, put together, is the text.
 */

import { closeOf, DEEPEST, FENCE, INLINE, type Names, trimUrl, whoAt } from './parse'

/** `mark`: what is not said, only put around it. */
export type As = 'mark' | 'strong' | 'em' | 'del' | 'code' | 'link' | 'name' | 'quote'

export interface Look {
  text: string
  as: readonly As[]
}

const QUOTE = /^\s*> ?/
const BEGINS = /^(\s*(?:[-*•]|\d{1,9}[.)])\s+|#{1,6}\s+)/

function words(source: string, names: Names, as: readonly As[], out: Look[]): void {
  const put = (text: string, ...more: As[]) => text && out.push({ text, as: [...as, ...more] })
  let at = 0
  let next = 0
  // `matchAll` makes the expression anew for each piece of a line, which takes the iii app's engine longer than all else.
  for (;;) {
    INLINE.lastIndex = next
    const found = INLINE.exec(source)
    if (!found) break
    next = INLINE.lastIndex
    if (found.index < at) continue
    const g = found.groups as Record<string, string | undefined>
    put(source.slice(at, found.index))
    at = found.index + found[0].length
    const inner = g.code ?? g.strong ?? g.del ?? g.wave ?? g.star ?? g.under
    if (inner !== undefined) {
      const mark = found[0].slice(0, (found[0].length - inner.length) / 2)
      const is = g.code !== undefined ? 'code' : g.strong ? 'strong' : (g.del ?? g.wave) ? 'del' : 'em'
      put(mark, 'mark')
      if (is === 'code') put(inner, is)
      else words(inner, names, [...as, is], out)
      put(mark, 'mark')
    } else if (g.href) {
      const label = found[0].indexOf(g.label as string)
      put(found[0].slice(0, label), 'mark')
      put(g.label as string, 'link')
      put(found[0].slice(label + (g.label as string).length), 'mark')
    } else if (g.url || g.mail) {
      const address = g.url ? trimUrl(g.url) : (g.mail as string)
      at = found.index + address.length
      put(address, 'link')
    } else if (g.person) {
      const who = whoAt(source, found.index + 1, g.person, names)
      at = who.end
      put(source.slice(found.index, at), ...(who.everyone || who.person ? (['name'] as const) : []))
    } else {
      const known = g.channel ? names.channels.has(g.channel.toLowerCase()) : names.emoji.has(g.emoji as string)
      put(found[0], ...(known ? (['name'] as const) : []))
    }
  }
  put(source.slice(at))
}

/** One line of the field each. */
function drawn(lines: readonly string[], names: Names, around: readonly As[], depth: number): Look[][] {
  const out: Look[][] = []
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    const fence = FENCE.exec(line)
    if (fence) {
      const end = closeOf(lines, i, fence[1])
      out.push([{ text: line, as: ['mark'] }])
      for (const code of lines.slice(i + 1, end)) out.push([{ text: code, as: [...around, 'code'] }])
      if (end < lines.length) out.push([{ text: lines[end], as: ['mark'] }])
      i = end
      continue
    }
    if (depth < DEEPEST && QUOTE.test(line)) {
      // What is quoted is read on its own, as in the conversation: a block of code in it is code.
      let end = i
      while (end < lines.length && QUOTE.test(lines[end])) end++
      const marks = lines.slice(i, end).map((l) => (QUOTE.exec(l) as RegExpExecArray)[0])
      const inner = marks.map((mark, j) => lines[i + j].slice(mark.length))
      drawn(inner, names, depth ? around : [...around, 'quote'], depth + 1).forEach((words, j) => {
        const isMark = words[0]?.as.length === 1 && words[0].as[0] === 'mark'
        if (isMark) out.push([{ text: marks[j] + words[0].text, as: ['mark'] }, ...words.slice(1)])
        else out.push([{ text: marks[j], as: ['mark'] }, ...words])
      })
      i = end - 1
      continue
    }
    const begins = BEGINS.exec(line)?.[0] ?? ''
    const here: Look[] = begins ? [{ text: begins, as: ['mark'] }] : []
    words(line.slice(begins.length), names, begins.startsWith('#') ? [...around, 'strong'] : around, here)
    out.push(here)
  }
  return out
}

/** Null: nothing in it looks other than it is typed. */
export function lookOf(text: string, names: Names): Look[] | null {
  const lines = drawn(text.split('\n'), names, [], 0)
  const out = lines.flatMap((line, i) => (i > 0 ? [{ text: '\n', as: [] }, ...line] : line))
  return out.some((o) => o.as.length > 0) ? out : null
}
