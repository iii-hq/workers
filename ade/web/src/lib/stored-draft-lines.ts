/**
 * Lines put into a draft that is only stored text: Markdown, with nobody to
 * break a line in a list as an editor does.
 */

const ITEM =
  /^((?:[ \t]*>[ \t]?)*)([ \t]*)(?:[-*+]|(\d{1,9})([.)]))([ \t]+)(\[[ xX]\][ \t]+)?/

/** What the `count`th line below `line` starts with to stay in its list or quote. */
function continued(line: string, count = 1): string {
  const [, quote, indent, number, dot, space, task] = line.match(ITEM) ?? []
  // Not the item's first line: the same indentation keeps it in there.
  if (space === undefined) {
    return line.match(/^(?:[ \t]*>[ \t]?)*[ \t]*/)?.[0] ?? ''
  }
  const marker = number
    ? `${Number(number) + count}${dot}`
    : line.slice((quote + indent).length)[0]
  return `${quote}${indent}${marker}${space}${task ? '[ ] ' : ''}`
}

/** Spoken lines behind `before`, and what is `after` them with its numbers right. */
function inLines(
  before: string,
  words: string,
  after: string,
): { lines: string; after: string } {
  const line = before.slice(before.lastIndexOf('\n') + 1)
  if (isInCode(before) || continued(line) === '') return { lines: words, after }
  // An empty item or quoted line would end the list.
  const [first, ...rest] = words.split(/\n+/)
  const lines = [first, ...rest.map((each, i) => continued(line, i + 1) + each)]
  const [, quote = '', indent = '', number] = line.match(ITEM) ?? []
  if (number === undefined || rest.length === 0) {
    return { lines: lines.join('\n'), after }
  }
  let next = Number(number) + rest.length
  let listed = true
  const [own, ...below] = after.split('\n')
  const numbered = below.map((each) => {
    const item = each.match(ITEM)
    const same = item?.[1] === quote && item[2] === indent && item[3]
    if (listed && same) {
      next += 1
      const at = (quote + indent).length
      return each.slice(0, at) + next + each.slice(at + String(item[3]).length)
    }
    // Deeper lines belong to an item; anything else ends the list.
    listed &&= /^[ \t]/.test(each.slice(quote.length + indent.length))
    return each
  })
  return { lines: lines.join('\n'), after: [own, ...numbered].join('\n') }
}

/** Where `offset` in `was` is in `is`, which only has other numbers in front of its lines. */
function renumbered(was: string, is: string, offset: number): number {
  const line = was.slice(0, offset).split('\n').length - 1
  const toEnd = was.slice(offset).split('\n')[0].length
  return (
    is
      .split('\n')
      .slice(0, line + 1)
      .join('\n').length - toEnd
  )
}

export const isInCode = (before: string) =>
  (before.match(/^[ \t]*(```|~~~)/gm)?.length ?? 0) % 2 === 1

/** A place in a stored draft; not `found`, it is the end of it. */
export interface StoredSpot {
  text: string
  before: string
  after: string
  found: boolean
}

/** The draft with `words` there, and where its files stand in it then. */
export function writeInto(
  { text, before, after: rest, found }: StoredSpot,
  words: string,
  files: ReadonlyMap<string, number> | undefined,
  behindIt: ReadonlySet<string> | undefined,
): { text: string; files?: ReadonlyMap<string, number> } {
  // On the line that closes a code block they would open it again.
  const last = before.slice(before.lastIndexOf('\n') + 1)
  const closes = /^[ \t]*(?:```|~~~)[ \t]*$/.test(last) && !isInCode(before)
  const said = closes ? `\n${words.trimStart()}` : words
  const { lines, after } = inLines(before, said, rest)
  const written = (before + lines).length
  const behind = text.length - rest.length
  const move = (id: string, offset: number) => {
    if (!found) return Math.min(offset, text.length)
    // A message put back since can have moved it in front.
    return behindIt?.has(id) && offset >= behind
      ? written + renumbered(rest, after, offset - behind)
      : Math.min(offset, before.length)
  }
  const moved = new Map(
    [...(files ?? [])].map(([id, at]) => [id, move(id, at)]),
  )
  return {
    text: before + lines + after,
    ...(moved.size > 0 ? { files: moved } : {}),
  }
}
