/**
 * How the words in the field look while they are written: as they will in the conversation, with their marks still
 * there. Every letter stays where it is, so what comes out, put together, is the text.
 */

import { closeOf, FENCE, INLINE, type Names, trimUrl, whoAt } from './parse'

/** `mark`: what is not said, only put around it. */
export type As = 'mark' | 'strong' | 'em' | 'del' | 'code' | 'link' | 'name' | 'quote'

export interface Look {
  text: string
  as: readonly As[]
}

const BEGINS = /^(\s*(?:[-*•]|\d{1,9}[.)])\s+|#{1,6}\s+)/

function words(source: string, names: Names, as: readonly As[], out: Look[]): void {
  const put = (text: string, ...more: As[]) => text && out.push({ text, as: [...as, ...more] })
  let at = 0
  for (const found of source.matchAll(INLINE)) {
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

/** Null: nothing in it looks other than it is typed. */
export function lookOf(text: string, names: Names): Look[] | null {
  const lines = text.split('\n')
  const out: Look[] = []
  for (let i = 0; i < lines.length; i++) {
    if (i > 0) out.push({ text: '\n', as: [] })
    const line = lines[i]
    const fence = FENCE.exec(line)
    if (fence) {
      const end = closeOf(lines, i, fence[1])
      out.push({ text: line, as: ['mark'] })
      for (const code of lines.slice(i + 1, end)) out.push({ text: '\n', as: [] }, { text: code, as: ['code'] })
      if (end < lines.length) out.push({ text: '\n', as: [] }, { text: lines[end], as: ['mark'] })
      i = end
      continue
    }
    const quote = /^(?:\s*>)+ ?/.exec(line)?.[0] ?? ''
    const begins = BEGINS.exec(line.slice(quote.length))?.[0] ?? ''
    const as: As[] = [...(quote ? (['quote'] as const) : []), ...(begins.startsWith('#') ? (['strong'] as const) : [])]
    if (quote + begins) out.push({ text: quote + begins, as: ['mark'] })
    words(line.slice(quote.length + begins.length), names, as, out)
  }
  return out.some((o) => o.as.length > 0) ? out : null
}
