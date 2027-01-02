import { MAX_LENGTH } from './typeset'

/** The delimiters, the end of a line before a blank one, and the escape that
 *  keeps `\\[` literal. */
const TOKEN = /\\\\|\\[[\]]|\n(?=[ \t\r]*\n)/g
/** A lone TeX operator, which Markdown reads as the underline of a heading.
 *  Longer runs are left to Markdown. */
const UNDERLINE_BREAK = /\n(?=[ \t]*[=-][ \t]*\r?$)/gm
/** A line that starts another block: a list item, a quote or a heading. What
 *  holds one is not one formula. */
const BLOCK_START =
  /^[ \t]*(?:[-+*][ \t]+[^ \t\r\n]|\d{1,9}[.)][ \t]|>|#{1,6}[ \t])/m
const QUOTE_OR_HEADING_START = /^[ \t]*(?:>|#{1,6}[ \t])/
/** Only indentation and list markers: here a `\[` can open a block. */
const BLOCK_PLACE = /^[ \t]*(?:(?:[-+*]|\d{1,9}[.)])[ \t]+)*$/
/** The lookbehinds find a comment's `%`, not a literal `\%`, on the line
 *  before. */
const OPERATOR_AFTER_COMMENT =
  /(\n(?=[ \t]*[=-][ \t]*\r?(?:\n|$))(?<=(?<!\\)(?:\\\\)*%[^\n]*\n)[ \t]*)([=-])([ \t]*(?:\r?\n[ \t]*)?)/g
const OPERATOR_BREAK =
  /\r?\n(?=[ \t]*[=-][ \t]*\r?(?:\n|$))(?<!(?<!\\)(?:\\\\)*%[^\n]*\n)/g

const spaces = (text: string) => ' '.repeat(text.length)

/** Whether an underline starts in `start..end`; asked in document order, so
 *  the scan is linear. */
function underlineFinder(text: string) {
  let next = -2
  return (start: number, end: number) => {
    if (next !== -1 && next < start) {
      UNDERLINE_BREAK.lastIndex = start
      next = UNDERLINE_BREAK.exec(text)?.index ?? -1
    }
    return next !== -1 && next < end
  }
}

/** A formula at the same length, with no lone operator left on a line of its
 *  own. After a comment, which ends with its line, the operator joins the line
 *  below instead; `-` moves up to its term, as `- y` would start a list. */
function joined(tex: string): string {
  return tex
    .replace(
      OPERATOR_AFTER_COMMENT,
      (_, before: string, operator: string, gap: string) =>
        before +
        (operator === '-' ? spaces(gap) + operator : operator + spaces(gap)),
    )
    .replace(OPERATOR_BREAK, spaces)
}

/**
 * `markdown` with the line break before a lone `=` or `-` line of a `\[ …`
 * formula spaced out, at the same offsets. Such a line would end the paragraph
 * as a heading, and the formula with it. One whose `\[` and `\]` have lines of
 * their own is a block and needs none of this, like `$$`. `withoutCode` gives
 * the text with its code as spaces; it is asked only when there is such a line.
 *
 * From T3 Code (MIT, Copyright (c) 2026 T3 Tools Inc., see `ade/NOTICE`),
 * changed: a block needs both, and one with a backtick is no formula here.
 */
export function withWholeDisplayMath(
  markdown: string,
  withoutCode: (markdown: string) => string,
): string {
  if (!markdown.includes('\\[')) return markdown
  // Between two delimiters of one paragraph, however they pair up: most
  // formulas have no such line.
  const hasUnderline = underlineFinder(markdown)
  let previous = -1
  let found = false
  for (const { 0: text, index } of markdown.matchAll(TOKEN)) {
    if (text === '\n') previous = -1
    else if (text !== '\\\\') {
      found = previous !== -1 && hasUnderline(previous, index)
      if (found) break
      previous = index + 2
    }
  }
  if (!found) return markdown

  // A delimiter in code is text, so formulas are paired without it.
  const splitsFormula = underlineFinder(markdown)
  let opened = -1
  let whole = ''
  let copied = 0
  for (const { 0: text, index } of withoutCode(markdown).matchAll(TOKEN)) {
    if (text === '\n') {
      // Code is blanked like a blank line, and ends a formula like one.
      opened = -1
    } else if (opened === -1) {
      if (text === '\\[') opened = index
    } else if (text === '\\]') {
      const start = opened + 2
      const lineStart = markdown.lastIndexOf('\n', opened) + 1
      opened = -1
      if (!splitsFormula(start, index)) continue
      const lineEnd = markdown.indexOf('\n', start)
      const before = markdown.slice(lineStart, start - 2)
      const isBlock =
        BLOCK_PLACE.test(before) &&
        markdown.slice(start, lineEnd).trim() === '' &&
        /^[ \t]*$/.test(
          markdown.slice(markdown.lastIndexOf('\n', index) + 1, index),
        ) &&
        /^[ \t\r]*(?:\n|$)/.test(markdown.slice(index + 2))
      if (
        isBlock ||
        // A heading is one line long.
        QUOTE_OR_HEADING_START.test(before) ||
        BLOCK_START.test(markdown.slice(lineEnd + 1, index)) ||
        markdown.slice(start, index).includes('`')
      ) {
        continue
      }
      whole +=
        markdown.slice(copied, start) + joined(markdown.slice(start, index))
      copied = index
    }
  }
  return whole + markdown.slice(copied)
}

const OPEN_TOKEN = /\\[\\$]|\$\$|\\[[\]]|\n(?=[ \t\r]*\n)/g

/**
 * The same while a reply is written, for the formula at its end that isn't
 * closed yet: half of an equation doesn't stand there as a heading until the
 * rest has come.
 */
export function withOpenDisplayMath(
  markdown: string,
  withoutCode: (markdown: string) => string,
): string {
  if (!/\$\$|\\\[/.test(markdown)) return markdown
  if (!underlineFinder(markdown)(0, markdown.length)) return markdown
  let open: { closer: string; start: number; isBlock: boolean } | undefined
  for (const { 0: text, index } of withoutCode(markdown).matchAll(OPEN_TOKEN)) {
    if (text === '\n') {
      // Only a block goes on after a blank line.
      if (!open?.isBlock) open = undefined
    } else if (open) {
      if (text === open.closer) open = undefined
    } else if (text === '$$' || text === '\\[') {
      const start = index + 2
      const lineStart = markdown.lastIndexOf('\n', index) + 1
      open = {
        closer: text === '$$' ? '$$' : '\\]',
        start,
        isBlock:
          BLOCK_PLACE.test(markdown.slice(lineStart, index)) &&
          /^[ \t\r]*(?:\n|$)/.test(markdown.slice(start)),
      }
    }
  }
  if (!open || markdown.length - open.start > MAX_LENGTH) return markdown
  return markdown.slice(0, open.start) + joined(markdown.slice(open.start))
}
