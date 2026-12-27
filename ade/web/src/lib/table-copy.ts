import { escapeHtml, inlineMarkdown, plainText } from '@/lib/markdown-copy'
import { cleanHtml } from '@/lib/markdown-html'

/*
 * A rendered Markdown table as text to paste elsewhere. Adapted from T3 Code's
 * `markdownClipboard.ts` (see ade/NOTICE). Merged cells and blocks inside a
 * cell are left out: Markdown tables have neither.
 */

const rowsOf = (table: HTMLTableElement): HTMLTableCellElement[][] =>
  [...table.rows].map((row) => [...row.cells])

function alignOf(cell: HTMLTableCellElement | undefined): string {
  const align = cell?.style.textAlign || cell?.getAttribute('align') || ''
  return /^(?:left|center|right)$/.test(align) ? align : ''
}

const SEPARATORS: Record<string, string> = {
  left: ':---',
  center: ':---:',
  right: '---:',
}

export function tableToMarkdown(table: HTMLTableElement): string {
  const line = (cells: string[]) => `| ${cells.join(' | ')} |`
  const [header = [], ...body] = rowsOf(table)
  const content = (cells: HTMLTableCellElement[]) =>
    line(cells.map((cell) => inlineMarkdown(cell, { inCell: true }).trim()))
  return [
    content(header),
    line(header.map((cell) => SEPARATORS[alignOf(cell)] ?? '---')),
    ...body.map(content),
  ].join('\n')
}

/** A spreadsheet runs a cell that starts like this as a formula. */
const FORMULA_START = /^\s*[=+\-@＝＋－＠]/
/** A signed number with at most a unit ("-1,200.50", "+5 %", "-$3", "-4 ms"),
    or only signs: nothing to run, and a quote would spoil it. */
const SIGNED_VALUE =
  /^(?:[+-]\s?\p{Sc}?(?:\d[\d.,\s]*|\.\d+)(?:e[+-]?\d+)?\s?[\p{L}\p{Sc}°%]*|[+-]+)$/iu

const isFormula = (text: string) =>
  FORMULA_START.test(text) && !SIGNED_VALUE.test(text)

function csvField(text: string): string {
  // Where a comma writes decimals, a spreadsheet begins a new cell at ";" and
  // doesn't look at our quotes, so what follows one is guarded as well. The
  // "'" is the spreadsheet's own mark for "this is text".
  const value = text
    .split(/([;\t])/)
    .map((part, index) =>
      isFormula(index === 0 ? part : part.replace(/^[\s"]+/, ''))
        ? `'${part}`
        : part,
    )
    .join('')
  // Quoted too when code ends in a space, so a reader keeps it.
  return /[",;\t\r\n\u2028\u2029]/.test(value) || value !== value.trim()
    ? `"${value.replaceAll('"', '""')}"`
    : value
}

export const tableToCsv = (table: HTMLTableElement): string =>
  rowsOf(table)
    .map((cells) => cells.map((cell) => csvField(plainText(cell))).join(','))
    .join('\n')

// Inline and the same in both themes: mail and editors drop stylesheets, and a
// copy from the dark theme still has to read on a white page.
const CELL_STYLE =
  'border:1px solid #d0d7de;padding:6px 12px;vertical-align:top'
const HEADER_STYLE = `${CELL_STYLE};background-color:#f6f8fa;color:#1f2328;font-weight:600`

/** Markup with its own look, so mail, documents and wikis paste a table. */
export function tableToHtml(table: HTMLTableElement): string {
  const [header = [], ...body] = rowsOf(table)
  const row = (tag: 'th' | 'td', cells: HTMLTableCellElement[]) => {
    const content = cells.map((cell) => {
      // Said for a header too: a paste target would centre it.
      const align = alignOf(cell) || (tag === 'th' ? 'left' : '')
      const style = `${tag === 'th' ? HEADER_STYLE : CELL_STYLE}${align && `;text-align:${align}`}`
      return `<${tag} style="${style}">${cleanHtml(cell.childNodes).trim()}</${tag}>`
    })
    return `    <tr>${content.join('')}</tr>`
  }
  return [
    '<table style="border-collapse:collapse">',
    '  <thead>',
    row('th', header),
    '  </thead>',
    ...(body.length > 0
      ? ['  <tbody>', ...body.map((cells) => row('td', cells)), '  </tbody>']
      : []),
    '</table>',
  ].join('\n')
}

/** CJK, emoji, flags and keycaps take two columns in a chat's fixed-width
    font; symbols like ™ and ↔ take one unless a selector makes them emoji. */
const WIDE_GRAPHEME =
  /\p{Emoji_Presentation}|\ufe0f|\p{Regional_Indicator}|\u20e3|[\u1100-\u115f\u2e80-\u3029\u302e-\u3098\u309b-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff00-\uff60\uffe0-\uffe6\u{16fe0}-\u{16fe3}\u{16ff0}-\u{191d2}\u{1aff0}-\u{1b2fb}\u{20000}-\u{2fffd}\u{30000}-\u{3fffd}]/u

function columnsOf(text: string): number {
  if (/^[ -~]*$/.test(text)) return text.length
  let columns = 0
  for (const { segment } of new Intl.Segmenter().segment(text)) {
    columns += WIDE_GRAPHEME.test(segment) ? 2 : 1
  }
  return columns
}

function pad(text: string, width: number, align: string): string {
  const gap = width - columnsOf(text)
  const left =
    align === 'right' ? gap : align === 'center' ? Math.floor(gap / 2) : 0
  return ' '.repeat(left) + text + ' '.repeat(gap - left)
}

/**
 * Columns lined up with spaces, for chat apps that know no tables. The text is
 * a code fence (Slack and WhatsApp show it in a fixed-width font); an app that
 * takes HTML pastes a code block.
 */
export function tableToChatText(table: HTMLTableElement): {
  text: string
  html: string
} {
  const rows = rowsOf(table)
  const texts = rows.map((cells) => cells.map(plainText))
  const widths = (texts[0] ?? []).map((_, column) =>
    Math.max(1, ...texts.map((cells) => columnsOf(cells[column] ?? ''))),
  )
  const line = (cells: string[]) =>
    widths
      .map((width, column) =>
        pad(cells[column] ?? '', width, alignOf(rows[0][column])),
      )
      .join('  ')
      .trimEnd()
  const [header = [], ...body] = texts
  const aligned = [
    line(header),
    widths.map((width) => '-'.repeat(width)).join('  '),
    ...body.map(line),
  ].join('\n')
  const longest = Math.max(
    2,
    ...(aligned.match(/`+/g) ?? []).map((run) => run.length),
  )
  const fence = '`'.repeat(longest + 1)
  return {
    text: `${fence}\n${aligned}\n${fence}`,
    html: `<pre>${escapeHtml(aligned)}</pre>`,
  }
}
