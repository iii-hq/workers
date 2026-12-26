/**
 * Dictated text, fitted to what stands around the place it goes to: the
 * spaces at its edges, its first letter and its last full stop. Nothing
 * between them is touched. A recogniser hears a sentence and writes it as
 * one, with a capital and a full stop, also when it is the middle of another.
 */

export interface Around {
  before: string
  after: string
  /** In a code block, what was heard goes in as it is. */
  code?: boolean
}

const WORD = /[\p{L}\p{M}\p{N}]/u
/** Written without spaces between the words. */
const SPACELESS = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]/u
/** What runs on into the next word. */
const OPENS = /(?:[\s([{<@#/\\_-]|(?:^|\s)[$£])$/u
/** What follows a word without a space; a dot does so unless a name begins with it, as `.env` does. */
const CLOSES = /^(?:[\s,;:!?…)\]}>%]|\.(?![\p{L}\p{N}_]))/u
/** Opening quotes with what closes each, in English, German, French and Swiss text. */
const QUOTES: [string, string][] = [['„', '“”'], ['“', '”'], ['‚', '‘’'], ['‘', '’'], ['«', '»'], ['»', '«'], ['‹', '›'], ['›', '‹']]
/** The same on either side, one or several: the second one closes. */
const PAIRED = ['"', '`', '*', '~']
/** French: `l'avion`, `qu'il`. */
const ELISION = /(?:^|[^\p{L}])(?:[cdjlmnst]|(?:jus|lors|puis|quoi)?qu)['’]$/iu
/** A line that so far is only the mark of a list, a task, a heading or a quote. */
const MARKER = /(?:^|\n)[ \t]*(?:(?:[-*+]|\d+[.)])[ \t]+(?:\[[ xX]\][ \t]+)?|#{1,6}[ \t]+|>[ \t]*)$/u
const SENTENCE_END = /[.!?…。！？]["'’”»)\]]*$/u
/** With these the dot belongs to the word: `etc.`, `p.m.`, `U.S.`, `z. B.`. */
const SHORT = /(?:^|[\s(])(?:etc|vs|approx|mr|mrs|ms|dr|prof|st|inc|ltd|corp|usw|bzw|ca|evtl|ggf|inkl|nr|vgl|sog|bzgl|\p{L}\.(?:\s?\p{L}\.)*\s?\p{L})\.$/iu
/** After any of them a sentence may end, also after `J.` and `no.`. */
const MAYBE_SHORT = /(?:^|[\s(])(?:(?!I\.)\p{L}|[Nn]o)\.$/u
/** Nothing of this says whether a sentence ended before it. */
const SMILEYS = /(?:[\s\uFE0F\u200D]|\p{Extended_Pictographic}|\p{Emoji_Modifier})+$/u
/** A path, an address or a file: written as it is. */
const LITERAL = /[/\\@_]|:\S|\.[\p{L}\p{N}]/u
const TITLE = /^(?:Mr|Mrs|Ms|Dr|Prof|St)\.?$/
/** English writes these with a capital wherever they stand. */
const ALWAYS_CAPITAL =
  /^(?:Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday|January|February|March|April|June|July|August|September|October|November|December|Christmas|Easter|English|German|French|Italian|Spanish|Swiss|European|American|British|Chinese|Japanese)(?:['’]?s)?$/

/** Left out: what Dutch, French, Spanish or Italian has too, as `is`, `on`, `me`, `he`, `of`, `we`, `want`, `has`, `but`, `i`. */
const ENGLISH = new Set(
  'the and are were to it that this with for you not have would can could should does did what when where which who how then there they she if from by please my your their him need get just about into some because after before again here know think take make'.split(' '),
)
const GERMAN = new Set(
  'der die das den dem des beim und ist sind war nicht ein eine einen einem einer zu mit auf für von ich du er sie es wir ihr auch noch aber oder wenn dann dass wie wer wo schon mal bitte habe hat haben wird werden kann soll muss im zum zur bei nach über mir mich dir dich'.split(' '),
)

/** Above zero for English, below for German, as far as small words tell. */
function leaning(text: string): number {
  let english = /[äöüß]/i.test(text) ? -1 : 0
  for (const word of text.toLowerCase().match(/\p{L}+/gu) ?? []) {
    if (ENGLISH.has(word)) english += 1
    if (GERMAN.has(word)) english -= 1
  }
  return english
}

/**
 * What was said counts first, then what stands before it. Words both have
 * (was, will, an, am) tell nothing. German's nouns have capitals, so there,
 * and where nothing tells, a capital stays.
 */
const isEnglish = (heard: string, before: string): boolean => (leaning(heard) || leaning(before)) > 0

const lineOf = (before: string): string => before.slice(before.lastIndexOf('\n') + 1)

/** What would close each quote that is open at the end of `line`, the inner one last. */
function openQuotes(line: string): string[] {
  const open: string[] = []
  for (const [part] of line.matchAll(/([`*~"])\1*|[^`*~"]/gu)) {
    const inner = open.at(-1)
    // In code nothing else counts.
    if (inner?.startsWith('`') && part !== inner) continue
    if (inner?.includes(part)) open.pop()
    else if (PAIRED.includes(part[0])) open.push(part)
    else {
      const closing = QUOTES.find(([opening]) => opening === part)?.[1]
      if (closing) open.push(closing)
    }
  }
  return open
}

/** Straight single quotes are apostrophes too: one opens at a word's start only. */
const singleOpen = (line: string): boolean =>
  (line.match(/(?:^|[\s([{])'(?=\S|$)/gu)?.length ?? 0) > (line.match(/\S'(?=[\s.,;:!?)\]}]|$)/gu)?.length ?? 0)

/** The mark at the edge of what stands before, whole: `**` is one. */
const markBefore = (before: string): string => /([`*~"])\1*$/u.exec(before)?.[0] ?? before.at(-1) ?? ''
const markAfter = (after: string): string => /^([`*~"])\1*/u.exec(after)?.[0] ?? after[0] ?? ''

/** Whether `mark`, standing right behind `before`, closes what was opened there. */
function closesQuote(mark: string, before: string): boolean {
  const line = lineOf(before)
  if (mark === "'") return singleOpen(line) || /\S$/u.test(line)
  if (openQuotes(line).at(-1)?.includes(mark)) return true
  // An apostrophe closes nothing and opens nothing: it belongs to its word.
  return !PAIRED.includes(mark[0]) && !QUOTES.some(([opening]) => opening === mark)
}

const isQuote = (mark: string): boolean =>
  mark === "'" || PAIRED.includes(mark[0]) || QUOTES.some(([opening, closing]) => opening === mark || closing.includes(mark))

function begins(before: string): 'a sentence' | 'in one' | 'perhaps' {
  // A file or a mention leads the line; the sentence begins behind it.
  const line = lineOf(before).replace(/\uFFFC/gu, '')
  if (/^\s*$/u.test(line) || MARKER.test(line)) return 'a sentence'
  const mark = markBefore(line)
  // Behind an opening quote either is right: what was quoted decides.
  if (isQuote(mark) && !closesQuote(mark, line.slice(0, -mark.length))) return 'perhaps'
  const said = line.replace(SMILEYS, '')
  if (/[([{]$/u.test(said)) return begins(said.slice(0, -1)) === 'in one' ? 'in one' : 'perhaps'
  if (said === '') return 'a sentence'
  if (!SENTENCE_END.test(said)) return 'in one'
  return SHORT.test(said) || MAYBE_SHORT.test(said) ? 'perhaps' : 'a sentence'
}

/** It stands with a capital in the middle of a sentence: a name. */
function isName(word: string, texts: string[]): boolean {
  return texts.some((text) => {
    for (let at = text.indexOf(word); at >= 0; at = text.indexOf(word, at + 1)) {
      const whole = !WORD.test(text[at - 1] ?? ' ') && !WORD.test(text[at + word.length] ?? ' ')
      if (whole && begins(text.slice(0, at)) === 'in one') return true
    }
    return false
  })
}

function withCase(text: string, { before, after }: Around): string {
  const word = /^[^\s,;:!?]+/u.exec(text)?.[0] ?? ''
  const first = String.fromCodePoint(text.codePointAt(0) ?? 0)
  const rest = text.slice(first.length)
  // API, iPhone, N8, src/main.ts: written the way they are for a reason.
  if (/[\p{Lu}\p{N}]/u.test(word.slice(first.length)) || LITERAL.test(/^\S+/u.exec(text)?.[0] ?? '')) return text
  const at = begins(before)
  if (at === 'perhaps') return text
  if (at === 'a sentence') return first.toUpperCase() + rest
  const bare = word.replace(/\.$/, '')
  const keeps =
    /^I(?:['’]\p{L}+)?$/u.test(bare) || TITLE.test(word) || ALWAYS_CAPITAL.test(bare) || isName(bare, [before, after, text])
  if (keeps || !isEnglish(text, before.slice(-300))) return text
  return first.toLowerCase() + rest
}

function withoutStop(text: string, { before, after }: Around): string {
  const next = /^[ \t]*(.)/u.exec(after)?.[1] ?? ''
  // The mark that stands there ends the sentence; a question or a shout stays one.
  if (/[.!?]/.test(next) && (text.endsWith('.') || text.endsWith(next))) return text.replace(/(?<![.!?…])[.!?]$/u, '')
  if (!/[\p{Ll},;:)]/u.test(next) || SHORT.test(text)) return text
  // A sentence of its own in brackets keeps its stop.
  if (next === ')' && begins(before) !== 'in one') return text
  return text.replace(/(?<![.!?…])\.$/u, '')
}

export function fit(heard: string, around: Around): string {
  if (around.code) return heard
  const { before, after } = around
  let text = heard.trim()
  if (!text) return ''
  const left = before.at(-1) ?? ''
  const right = after[0] ?? ''
  // Inside a word it is a part of it.
  if (WORD.test(left) && WORD.test(right) && !SPACELESS.test(left)) return text

  text = withoutStop(withCase(text, around), around)

  const [marked, marks] = [markBefore(before), markAfter(after)]
  // Between two of the same, `**|**`, it is what they are there for.
  const wrapped = marked === marks && (PAIRED.includes(left) || left === "'")
  // In a path, `src/|/index.ts`, nothing is parted.
  const glued = left !== '' && !/\s/u.test(left) && /^(?:[/\\]|\.[\p{L}\p{N}_])/u.test(after)
  const runsOn =
    !left ||
    wrapped ||
    OPENS.test(before) ||
    (isQuote(marked) && !closesQuote(marked, before.slice(0, -marked.length))) ||
    ELISION.test(before) ||
    /^(?:[,;:!?…)\]}]|\.(?![\p{L}\p{N}_]))/u.test(text) ||
    SPACELESS.test(left) ||
    SPACELESS.test(text[0])
  const closes =
    !right ||
    wrapped ||
    glued ||
    CLOSES.test(after) ||
    (isQuote(marks) && closesQuote(marks, before)) ||
    SPACELESS.test(right) ||
    SPACELESS.test(text.at(-1) ?? '')
  return `${runsOn ? '' : ' '}${text}${closes ? '' : ' '}`
}
