import { type TextRange, WORD } from './phrase-words'

/**
 * What is quoted or code: no instruction of the person's. Fences and `>`
 * lines first, then code and quotes inside one line. A quote nobody closes
 * counts to the end of its line; a single one is an apostrophe then ('til).
 */
export function quotedRanges(text: string): TextRange[] {
  const ranges: TextRange[] = []
  let fence: { mark: string; start: number } | null = null
  let at = 0
  for (const line of text.split('\n')) {
    const end = at + line.length
    const mark = /^ {0,3}(`{3,}|~{3,})/.exec(line)?.[1]
    if (fence) {
      if (mark?.startsWith(fence.mark) && !line.trim().slice(mark.length)) {
        ranges.push({ start: fence.start, end })
        fence = null
      }
    } else if (mark) {
      fence = { mark, start: at }
    } else if (/^\s{0,3}>/.test(line)) {
      ranges.push({ start: at, end })
    } else {
      quotedInLine(line, at, ranges)
    }
    at = end + 1
  }
  if (fence) ranges.push({ start: fence.start, end: text.length })
  return ranges
}

const CLOSES: Record<string, string> = {
  '"': '"',
  '“': '”',
  '„': '“”"',
  '«': '»',
  '»': '«',
  '‹': '›',
  '›': '‹',
  '「': '」',
  "'": "'",
  '‘': '’',
  '‚': '‘’',
}

function quotedInLine(line: string, offset: number, ranges: TextRange[]) {
  // Looked for once and not found: no later one of its kind closes either.
  const open = new Set<string>()
  for (let i = 0; i < line.length; i += 1) {
    const char = line[i]
    if (char === '`') {
      let past = i
      while (line[past] === '`') past += 1
      const ticks = line.slice(i, past)
      const close = line.indexOf(ticks, i + ticks.length)
      // One that stays open is being written.
      const end = close < 0 ? line.length : close + ticks.length
      ranges.push({ start: offset + i, end: offset + end })
      i = end - 1
      continue
    }
    const closes = CLOSES[char]
    // An opening quote has no letter before it: "don't" and 5'' have none.
    if (!closes || open.has(char) || WORD.test(line[i - 1] ?? '')) continue
    let end = i + 1
    while (end < line.length && !closesAt(line, end, closes)) end += 1
    if (end === line.length && /['‘‚]/.test(char)) {
      open.add(char)
      continue
    }
    ranges.push({
      start: offset + i,
      end: offset + Math.min(end + 1, line.length),
    })
    i = end
  }
}

function closesAt(line: string, at: number, closes: string): boolean {
  if (!closes.includes(line[at])) return false
  // The apostrophe of a word inside: 'don't do that'.
  const inside = WORD.test(line[at - 1] ?? '') && WORD.test(line[at + 1] ?? '')
  return !(/['’]/.test(line[at]) && inside)
}
