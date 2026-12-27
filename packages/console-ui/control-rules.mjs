/**
 * What a page's controls have to say, read from its TSX without a parser:
 * whether a shared part draws them, whether they have a name, and whether a
 * risky one says what it does. `lint-worker-ui.mjs` reports the findings.
 *
 * It reads what is written there. A name made while the page runs (`{label}`,
 * a spread) counts as one.
 */

const PLAIN_BUTTON = 'button'
const PLAIN_FIELDS = new Set(['input', 'textarea', 'select'])
/** Shared parts that are pressed: their words or an attribute name them. */
const BUTTONS = new Set(['Button', 'IconButton', 'Pressable', 'ShadcnButton', 'DropdownMenuItem', 'ShadcnDropdownMenuItem'])
/** Shared parts that hold a value: a label around them or an attribute names them. */
const FIELDS = new Set([
  'Input',
  'Select',
  'Switch',
  'Checkbox',
  'Toggle',
  'RawValueInput',
  'SegmentedControl',
  'ShadcnInput',
  'ShadcnTextarea',
  'ShadcnSwitch',
  'ShadcnCheckbox',
])
const NAMES = ['aria-label', 'aria-labelledby', 'label', 'title']
const EMPTY = /^\{?\s*(['"`])\s*\1\s*\}?$/
/** How a button starts that takes something away for good or lets it out. */
const RISKY = /^(?:delete|remove|revoke|uninstall|sign out|log out|publish|deploy|pay|send)\b/i

/** The end of the string or template that starts at `i`, else `i`. */
function skipQuoted(src, i) {
  const ch = src[i]
  if (ch !== '"' && ch !== "'" && ch !== '`') return i
  for (let j = i + 1; j < src.length; j++) {
    if (src[j] === '\\') j++
    else if (src[j] === ch) return j + 1
    else if (ch === '`' && src[j] === '$' && src[j + 1] === '{') j = closing(src, j + 1) - 1
    // An apostrophe in a sentence, not a string.
    else if (src[j] === '\n' && ch !== '`') return i
  }
  return i
}

/** Comments as blanks, so every index stays. `'src/**'` is no comment. */
function withoutComments(src) {
  let out = ''
  for (let i = 0; i < src.length; ) {
    let end = skipQuoted(src, i)
    const quoted = end > i
    if (src.startsWith('/*', i)) end = src.indexOf('*/', i + 2) + 2 || src.length
    // Not the address in `https://…`.
    else if (src.startsWith('//', i) && /^\s?$/.test(src[i - 1] ?? '')) end = src.indexOf('\n', i) + 1 || src.length
    const piece = src.slice(i, Math.max(end, i + 1))
    out += quoted || end <= i ? piece : piece.replace(/[^\n]/g, ' ')
    i += piece.length
  }
  return out
}

/** Just past the `}` that closes the `{` at `i`. */
function closing(src, i) {
  let depth = 0
  for (let j = i; j < src.length; j++) {
    const past = skipQuoted(src, j)
    if (past > j) j = past - 1
    else if (src[j] === '{') depth++
    else if (src[j] === '}' && --depth === 0) return j + 1
  }
  return src.length
}

/** The tag that starts at the `<` at `i`: its attributes, and where it ends. */
function readTag(src, i) {
  const tag = /^<([\w.]+)/.exec(src.slice(i, i + 80))[1]
  const attributes = new Map()
  let spread = false
  let j = i + 1 + tag.length
  // A type argument: `<Select<Kind> value=…`, `<Select<Array<Kind>> …`.
  for (let depth = 0; src[j] === '<' || depth > 0; j++) {
    if (src[j] === '<') depth++
    else if (src[j] === '>') depth--
    if (j >= src.length) break
  }
  while (j < src.length) {
    const ch = src[j]
    if (ch === '>') return { tag, attributes, spread, end: j + 1, closed: false }
    if (ch === '/' && src[j + 1] === '>') return { tag, attributes, spread, end: j + 2, closed: true }
    if (ch === '{') {
      spread = true
      j = closing(src, j)
      continue
    }
    const name = /^[\w:-]+/.exec(src.slice(j, j + 80))?.[0]
    if (!name) {
      j = Math.max(skipQuoted(src, j), j + 1)
      continue
    }
    j += name.length
    if (src[j] !== '=') {
      attributes.set(name, 'true')
      continue
    }
    const end = src[j + 1] === '{' ? closing(src, j + 1) : skipQuoted(src, j + 1)
    attributes.set(name, src.slice(j + 1, end))
    j = Math.max(end, j + 1)
  }
  return { tag, attributes, spread, end: src.length, closed: true }
}

/** The strings an expression can come to: `busy ? 'Saving' : 'Save'` has two. */
const literals = (code) => [...code.matchAll(/(?:^|[?:&|(])\s*(['"`])((?:(?!\1)[^\\\n]|\\.)*)\1/g)].map((m) => m[2])
/** A value that can come to text, elements cut out: `label ?? §`, `§ : label`. */
const PUT_IN = /^\s*[\w$.]+\s*(?:\?\?|\|\||$)|(?:[?:]|\?\?|\|\||&&)\s*(?!(?:null|undefined|false|true)\b)[A-Za-z_$][\w$.]*\s*(?:$|[:)(])/

/**
 * The words between a tag and its end, a picture's and a link's own name
 * among them. `starts`: what it can begin with, since a button's words often
 * change while it is busy. `unknown`: something is put in there while the page
 * runs, or by a component that is no icon, which may be text. `code`: what
 * stands between the elements is an expression, not words.
 */
function wordsIn(src, icons, code = false) {
  let words = ''
  let between = ''
  let unknown = false
  let starts = []
  let depth = code ? 0 : 1
  for (let i = 0; i < src.length; i++) {
    if (src[i] === '<') {
      if (/^<[\w]/.test(src.slice(i, i + 2))) {
        const { tag, attributes, end, closed } = readTag(src, i)
        for (const name of ['aria-label', 'alt', 'title']) if (attributes.has(name)) words += ` ${literalOf(attributes.get(name)) || '…'}`
        unknown ||= closed && /^[A-Z]/.test(tag) && !icons.has(tag) && !/Icons?(?:\.|$)/.test(tag)
        if (depth === 0) between += '§'
        if (!closed) depth++
        i = end - 1
      } else {
        // `</b>`, and the fragments `<>` and `</>`.
        if (src[i + 1] === '/') depth--
        else if (src[i + 1] === '>') depth++
        i = Math.max(src.indexOf('>', i), i)
      }
    } else if (src[i] === '{') {
      const end = closing(src, i)
      const inside = src.slice(i + 1, end - 1)
      const says = literals(inside)
      if (!words.trim()) starts.push(...says)
      if (/<[A-Za-z>]/.test(inside)) {
        // `open ? <Up /> : <Down />`: only what the elements say.
        const nested = wordsIn(inside, icons, true)
        if (!words.trim()) starts.push(...nested.starts)
        words += ` ${nested.words}`
        unknown ||= nested.unknown
      } else if (inside.trim() && says.length === 0) unknown = true
      words += ` ${says.join(' ')}`
      i = end - 1
    } else if (depth > 0) words += src[i]
    else between += src[i]
  }
  words = words.replace(/\s+/g, ' ').trim()
  if (starts.length === 0) starts = [words]
  return { words, starts, unknown: unknown || (code && PUT_IN.test(between)) }
}

const literalOf = (value = '') => (/^\{?\s*(['"`])([\s\S]*)\1\s*\}?$/.exec(value)?.[2] ?? '').replace(/\$\{[^}]*\}/g, '…')

/** What the file calls the exports of `from`: `Button as Press` → `Press` is `Button`. */
function imported(src, from) {
  const parts = new Map()
  for (const [, names] of src.matchAll(new RegExp(`import\\s*\\{([^}]*)\\}\\s*from\\s*['"](?:${from})['"]`, 'g'))) {
    for (const name of names.split(',')) {
      const [, part, local] = /^\s*(\w+)(?:\s+as\s+(\w+))?\s*$/.exec(name) ?? []
      if (part && part !== 'type') parts.set(local ?? part, part)
    }
  }
  return parts
}

/** Where a label wraps what is inside it, as `[from, to]`. */
function labelled(src) {
  const ranges = []
  const open = []
  for (const m of src.matchAll(/<(\/?)[Ll]abel(?=[\s>])/g)) {
    if (m[1]) {
      const from = open.pop()
      if (from !== undefined) ranges.push([from, m.index])
    } else if (!readTag(src, m.index).closed) open.push(m.index)
  }
  return ranges
}

/**
 * `[{ rule, index }]` for one file's TSX:
 * - `plain-control`: a `<button>` or a field no shared part draws. A hidden
 *   field and a file field behind a button are fine.
 * - `control-name`: neither words nor an attribute name it.
 * - `risky-control`: it starts with "Delete", "Publish", … and says neither
 *   what that does (`risky="…"`) nor that it is harmless (`risky={false}`).
 */
export function controlFindings(text) {
  const src = withoutComments(text)
  const parts = imported(src, '@iii-dev/console-ui')
  const icons = imported(src, '@iii-workers/icons|lucide-react')
  const labels = labelled(src)
  const findings = []
  for (const { index } of src.matchAll(/<[A-Za-z]\w*(?=[\s/<>])/g)) {
    // `useState<Button>()` is a type.
    if (/[\w$]/.test(src[index - 1] ?? '')) continue
    const written = /^<(\w+)/.exec(src.slice(index, index + 80))[1]
    const plain = written === PLAIN_BUTTON || PLAIN_FIELDS.has(written)
    const part = plain ? written : parts.get(written)
    const button = part === PLAIN_BUTTON || BUTTONS.has(part)
    if (!button && !PLAIN_FIELDS.has(part) && !FIELDS.has(part)) continue
    const { attributes, spread, end, closed } = readTag(src, index)
    if (part === 'input' && /^\{?['"](?:hidden|file)['"]/.test(attributes.get('type') ?? '')) continue
    if (plain) findings.push({ rule: 'plain-control', index })
    const close = closed ? end : src.indexOf(`</${written}>`, end)
    const { words, starts, unknown } = button && close > end ? wordsIn(src.slice(end, close), icons) : { words: '', starts: [], unknown: false }
    // `<PopoverTrigger render={<Button />}>Add</PopoverTrigger>`: the outer one names it.
    const handedOver = closed && /\brender=\{\s*$/.test(src.slice(Math.max(0, index - 40), index))
    const named =
      spread ||
      /true/.test(attributes.get('aria-hidden') ?? '') ||
      handedOver ||
      NAMES.some((name) => attributes.has(name) && !EMPTY.test(attributes.get(name))) ||
      (button ? unknown || words !== '' || attributes.has('children') : attributes.has('id') || labels.some(([from, to]) => from < index && index < to))
    if (!named) findings.push({ rule: 'control-name', index })
    const label = attributes.get('aria-label') ?? attributes.get('label')
    const says = label ? [literalOf(label), ...literals(label.replace(/^\{|\}$/g, ''))] : starts
    if (button && says.some((text) => RISKY.test(text.trim())) && !attributes.has('risky')) findings.push({ rule: 'risky-control', index })
  }
  return findings
}
