/*
 * The first patterns are T3 Code's (`apps/web/src/hooks/useBroadcastMode.ts`),
 * wider where they missed a detail and tighter where they would hide iii's
 * function ids, this machine's address or a shell's `$1`.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

/** From one offset in a text to another. */
export type Span = readonly [start: number, end: number]

const CURRENCY =
  'CHF|EUR|GBP|USD|JPY|CAD|AUD|NZD|SEK|NOK|DKK|PLN|CZK|INR|BRL|CNY'
// Bounded, and never begun inside a number: text of digits alone stays fast.
const AMOUNT = String.raw`(?<!\d[,.'’\u00a0\u202f]?)\d[\d,.'’\u00a0\u202f]{0,32}`

// A code editor draws each space as \u00a0.
const PATTERNS = [
  // Emails, in any alphabet, also as an address writes them
  String.raw`[\p{L}\p{M}\p{N}_.+%-]{1,64}(?:@|%40)(?!\d+\.\d+\.\d+-)[\p{L}\p{M}\p{N}.-]{1,190}\.\p{L}[\p{L}\p{M}]{1,23}`,
  // IPv6 with an IPv4 end, IPv4 (not this machine's own), IPv6: a digit and
  // at least two groups, since `cafe::fade` is a function
  String.raw`(?<!\w)(?:[\da-f]{0,4}:){2,7}(?:\d{1,3}\.){3}\d{1,3}\b`,
  String.raw`\b(?!127\.|0\.0\.0\.0\b)(?:\d{1,3}\.){3}\d{1,3}\b`,
  String.raw`(?<!\w|::)(?=[a-f:]{0,40}\d)(?!::1?(?![\w:]))(?:[\da-f]{1,4}(?::[\da-f]{1,4}){7}|(?:[\da-f]{1,4}(?::[\da-f]{1,4}){0,6})?::(?:[\da-f]{1,4}(?::[\da-f]{1,4}){0,6})?)(?![\w:])`,
  // Phone numbers with their country (not the date in a line a diff adds)
  String.raw`(?<![\w+])\+(?!\d{4}-\d\d-)[1-9](?:[ \u00a0()./-]{0,2}\d){7,14}(?!\w)`,
  // Keys by their prefix, signed tokens (JWT)
  String.raw`\b(?:sk[-_](?=[\w-]{0,200}\d)|[rs]k_live_|gh[pousr]_|github_pat_|glpat-|xox[baprs]-|xapp-|whsec_|ya29\.|xai-|gsk_|hf_(?=[a-z\d]{20})|AIza|A[KS]IA(?=[A-Z\d]{16}\b)|tskey-|npm_(?=[a-z\d]{20}))[\w-]{8,}`,
  String.raw`(?<![\w-])eyJ[\w-]{8,}\.[\w-]{4,}(?:\.[\w-]*)?`,
  // A name and password in an address
  String.raw`\b[a-z][a-z\d+.-]{1,20}:\/\/[^\s\/:@]{0,64}:[^\s\/]{1,128}@`,
  // What stands after "password:", "SECRET_ACCESS_KEY=" or "Bearer"; quoted
  // to its closing quote, also with the escapes of JSON inside JSON. A count
  // of tokens and a type are no secrets.
  String.raw`\b\w{1,40}_key=["']?(?=[\w-]{0,200}\d)[\w-]{16,}`,
  String.raw`\bauthorization\\?["']?:\s{0,3}\\?["']?basic\s+[\w+\/=-]{6,}`,
  String.raw`\bbearer\s+[\w.+\/%=~-]{6,}`,
  String.raw`\b[\w-]{0,64}?(?:api[_-]?key|(?:access|private|encryption|signing)[_-]?key|secret|token(?!s|iz|_?(?:usage|count|limit|budget|type))|passw(?:or)?d|pwd|passphrase|credential(?!s))[\w-]{0,32}\\?["']?\s{0,20}(?:=>|=(?!=)|:(?!:))\s{0,20}(?:\\"(?:[^"\\\n]|\\(?!")){1,20000}|"(?:[^"\\\n]|\\.){1,20000}|\\?'[^'\n]{1,20000}|(?![\w.:]{1,200}\((?:[\w.&?!\[\]]{0,64}[,)\s]|["'({\[]|\x60|$)|\$\{?\w+\}?(?:\s|$))(?:(?<==)[^\s"'<>(){}\[\],;][^\s"'<>]{5,}|(?!(?:string|undefined|unknown|boolean|number|null|true|false)\b)(?:[^\s"'<>(){}\[\],;][^\s"'<>]{5,200}(?=\s{0,20}$|\s{1,20}#)|[^\s"'<>(){}\[\],;]{6,})))`,
  // A private key in its file: from its first line to its last, and each line
  // of it where they stand apart, as in an editor (a hash is all hex)
  '-----BEGIN[A-Z\\s]{1,40}PRIVATE\\sKEY-----[^-]{0,20000}(?:-----END[A-Z\\s]{1,40}PRIVATE\\sKEY-----)?',
  String.raw`^[ \u00a0\t+-]{0,40}(?![\da-f]{60,76}(?:\s|$))(?=[a-z+\/]{0,75}\d)[a-z\d+\/]{60,76}={0,2}[ \u00a0\t]{0,8}$`,
  // Amounts of money
  String.raw`(?:US\$|\$US|[€£¥₹]|\b(?:${CURRENCY}))\s?${AMOUNT}(?:\s?(?:[kmb]|bn|million|billion)\b)?`,
  String.raw`\$\s?(?:\d{2,}|\d(?=[.,]\d)|\d(?=\s?(?:[kmb]|bn|million|billion)\b)|\d(?=(?:\s?\/\s?|\s(?:a|per)\s)(?:hour|day|week|month|mo|year|yr|user|seat)\b))[\d,.'’\u00a0\u202f]*(?:\s?(?:[kmb]|bn|million|billion)\b)?`,
  String.raw`${AMOUNT}\s?(?:US\$|\$US\b|[€£¥₹]|(?:${CURRENCY})\b)`,
].map((source) => new RegExp(source, 'gimu'))

function wordPattern(words: readonly string[]): RegExp[] {
  if (words.length === 0) return []
  // macOS writes the ë of a file's name as two characters.
  const forms = words.flatMap((word) => [
    word.normalize('NFC'),
    word.normalize('NFD'),
  ])
  // Each by itself, and found from every place: "New York" doesn't use up what
  // "York City" begins with.
  return [...new Set(forms)].map((word) => {
    const source = word
      .split(/\s+/)
      .map((part) => part.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&'))
      // A line break may stand in for a space.
      .join('\\s+')
    return new RegExp(`(?=(?<word>${source}))`, 'giu')
  })
}

/**
 * What broadcast mode hides in a text: what the patterns find, and `words` in
 * any case. Each is searched for by itself, so that hiding "Ana" never leaves
 * the rest of ana@example.com readable; overlapping finds become one.
 */
export function sensitiveFinder(
  words: readonly string[],
): (text: string) => Span[] {
  const patterns = [...PATTERNS, ...wordPattern(words)]
  return (text) => {
    const found: [number, number][] = []
    for (const pattern of patterns)
      for (const match of text.matchAll(pattern)) {
        const { length } = match.groups?.word ?? match[0]
        if (length > 0) found.push([match.index, match.index + length])
      }
    found.sort((a, b) => a[0] - b[0])
    const spans: [number, number][] = []
    for (const span of found) {
      const last = spans.at(-1)
      if (last && span[0] <= last[1]) last[1] = Math.max(last[1], span[1])
      else spans.push(span)
    }
    return spans
  }
}
