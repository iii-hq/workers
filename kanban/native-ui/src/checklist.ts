/**
 * "Done means": the checklist an agent or a person wrote in a ticket's
 * description, read out of it to be shown as what has to be true. Pure: no
 * `iii`.
 */

export interface Criterion {
  /** Markdown, on one line. */
  text: string
  met: boolean
}

export interface DoneMeans {
  criteria: Criterion[]
  /** The description without the list, and without a title that only named it. */
  rest: string
}

const FENCE = /^ {0,3}(`{3,}|~{3,})/
const BOX = /^\s*(?:[-*+]|\d{1,9}[.)])\s+\[([ xX])\]\s+(.*)$/
const NAMED = /\b(?:done|acceptance|criteria)\b/i
const BLANK = /^\s*$/

/** The words of a line that is a title (`## Done`, `**Done means**`, `Done means:`), or null. */
function titleOf(line: string): string | null {
  // A step has a deadline: what long hostile lines could make slow is not a pattern here.
  const text = line.trim()
  if (text.length > 200) return null
  if (/^#{1,6}\s/.test(text)) return text.replace(/^#+/, '')
  if (/^\*\*[^*]+\*\*:?$/.test(text)) return text
  return text.length <= 60 && /^[^#*>`|-][^|]*:$/.test(text) ? text : null
}

interface Block {
  start: number
  /** Past its last line. */
  end: number
  /** The line of its title, or -1. */
  title: number
  named: boolean
  criteria: Criterion[]
}

function blocksOf(lines: readonly string[]): Block[] {
  const out: Block[] = []
  let fence = ''
  let open: Block | null = null
  // The last line with words, and whether it is a title.
  let before = -1
  lines.forEach((line, i) => {
    const mark = FENCE.exec(line)?.[1]
    if (fence) {
      if (mark && mark[0] === fence[0] && mark.length >= fence.length && BLANK.test(line.trim().slice(mark.length)))
        fence = ''
      before = i
      return
    }
    if (BLANK.test(line)) return
    const box = BOX.exec(line)
    if (box) {
      if (!open) {
        const title = before >= 0 ? titleOf(lines[before]) : null
        open = {
          start: i,
          end: i,
          title: title !== null ? before : -1,
          named: title !== null && NAMED.test(title),
          criteria: [],
        }
        out.push(open)
      }
      open.criteria.push({ text: box[2].trim(), met: box[1] !== ' ' })
      open.end = i + 1
    } else if (open && !mark && /^\s{2,}\S/.test(line)) {
      // The rest of a long item, on the next line.
      const item = open.criteria[open.criteria.length - 1]
      item.text = `${item.text} ${line.trim()}`
      open.end = i + 1
    } else {
      open = null
      if (mark) fence = mark
    }
    before = i
  })
  return out
}

/** The checklist under a title that speaks of done, acceptance or criteria, or else the first; null without one. */
export function doneMeans(description: string): DoneMeans | null {
  // Most descriptions have none: no line is read then.
  if (!/\[[ xX]\]/.test(description)) return null
  const lines = description.split(/\r?\n/)
  const blocks = blocksOf(lines).filter((b) => b.criteria.some((c) => c.text))
  const block = blocks.find((b) => b.named) ?? blocks[0]
  if (!block) return null
  let { start, end } = block
  while (end < lines.length && BLANK.test(lines[end])) end += 1
  // A title over nothing else goes with its list.
  if (block.title >= 0 && (block.named || end === lines.length || titleOf(lines[end]) !== null)) start = block.title
  const rest = [...lines.slice(0, start), ...lines.slice(end)].join('\n').trim()
  return { criteria: block.criteria.filter((c) => c.text), rest }
}
