/**
 * From T3 Code (packages/client-runtime/src/state/subagentDisplay.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: only the preview of what a chat said last, read from the
 * start of a long text once its links are words, and cut with the browser's
 * own segmenter instead of T3's grapheme tables.
 */
const MAX_PREVIEW_LENGTH = 280
/** Read for a preview, links aside: an answer can be very long. */
const MAX_READ_LENGTH = 4_000

/**
 * Markdown as the text it stands for, lines kept. Headings and bullets are
 * read per line, so this runs before anything joins the lines: after that a
 * `#` in a sentence looks like a heading.
 */
function markdownText(markdown: string): string {
  if (!/[#*`_-]/.test(markdown)) return markdown
  return (
    markdown
      .replace(/^[ \t]*[-*][ \t]+/gm, '')
      .replace(/^[ \t]{0,3}#{1,6}[ \t]+(?=\S)/gm, '')
      // Odd parts are code spans, where `*` and `_` are literal.
      .split(/(`[^`\n]+`)/)
      .map((part, index) =>
        index % 2 === 1
          ? part.slice(1, -1)
          : part
              .replace(/`/g, '')
              // Delimiters must hug words, which leaves globs, products and snake_case alone.
              .replace(
                /(?<![\w*\\/])(\*{2,3})(?=[^\s*/])([^\n]+?)(?<=[^\s*/])\1(?![\w*/])/g,
                '$2',
              )
              .replace(
                /(?<![\w*\\/])([*_])(?=[\p{L}\p{N}"'(])([^*_\n]+?)(?<=[^\s*_/])\1(?![\w*/])/gu,
                '$2',
              ),
      )
      .join('')
  )
}

/** Links as their words. Before the text is cut: an address can be very long. */
function withoutLinks(markdown: string): string {
  // Brackets that are no link are matched and kept whole: retrying from each `[` is quadratic.
  return markdown.replace(
    /!?\[([^\]]+)(?:$|\](\((?:\\.|[^\\()]|\((?:\\.|[^\\()])*\))*\))?)/g,
    (match, label: string, destination?: string) =>
      destination === undefined ? match : label,
  )
}

/** What a chat said last, as plain text on one line, cut short. */
export function subagentCardPreview(
  detail: string | null | undefined,
): string | null {
  if (!detail) return null
  const said = withoutLinks(detail).trim()
  const text = markdownText(said.slice(0, MAX_READ_LENGTH))
    .replace(/\s+/gu, ' ')
    .trim()
  if (!text) return null
  if (text.length <= MAX_PREVIEW_LENGTH)
    return said.length > MAX_READ_LENGTH ? `${text}…` : text
  let end = 0
  // The last whole grapheme that fits; the slice bounds the work on a long text.
  const segments = new Intl.Segmenter(undefined, {
    granularity: 'grapheme',
  }).segment(text.slice(0, MAX_PREVIEW_LENGTH + 64))
  for (const { index, segment } of segments) {
    if (index + segment.length > MAX_PREVIEW_LENGTH) break
    end = index + segment.length
  }
  return `${text.slice(0, end).trimEnd()}…`
}
