import { FILE_MENTION_RE } from '@/lib/file-mention-token'
import { findMentions } from '@/lib/mentions/token'
import { keptReferences } from '@/lib/pasted-keys/store'
import { skillTokenRe } from '@/lib/slash-commands'

/**
 * The tokens a draft can hold, as the composer shows them: a function
 * (`@fn(…)`), a file (`#file(…)`), a skill (`/skill:…`), a worker's item
 * (`@kanban(id="…")`) or a kept secret, by the sentence that refers to it. The
 * token is the saved form, so a chip keeps its `source` untouched and a draft
 * reads the same in every composer.
 */
export type ComposerTokenKind =
  | 'function'
  | 'file'
  | 'skill'
  | 'mention'
  | 'secret'

/** The editor's node for every kind of token: `{ kind, source }`. */
export const COMPOSER_TOKEN_NODE = 'composer-token'

export type ComposerSegment =
  | { type: 'text'; text: string }
  | { type: ComposerTokenKind; source: string }

interface TokenRange {
  type: ComposerTokenKind
  start: number
  end: number
}

export interface TokenOptions {
  /**
   * The text is still being typed: a skill id at the end of a line may go on,
   * so it becomes a chip only once whitespace follows. Loaded text is finished.
   */
  typing?: boolean
}

const FUNCTION_TOKEN_RE = /@fn\([^)\s]+\)/g

/**
 * The code spans in one line: tokens inside them are literal. An escaped
 * backtick counts too, as in the classic composer.
 */
function codeSpans(text: string): Array<{ start: number; end: number }> {
  const spans: Array<{ start: number; end: number }> = []
  let index = 0
  while (index < text.length) {
    if (text[index] !== '`') {
      index += 1
      continue
    }
    const start = index
    while (text[index] === '`') index += 1
    const length = index - start
    for (let at = index; at < text.length; ) {
      if (text[at] !== '`') {
        at += 1
        continue
      }
      const run = at
      while (text[at] === '`') at += 1
      if (at - run === length) {
        spans.push({ start, end: at })
        index = at
        break
      }
    }
  }
  return spans
}

/**
 * Every token in `text`, in order, none overlapping and none inside code. A
 * token never spans lines, so an unclosed `#file(` leaves what follows alone.
 */
export function findComposerTokens(
  text: string,
  options: TokenOptions = {},
): TokenRange[] {
  let offset = 0
  return text.split('\n').flatMap((line) => {
    const start = offset
    offset += line.length + 1
    return findLineTokens(line, options).map((token) => ({
      ...token,
      start: token.start + start,
      end: token.end + start,
    }))
  })
}

function findLineTokens(line: string, options: TokenOptions): TokenRange[] {
  const found: TokenRange[] = []
  let start = 0
  // Code first, then each stretch beside it by itself: an open `#file(` in
  // code would otherwise reach for the bracket of a token after it.
  for (const code of [
    ...codeSpans(line),
    { start: line.length, end: line.length },
  ]) {
    found.push(...findTokensBetween(line, start, code.start, options))
    start = code.end
  }
  return found
}

function findTokensBetween(
  line: string,
  from: number,
  to: number,
  { typing = false }: TokenOptions,
): TokenRange[] {
  const text = line.slice(from, to)
  const found: TokenRange[] = []
  const add = (type: ComposerTokenKind, index: number, source: string) =>
    found.push({
      type,
      start: from + index,
      end: from + index + source.length,
    })
  for (const m of text.matchAll(FUNCTION_TOKEN_RE)) {
    add('function', m.index, m[0])
  }
  // Behind the last bracket none can end, so many open ones cost nothing.
  const closed = text.slice(0, text.lastIndexOf(')') + 1)
  for (const m of closed.matchAll(FILE_MENTION_RE)) {
    if (m[1]!.trim()) add('file', m.index, m[0])
  }
  for (const m of text.matchAll(skillTokenRe())) {
    const next = line[from + m.index + m[0].length] ?? ''
    if (typing && !/\s/.test(next)) continue
    add('skill', m.index, m[0])
  }
  for (const m of findMentions(text)) add('mention', m.index, m.token)
  for (const { from: at, to: end } of keptReferences(text)) {
    add('secret', at, text.slice(at, end))
  }
  let end = 0
  return found
    .sort((a, b) => a.start - b.start)
    .filter((token) => {
      if (token.start < end) return false
      end = token.end
      return true
    })
}

/** `text` as runs of words and tokens; joined, they are `text` again. */
export function splitComposerTokens(
  text: string,
  options?: TokenOptions,
): ComposerSegment[] {
  const segments: ComposerSegment[] = []
  let cursor = 0
  for (const { type, start, end } of findComposerTokens(text, options)) {
    if (start > cursor) {
      segments.push({ type: 'text', text: text.slice(cursor, start) })
    }
    segments.push({ type, source: text.slice(start, end) })
    cursor = end
  }
  if (cursor < text.length) {
    segments.push({ type: 'text', text: text.slice(cursor) })
  }
  return segments
}
