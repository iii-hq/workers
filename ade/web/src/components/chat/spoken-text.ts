/** Said in one go: the rest of a long answer is read in the chat. */
const MAX_SPOKEN = 600

/** Code is seen, not heard: each fenced block becomes two words. */
function withoutBlocks(markdown: string): string[] {
  let fence: string | null = null
  return markdown.split('\n').flatMap((line) => {
    // A backtick after the first ones: code within the line, not a fence.
    const mark = /^\s*(?:(?:[-*+>]|\d+[.)])\s+)*(`{3,}(?!.*`)|~{3,})/.exec(
      line,
    )?.[1]
    if (fence !== null) {
      if (mark?.startsWith(fence)) fence = null
      return []
    }
    if (!mark) return [line]
    fence = mark
    return ['Code block.']
  })
}

/** Stands for a piece of code: a character nobody writes. */
const CODE = '\uE000'

/** A line whose code is taken out. */
const spokenProse = (prose: string) =>
  prose
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, (_, alt: string) =>
      alt ? `Picture: ${alt}.` : 'Picture.',
    )
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/\s*\|\s*/g, ', ')
    .replace(/(\*\*|__|~~)(?=\S)(.+?)\1/g, '$2')
    .replace(/(^|[\s(])([*_])(?=\S)(.+?)\2(?=[\s).,;:!?]|$)/g, '$1$3')

function spokenLine(line: string): string {
  // The line under a table's head, and a rule.
  if (/^[|:*_ \t-]+$/.test(line) && /-{3}|\*{3}|_{3}/.test(line)) return ''
  const isRow = /^\s*\|.*\|\s*$/.test(line)
  const sign = /^\s*(?:(?:#{1,6}|>|[-*+]|\d+[.)])\s+)+(?:\[[ xX]\]\s+)?/.exec(
    line,
  )
  const bare = isRow
    ? line.trim().slice(1, -1)
    : line.slice(sign?.[0].length ?? 0)
  // Code within the line keeps its signs: out of the way, and back again.
  const code: string[] = []
  const words = spokenProse(
    bare.replace(/`+([^`]+)`+/g, (_, one: string) => {
      code.push(one)
      return CODE
    }),
  )
    .replaceAll(CODE, () => code.shift() ?? '')
    .trim()
  // A title, an item and a row are sentences of their own.
  const alone = sign !== null || isRow
  return alone && /[\p{L}\p{N})]$/u.test(words) ? `${words}.` : words
}

/** The words of `markdown`, without the signs around them. */
export function spokenText(markdown: string): string {
  const words = withoutBlocks(markdown)
    .map(spokenLine)
    .join(' ')
    .replace(/\s+/g, ' ')
    .trim()
  if (words.length <= MAX_SPOKEN) return words
  const start = words.slice(0, MAX_SPOKEN)
  const end = [start.lastIndexOf('. ') + 1, start.lastIndexOf(' ')].find(
    (one) => one > MAX_SPOKEN / 2,
  )
  return `${start.slice(0, end)} … The rest is in the chat.`
}
