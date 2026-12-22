/** What a chat would be told for a question, in words and in size. */

import type { LeftOut, Matched, Preview, Told } from './api'

/** The text as Markdown, with the words that `is` strong and its own signs as they are written. */
export function marked(text: string, is: (word: string) => boolean): string {
  let out = ''
  let strong = false
  for (const part of text.replace(/\s+/g, ' ').match(/[\p{L}\p{N}]+|[^\p{L}\p{N}]+/gu) ?? []) {
    const on = /^[\p{L}\p{N}]/u.test(part) && is(part.toLowerCase())
    if (on !== strong) out += '**'
    strong = on
    out += part.replace(/[\\`*_[\]<>~|&$]/g, '\\$&')
  }
  if (strong) out += '**'
  return out.replace(/^([#>+-])/, '\\$1').replace(/^(\d+)([.)])/, '$1\\$2')
}

/** The text of a memory with the question's words in it strong. */
export function shown(line: Told): string {
  const words = new Set(line.by.filter((w) => !w.near).map((w) => w.word.toLowerCase()))
  return marked(line.memory.text, (word) => words.has(word))
}

const quoted = (words: readonly Matched[]): string =>
  words
    .slice(0, 3)
    .map((w) => `“${w.word}”`)
    .join(', ')

/** How the question found it, when its own words don't show it; null when they do. */
export function through(by: readonly Matched[]): string | null {
  if (by.some((w) => !w.near)) return null
  return by.length ? `through ${quoted(by)}, not in its words` : 'close in meaning'
}

/** Why one that is close is not told. */
export function whyNot(why: LeftOut, by: readonly Matched[]): string {
  switch (why) {
    case 'one_word':
      return by.length ? `Only ${quoted(by)} in common, and it takes two words` : 'Only one word in common'
    case 'weak':
      return 'Too far from the question'
    case 'ended':
      return 'It ran out'
    case 'newer':
      return 'Another one says something newer'
    case 'same':
      return 'Another one says the same'
    case 'limit':
      return 'Better ones took every place'
    case 'budget':
      return 'There was no room left'
  }
}

/** About as many tokens as a text is worth: four letters each. */
export const tokens = (text: string): number => Math.ceil(text.length / 4)

export interface Size {
  /** What says how memory works, the rules, the pinned ones, the ones the question brought. */
  works: number
  rules: number
  always: number
  asked: number
  all: number
}

/** What each part of what a chat is told weighs, line by line; `rules` are the texts of its rules. */
export function sizeOf(p: Preview, rules: readonly string[]): Size {
  const ruled = new Set(rules.flatMap((r) => r.split('\n')).map((l) => l.trim()))
  const size: Size = { works: 0, rules: 0, always: 0, asked: 0, all: 0 }
  // The rules go twice: when the chat starts, and with each message.
  for (const line of `${p.section}\n${p.message}`.split('\n')) {
    const text = line.trim()
    if (!text) continue
    const told = p.told.find((t) => text.includes(t.memory.text))
    const n = tokens(text)
    size[told ? (told.memory.pinned ? 'always' : 'asked') : ruled.has(text) ? 'rules' : 'works'] += n
    size.all += n
  }
  return size
}
