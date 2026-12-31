const MASK = '•••'
/** More than a line shows, and a bound for a very long command. */
const MAX_CHARS = 4000

/** What a name that holds a credential ends in: approval-gate's list
 *  (`CREDENTIAL_ENDINGS` in its redact.rs), and `DB_PASS` or `MYSQL_PWD`. */
const NAME =
  '(?:pass(?:words?|word[-_]?confirm(?:ation)?|wd|code|phrase)|(?<=\\w[-_])(?:pass|pwd)|secrets?|(?<!page[-_]?)token|(?:access|api|auth|refresh)[-_]?tokens|jwt|bearer|(?:api|access|secret|private|ssh|signing|client)[-_]?keys?|private[-_]?key[-_]?pem|auth(?:orization|[-_]?headers?)?|credentials?|cookies?)'
/** Blanks inside one command: a line's end counts only after a backslash. */
const GAP = String.raw`(?:[ \t]|\\\r?\n)`
/** Any quote of `QUOTES`, also as `$'…'`. */
const QUOTE = String.raw`\$?(?:'\\''|'"'"'|\\"|['"])`
/** From an option to its value, past the quote of an option that opened one
 *  (`'-u' me:x`). */
const NEXT = String.raw`(?:(?<=\s${QUOTE}-[\w-]*)${QUOTE})?${GAP}+`

const NAMED = new RegExp(`${NAME}$`, 'i')
const ASSIGNED = new RegExp(`${NAME}=`, 'gi')
const OPTION = new RegExp(
  String.raw`(?<![\w-])(?!--?no-)-[\w-]*${NAME}${NEXT}(?!-)`,
  'gi',
)
/** Not the user name of an address: `://x-access-token:VALUE@`. */
const HEADER =
  /(?:authorization|cookie|api-?key|-(?:token|key|secret))(?<!:\/\/[^\s/]*)[ \t]*:(?!:)[ \t]*(?:(?:bearer|basic|token|digest|api-?key|key|bot|oauth)[ \t]+)?/gi
const SIGN_IN = new RegExp(
  String.raw`(?<=\s(?:${QUOTE})?)(?:--(?:proxy-)?user(?:=|${NEXT})|-[A-Za-z]*?[uU](?:${NEXT})?)`,
  'g',
)
/** `-p80:80` is a port anywhere. */
const DASH_P = new RegExp(
  String.raw`(?<=\s(?:${QUOTE})?)-p(?!\d+:\d)(?:=|${NEXT})?`,
  'g',
)
/** Up to a `-p` of sshpass's own. The prompt of its `-P` may be in quotes. */
const SSHPASS =
  /\bsshpass(?:[\s\\]+(?:-P[\s\\]+(?:'[^']*'|"[^"]*"|[^-\s'"\\][^\s\\]*)|-[^\s\\]+))*[\s\\]+\$?$/
/** `SKIP_AUTH=true` is a switch. */
const SWITCH = /^(?:true|false|null|none)$/
/** What stands for a password when the name is the key: `KEY:x-oauth-basic`. */
const NO_PASSWORD = '(?:x-oauth-basic|[xX])?'
/** The words of a value before the first one with a variable or a command in
 *  it. The `$` of `$'…'` is no variable. */
const LITERAL = /^(?:[^$`]|\$(?='))+(?=[\s;&|<>()]|$)/
/** Where a line was cut off, maybe with words after it. */
const CUT = String.raw`…(?!\S)`
/** `://user:VALUE@` and `https://VALUE@`, also cut off before the `@`. There a
 *  long name without a dot is no host, and a short number is a port. */
const ADDRESS = new RegExp(
  [
    String.raw`(?<=https?:\/\/)[^\s:/?#@'"]+(?=(?::${NO_PASSWORD})?@)`,
    String.raw`(?<=https?:\/\/)[^\s:/?#@'".]{16,}(?=(?::(?!\d{1,5}…)[^\s/?#'"]*)?${CUT})`,
    String.raw`(?<=:\/\/[^\s:/?#@'"]*:)(?!\d{1,5}…)[^\s/?#'"]+(?=@|${CUT})`,
  ].join('|'),
  'g',
)

/** A quote that is open at some place, and where the command read inside it
 *  starts. The first level is the text itself, with no quote. A command inside
 *  that one, `$(…)` or in backticks, reads until its end, then the `outer` one
 *  goes on. */
interface Level {
  quote: string
  from: number
  until?: string
  outer?: Level
}

/** `'\''` and `'"'"'` are a quote inside single quotes, `\"` is one inside
 *  double quotes. */
const QUOTES = new Set(["'", '"', "'\\''", `'"'"'`])
/** First a `'\''` once more in quotes, which opens and closes nothing. */
const IN_SINGLE =
  /'\\\\''|'\\''\\'\\'''\\''|'\\''|'"'"'|\\[^']|[<>][&|]|&>|[\s\S]/y
/** The apostrophe of a word (`couldn't`, `the users' box`, not `-p' x'`) opens
 *  nothing, and the `&` of `2>&1` ends nothing. */
const ELSEWHERE =
  /\\[\s\S]|(?<!-)\w'(?:[dmst]|ll|re|ve)?(?=\s)|[<>][&|]|&>|[\s\S]/y

/** The levels open where each character or escape begins, the outer one first. */
function levelsOf(text: string): Level[][] {
  const levels: Level[][] = []
  let open: Level[] = [{ quote: '', from: 0 }]
  let at = 0
  while (at < text.length) {
    levels[at] = open
    const inSingle = open.some((level) => level.quote === "'")
    const token = inSingle ? IN_SINGLE : ELSEWHERE
    token.lastIndex = at
    const read = token.exec(text)?.[0] ?? text[at]
    at += read.length
    const inDouble = open.some((level) => level.quote === '"')
    if (QUOTES.has(read) || (read === '\\"' && inDouble)) {
      const closed = open.findIndex((level) => level.quote === read)
      open =
        closed > 0
          ? open.slice(0, closed)
          : [...open, { quote: read, from: at }]
    } else if (/^(?:[;&|()`\n]|\\`)$/.test(read)) {
      const last = open[open.length - 1]
      let now: Level = { ...last, from: at }
      if (read === last.until && last.outer) now = last.outer
      else if (read === ')') now = last
      else if (read === '(' || read.endsWith('`'))
        now = { ...now, until: read === '(' ? ')' : read, outer: last }
      open = [...open.slice(0, -1), now]
    }
  }
  levels[at] = open
  return levels
}

/**
 * A command, or words around one, with `•••` for the passwords and tokens in
 * it: for a line that is on screen without anyone opening it. It knows the
 * common forms, not every one, so nothing may promise that no secret shows.
 * Never use it for what a person approves or opens: that is the whole text. A
 * word with a `$` or a backtick stays, because it is mostly a variable or a
 * command, and so does what follows it in the same value.
 *
 * `name` is the argument the text is the value of: one that names a credential
 * hides all of it.
 */
export function withoutSecrets(text: string, name = ''): string {
  if (text && NAMED.test(name)) return SWITCH.test(text) ? text : MASK
  const line = text.length > MAX_CHARS ? `${text.slice(0, MAX_CHARS)}…` : text
  const hidden: Array<[from: number, to: number, quotes: string]> = []
  const hide = (from: number, to: number) => {
    const value = LITERAL.exec(line.slice(from, to))?.[0]
    if (!value || SWITCH.test(value)) return
    const end = from + value.length
    // The part that stays closes the quotes the hidden part opened.
    const opened = end < to ? levelsAt(end).slice(levelsAt(from).length) : []
    hidden.push([from, end, opened.map(({ quote }) => quote).join('')])
  }

  // Read at the first match: most texts have none.
  let levels: Level[][] = []
  const levelsAt = (place: number) => {
    if (levels.length === 0) levels = levelsOf(line)
    let at = place
    while (!levels[at]) at--
    return levels[at]
  }
  const levelAt = (at: number) => levelsAt(at)[levelsAt(at).length - 1]
  /** Whether `at` is right after the quote that is open there. */
  const isFirst = (at: number) =>
    levelAt(at).quote !== '' && levelAt(at).from === at
  /** Where the command of a level starts. An escaped backtick may be a plain
   *  character, so what stands before it counts too. */
  const startOf = ({ from, until, outer }: Level) =>
    until === '\\`' && outer ? outer.from : from
  /** What stands before `at` in its own command. An option in quotes is a word
   *  of the command around them. */
  const before = (at: number) => {
    const level = levelAt(at)
    if (!isFirst(at)) return line.slice(startOf(level), at)
    const around = levelsAt(at)[levelsAt(at).length - 2]
    return line.slice(startOf(around), at - level.quote.length)
  }
  /** The value at `start`: one shell word, which the quotes around it end too,
   *  or everything inside those quotes (`whole`). A command in backticks ends
   *  both. */
  const valueAt = (start: number, whole = false): [number, number] => {
    const depth = levelsAt(start).length
    const { until = ')' } = levelAt(start)
    let at = start
    while (at < line.length) {
      const inside = levelsAt(at).length > depth
      if (!inside && until !== ')' && line.startsWith(until, at)) break
      if (!inside && !whole && /[\s;&|<>()]/.test(line[at])) break
      let next = at + 1
      while (!levels[next]) next++
      if (levels[next].length < depth)
        return at === start ? valueAt(next) : [start, at]
      at = next
    }
    return [start, at]
  }
  /** The value of an option: all of it in the quotes the option opened. */
  const valueAfter = ({ 0: lead, index }: RegExpExecArray) => {
    const start = index + lead.length
    return valueAt(start, isFirst(index) && levelAt(start) === levelAt(index))
  }
  /** Whether the name at `at` is in the first word inside quotes. */
  const opensQuotes = (at: number) =>
    levelAt(at).quote !== '' &&
    /^[\w.=-]*$/.test(line.slice(levelAt(at).from, at))

  for (const { 0: lead, index } of line.matchAll(ASSIGNED)) {
    // `-e "NAME=a b"` and `"--name=a b"` are one argument, `sh -c "NAME=a b"` a
    // command to run.
    const { quote, from } = levelAt(index)
    const argument =
      opensQuotes(index) &&
      (line[from] === '-' ||
        /(?:^|[\s'"])(?:env|export|-[\w-]*(?!c)\w)[\s=]+\$?$/.test(
          line.slice(0, from - quote.length),
        ))
    hide(...valueAt(index + lead.length, argument))
  }
  for (const match of line.matchAll(OPTION)) hide(...valueAfter(match))
  for (const { 0: lead, index } of line.matchAll(HEADER))
    hide(...valueAt(index + lead.length, opensQuotes(index)))
  for (const match of line.matchAll(SIGN_IN)) {
    if (!/\bcurl\b/.test(before(match.index))) continue
    const [start, end] = valueAfter(match)
    const colon = line.indexOf(':', start)
    const cut = line.slice(start, end).endsWith('…')
    if (colon < 0 || colon >= end) {
      // Cut off before its colon: the name may be the key.
      if (cut) hide(start, end)
      continue
    }
    const { quote, from } = levelAt(colon)
    const quoted = levelsAt(colon).length > levelsAt(start).length
    const to =
      quoted && line.slice(colon, end).endsWith(quote)
        ? end - quote.length
        : end
    // `-u KEY:` signs in with the key as the name, also when the word that
    // says so was cut off.
    const password = line.slice(colon + 1, to)
    if (
      new RegExp(`^${NO_PASSWORD}$`).test(password) ||
      (cut && 'x-oauth-basic'.startsWith(password.slice(0, -1)))
    )
      hide(quoted ? from : start, colon)
    else hide(colon + 1, to)
  }
  for (const match of line.matchAll(DASH_P)) {
    const { 0: lead, index } = match
    // Elsewhere it is a port, a folder or, in `mysql -p shop`, no password.
    const attached = /^-p=?$/.test(lead)
    if (
      /\slogin\s/.test(before(index)) ||
      SSHPASS.test(before(index)) ||
      (attached && /\b(?:mysql\w*|mariadb)\b/.test(before(index)))
    )
      hide(...valueAfter(match))
  }
  for (const { 0: value, index } of line.matchAll(ADDRESS))
    hide(index, index + value.length)

  let shown = ''
  let at = 0
  for (const [from, to, quotes] of hidden.sort((a, b) => a[0] - b[0])) {
    if (from >= at) shown += line.slice(at, from) + quotes + MASK
    at = Math.max(at, to)
  }
  return shown + line.slice(at)
}
