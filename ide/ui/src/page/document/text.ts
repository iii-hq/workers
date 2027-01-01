/* The Markdown of the `document` worker, made ready to be shown in parts. Its
   converter escapes what a text says, so an unescaped `<br>`, `<a id>` or
   `[^1]` outside code is always its own: a break in a table cell, the target
   of a link, a note. */

export interface PreparedText {
  body: string
  /** The notes of `body`, as a plain list. Markdown's own notes would show
      only beside their mark, which may be in another part. */
  notes: string
  /** Only the beginning of the text. */
  cut: boolean
  /** A mark in `body` leads to a note that was not read. */
  notesMissing: boolean
}

const NOTES_CHARS = 50_000
/** A fence, also one that begins a list item or stands in a quote. */
export const FENCE = /^(?:[ >]|- |\d+\. )*(`{3,})/
const NOTE = /^\[\^(\d+)\]: ?/
const OWN_MARK = /<br>|<a id="[^"<>]*"><\/a>|\[\^(\d+)\]/y

export function prepareText(markdown: string, max: number): PreparedText {
  const lines = markdown.split('\n')
  const notesFrom = startOfNotes(lines)
  const body: string[] = []
  const notes = new Map<string, string[]>()
  let note: string[] = []
  let fence = ''
  let size = 0
  let cut = false
  const shown = new Set<string>()

  for (const [at, line] of lines.entries()) {
    const inFence = fence !== ''
    const mark = FENCE.exec(line)?.[1]
    if (mark !== undefined) {
      if (fence === '') fence = mark
      // A closing fence is at least as long, and nothing follows it.
      else if (mark.length >= fence.length && line.trimEnd().endsWith(mark)) fence = ''
    }
    const isCode = inFence || fence !== ''
    if (at >= notesFrom) {
      const start = isCode ? null : NOTE.exec(line)
      if (start === null) note.push(isCode ? line.slice(4) : clean(line.slice(4)))
      else {
        note = [clean(line.slice(start[0].length))]
        notes.set(start[1], note)
      }
      continue
    }
    if (cut) continue
    if (size + line.length > max) {
      cut = true
      const left = max - size
      // The line before took all there was.
      if (left <= 0) continue
      if (isCode || !line.startsWith('|')) body.push(isCode ? line.slice(0, left) : clean(line.slice(0, cutAt(line, left)), shown))
      // Of a row only its first values would show: it goes as a whole. A header
      // is all there is of its table, so it shows the columns that fit.
      else if (lines[at + 1]?.startsWith('| --- |')) body.push(...firstColumns(line, left).map((row) => clean(row, shown)))
      continue
    }
    size += line.length + 1
    body.push(isCode ? line : clean(line, shown))
  }

  // The notes of what is shown; all of them when that is everything.
  const wanted = cut ? [...shown].filter((id) => notes.has(id)) : [...notes.keys()]
  const list: string[] = []
  let left = NOTES_CHARS
  let missing = [...shown].some((id) => !notes.has(id))
  for (const id of wanted) {
    const text = `\\[${id}\\] ${notes.get(id)?.join('\n').trimEnd() ?? ''}`
    left -= text.length
    if (left < 0) {
      missing = true
      break
    }
    list.push(text)
  }
  return { body: body.join('\n').replace(/\n+$/, ''), notes: list.join('\n\n'), cut, notesMissing: missing }
}

/** The line where the notes begin. The converter writes them last, each once:
    a paragraph before them that looks like one is text. */
function startOfNotes(lines: string[]): number {
  const seen = new Map<string, number>()
  /** The lines of the notes so far, and how many of them are none after all. */
  let found: number[] = []
  let wrong = 0
  for (const [at, line] of lines.entries()) {
    const id = NOTE.exec(line)?.[1]
    if (id !== undefined) {
      wrong = Math.max(wrong, (seen.get(id) ?? -1) + 1)
      seen.set(id, found.length)
      found.push(at)
    } else if (line !== '' && !line.startsWith('    ') && found.length > 0) {
      seen.clear()
      found = []
      wrong = 0
    }
  }
  return found[wrong] ?? lines.length
}

/** The beginning of a table whose header is too long, or of its first cell. */
function firstColumns(header: string, max: number): string[] {
  let columns = 0
  let end = 0
  for (let at = 1; at < header.length; at++) {
    if (header[at] === '\\') at++
    // Each column takes six characters more in the line below.
    else if (header[at] === '|') {
      if (at + 3 + 6 * (columns + 1) > max) break
      columns++
      end = at + 1
    }
  }
  if (columns > 0) return [header.slice(0, end), `|${' --- |'.repeat(columns)}`]
  const cell = header.slice(2)
  return [cell.slice(0, cutAt(cell, Math.max(0, max - 2)))]
}

/** Where a line ends that has to fit into `max` characters: between two words
    when there is a place near, and never inside a character or an escape. */
export function cutAt(line: string, max: number): number {
  if (line.length <= max) return line.length
  for (let at = line.lastIndexOf(' ', max); at > Math.max(0, max - 200); at = line.lastIndexOf(' ', at - 1)) {
    // What follows may begin a line, where a dash or a number would be a list.
    if (/\p{L}/u.test(line[at + 1])) return at
  }
  let end = max
  if (/[\ud800-\udbff]/.test(line[end - 1])) end--
  let slashes = 0
  while (line[end - 1 - slashes] === '\\') slashes++
  return end - (slashes % 2)
}

/** A line without the converter's own HTML, its note marks as plain text.
    Escaped characters and code stay as they are. */
function clean(line: string, marks?: Set<string>): string {
  let out = ''
  let from = 0
  let at = 0
  while (at < line.length) {
    const char = line[at]
    if (char === '\\') at += 2
    else if (char === '`') {
      const end = afterCode(line, at)
      // Two stray backticks in two cells are no code: the border of a cell is
      // between them. Code in one cell can hold a `|`.
      if (line.startsWith('|') && line.slice(at, end).includes(' | ')) at++
      else at = end
    }
    else if (char === '<' || char === '[') {
      OWN_MARK.lastIndex = at
      const found = OWN_MARK.exec(line)
      if (found === null) {
        at++
        continue
      }
      out += line.slice(from, at)
      if (found[1] !== undefined) {
        out += `\\[${found[1]}\\]`
        marks?.add(found[1])
      } else if (found[0] === '<br>') out += ' '
      at += found[0].length
      from = at
    } else at++
  }
  return from === 0 ? line : out + line.slice(from)
}

/** Where the code that starts at `at` ends; right after its backticks when
    nothing closes them. */
function afterCode(line: string, at: number): number {
  let end = at
  while (line[end] === '`') end++
  const ticks = end - at
  for (let next = line.indexOf('`', end); next !== -1; next = line.indexOf('`', next)) {
    const start = next
    while (line[next] === '`') next++
    if (next - start === ticks) return next
  }
  return end
}
