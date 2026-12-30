/**
 * A file's place, as text: `@attachment(id="…")` where it stands, which is how
 * the iii app writes it and what iii's workers read (`crates/attachment-names`).
 *
 * Only a message on its way out and one that is read back know the mark. In
 * between, and in the composers, a file has its `offset` (`placement.ts`).
 */

import {
  DEFAULT_HARNESS_ID,
  getHarnessCatalog,
  harnessEntry,
} from '@/lib/harnesses'
import { findProseMentions, formatMention } from '@/lib/mentions/token'
import type { Attachment } from '@/types/chat'
import {
  isOffset,
  type PlacedFileBlock,
  type PlacedImageBlock,
} from './placement'

const NAME = 'attachment'

/**
 * Whether a message to `harness` goes out with marks: only when its worker says
 * that its agent reads them. Every other gets the files between the words, as
 * blocks (`placement.ts`).
 */
export const readsMarks = (harness: string = DEFAULT_HARNESS_ID): boolean =>
  harnessEntry(getHarnessCatalog(), harness).capabilities
    .attachment_mentions === true

/** Words that are a command or a heading while nothing stands before them. */
const LEADS = /^\s*[/!&#]\S*/
/** As `char::is_alphanumeric` in the workers' reader: a vowel sign counts too. */
const WORD = /[\p{Alphabetic}\p{N}_]/u

/**
 * `prompt` with a mark for each stored file that has a place in it, and `rest`,
 * whatever has a place too, moved along. A file keeps its place without a mark
 * in front of a command or in its name, where nobody would read one. Inside
 * code it has none any more: the words would be cut there, and a worker reads
 * each piece for itself, so the marks behind it could end up between backticks.
 */
export function writeMarks(
  prompt: string,
  files: readonly PlacedFileBlock[],
  rest: readonly PlacedImageBlock[] = [],
): { prompt: string; files: PlacedFileBlock[]; rest: PlacedImageBlock[] } {
  const start = LEADS.exec(prompt)?.[0].length ?? 0
  const wanted = files
    .map((file, index) => ({ index, at: file.offset, id: file.attachment_id }))
    .filter(
      (mark): mark is typeof mark & { at: number } =>
        isOffset(mark.at) && mark.at >= start,
    )
    .sort((a, b) => a.at - b.at || a.index - b.index)
  const put = (marks: typeof wanted) => {
    const at = new Map<number, number>()
    const moved: Array<{ from: number; by: number }> = []
    let out = ''
    let cursor = 0
    for (const mark of marks) {
      const place = Math.min(mark.at, prompt.length)
      out += prompt.slice(cursor, place)
      cursor = place
      // Right behind a letter nobody reads a mark, and right behind what leads
      // it would belong to that. The space is one of the words from then on.
      const before = /.$/su.exec(out)?.[0] ?? ''
      if (WORD.test(before) || (start > 0 && place === start)) out += ' '
      at.set(mark.index, out.length)
      out += formatMention(NAME, mark.id)
      moved.push({ from: place, by: out.length - place })
    }
    return { text: out + prompt.slice(cursor), at, moved }
  }
  const inWords = (marks: typeof wanted) => {
    const { text, at } = put(marks)
    const read = new Set(findProseMentions(text).map((m) => m.index))
    return marks.filter(({ index }) => read.has(at.get(index) ?? -1))
  }
  const { text, at, moved } = put(inWords(wanted))
  const inCode = (at: number) =>
    at > start && inWords([{ index: 0, at, id: 'x' }]).length === 0
  const along = <B extends { offset?: number }>(block: B): B => {
    const { offset } = block
    if (!isOffset(offset)) return block
    if (inCode(offset)) {
      const { offset: _, ...loose } = block
      void _
      return loose as B
    }
    const last = moved.filter(({ from }) => from <= offset).at(-1)
    return last ? { ...block, offset: offset + last.by } : block
  }
  return {
    prompt: text,
    files: files.map((file, index) => {
      if (!at.has(index)) return along(file)
      const { offset, ...marked } = file
      void offset
      return marked
    }),
    rest: rest.map(along),
  }
}

/**
 * The way back: `text` without the marks of `files`, each file at its mark's
 * place. A second mark of one file makes a second chip. The mark of a file that
 * is not among them, one from earlier in the conversation, stays in the words
 * and is drawn as its name.
 */
export function readMarks(
  text: string,
  files: readonly Attachment[] = [],
): { text: string; attachments: Attachment[] } {
  const byId = new Map(files.map((file) => [file.attachmentId, file]))
  const marks = findProseMentions(text).filter(
    ({ name, id }) => name === NAME && byId.has(id),
  )
  if (marks.length === 0) return { text, attachments: [...files] }
  const marked: Attachment[] = []
  const cuts: Array<{ to: number; length: number }> = []
  let out = ''
  let cursor = 0
  for (const { id, index, token } of marks) {
    const { trailing, ...file } = byId.get(id) as Attachment
    void trailing
    out += text.slice(cursor, index)
    cursor = index + token.length
    cuts.push({ to: cursor, length: token.length })
    const again = marked.filter((each) => each.attachmentId === id).length
    marked.push({
      ...file,
      ...(again > 0 ? { id: `${file.id}#${again + 1}` } : {}),
      offset: out.length,
    })
  }
  out += text.slice(cursor)
  const others = files
    .filter((file) => !marks.some(({ id }) => id === file.attachmentId))
    .map((file) => {
      const { offset } = file
      if (!isOffset(offset)) return file
      const gone = cuts.reduce(
        (sum, cut) => (cut.to <= offset ? sum + cut.length : sum),
        0,
      )
      return { ...file, offset: offset - gone }
    })
  const place = ({ offset }: Attachment) => offset ?? out.length
  return {
    text: out,
    attachments: [...marked, ...others].sort((a, b) => place(a) - place(b)),
  }
}
