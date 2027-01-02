/**
 * Secrets with a known shape or name, masked before any text of a chat is kept
 * in the browser. A help, never a promise: a secret in another shape passes, and
 * nothing on screen may say more than that.
 *
 * The rules are those of the harness's side chats
 * (`harness/src/side_chat/consult/mask.rs`). Both are tested with the cases in
 * `mask.cases.json` beside them: a new rule starts with its case there.
 * These patterns try again from each letter where the harness's don't, and a
 * long text must not hold up the page. So a repeat has an end here, except for a
 * value itself, which is masked however long it is.
 */

const MASK = '[masked]'

/** By shape: group 1, when there is one, stays. */
const SHAPES = [
  // A key file, also one that was cut before its end.
  /-----BEGIN [A-Z ]{0,20}PRIVATE KEY(?: BLOCK)?-----(?:[\s\S](?!-----END [A-Z ]{0,20}PRIVATE KEY))*(?:[\s\S]-----END [A-Z ]{0,20}PRIVATE KEY(?: BLOCK)?-----)?/g,
  // `https://token@host`, `https://user:password@host`: whoever is named
  // there may be a token. Elsewhere (`ssh://git@host`) only a long one. Up to
  // the last `@`, for one can be part of a password.
  /(\bhttps?:\/\/)[^\s"'/?\\#<>]+@/gi,
  /(\b[a-z][a-z0-9+.-]{0,20}:\/\/)[^\s"'/?\\#<>:]{20,}@/gi,
  // `scheme://user:password@host`, `user:password@tcp(host)`.
  /(\b[a-z][a-z0-9+.-]{0,20}:\/\/[^:/@\s"']*:)[^\s"'/]+@/gi,
  /(?<![^\s:/@"'])[^\s:/@"']{1,200}:[^\s@"']{1,200}@(?:tcp|unix)\(/g,
  // A signed address, and one that is a key itself.
  /((?:[?&]|&amp;)(?:x-(?:amz|goog)-)?(?:sig|signature)=)[^&\s"'`<>()[\]]+/gi,
  /(\b(?:hooks\.slack\.com\/(?:services|workflows|triggers)|discord(?:app)?\.com\/api\/webhooks)\/)[^\s"'`<>()[\]]+/gi,
  /(\bbearer\s{1,20})[a-z0-9\-._~+/]{6,}=*/gi,
  /(\bbasic\s{1,20})[a-z0-9+/]{8,}={0,2}/gi,
  /\beyJ[\w-]{4,2000}\.[\w-]{4,}\.[\w-]{4,}/g,
  /\b(?:sk-[\w-]{8,}|gh[pousr]_[A-Za-z0-9]{16,}|github_pat_\w{16,}|glpat-[\w-]{16,}|xox[abeprs]-[A-Za-z0-9-]{10,}|xapp-[A-Za-z0-9-]{10,})/g,
  /\b(?:A(?:KI|SI)A[0-9A-Z]{16}|(?:sk|rk|pk)_(?:live|test)_[A-Za-z0-9]{8,}|[sr]k_[A-Za-z0-9]{16,}|whsec_[A-Za-z0-9]{16,})/g,
  /\b(?:AIza[\w-]{16,}|ya29\.[\w-]{16,}|GOCSPX-[\w-]{16,}|npm_[A-Za-z0-9]{24,}|hf_[A-Za-z0-9]{20,}|SG\.[\w-]{16,100}\.[\w-]{16,})/g,
  /\b(?:do[opr]_v1_[A-Za-z0-9]{16,}|shp(?:at|ca|pa|ss)_[A-Za-z0-9]{16,}|SK[0-9a-f]{32}|AGE-SECRET-KEY-[0-9A-Z]{20,})/g,
  /\b[0-9]{8,10}:[\w-]{32,}/g,
  // `curl -u user:password`, `mysql -ppassword`.
  /(\bcurl\b[^\r\n]{0,300}?\s(?:-u|--user)[\s=]{0,9}["']?[^\s:"']{1,200}:)[^\s"']+/gi,
  /(\bmysql[a-z]{0,10}\b[^\r\n]{0,300}?\s-p)["']?[^\s"']+/gi,
]

/** A value in quotes. One right behind `:` or `=` opens the next value and
 *  doesn't end this one: then nobody can tell where it ends, and the whole line
 *  is taken, as when the last quote is missing. */
const quoted = (quote: string) =>
  String.raw`\\?${quote}[^${quote}\r\n]{4,}(?:(?<![:=>]\s{0,2}\\?)${quote}|[^\r\n]*)`
const BARE = String.raw`[^\s"'\x60,;()<>{}]{6,}(?:(?<=[:=]\\?)["'][^\r\n]*)?`
const VALUE = `(${quoted('"')}|${quoted("'")}|${BARE})`
const GIVEN_A_VALUE = String.raw`\\?["'\x60]?\]?\s{0,20}(?:=>|:=|[:=])\s{0,20}`
const named = (name: string, flags: string) =>
  new RegExp(`(${name})${VALUE}`, flags)

/** By name, in front of its value. */
const NAMED = [
  // `API_TOKEN=…`, `"password": "…"`, `--token …`, `password …`, `Cookie: …`.
  named(
    String.raw`(?<![\w-])[\w-]{0,60}?(?:password|passwd|passphrase|passcode|senha|secret|token|api[_\- ]?key|access[_-]?key|private[_-]?key|authorization|cookie)[\w-]{0,60}(?:${GIVEN_A_VALUE}|\\?["'\x60]?\]?\s{1,20}(?:(?:is|é)\s{1,20})?)`,
    'gi',
  ),
  // Names that are words too ("tests pass", "a sort key"): only with a value
  // given to them (`DB_PWD=…`, `"pass": "…"`, `encryptionKey: …`, `--pass …`).
  named(
    String.raw`(?<![a-z0-9])(?:[a-z0-9]{1,30}[_-]){0,5}(?:pg|my|db)?(?:pass|pwd|creds|credentials?)(?:_?[0-9]{1,9})?${GIVEN_A_VALUE}`,
    'gi',
  ),
  named(
    String.raw`\b[a-z][A-Za-z0-9]{0,60}(?:Pass|Pwd|Creds|Credentials?)(?:_?[0-9]{1,9})?${GIVEN_A_VALUE}`,
    'g',
  ),
  named(
    String.raw`(?<!\w)(?:[A-Z][A-Z0-9]{0,30}_){0,5}KEY(?:_?[0-9]{1,9})?${GIVEN_A_VALUE}`,
    'g',
  ),
  named(
    String.raw`(?<![\w-])[\w-]{0,60}?(?:encryption|signing|master|stripe|session|client|service|license|shared|webhook|storage|account|deploy|ssh|aes|hmac|jwt|auth|app|bot)[_-]?key(?:_?[0-9]{1,9})?${GIVEN_A_VALUE}`,
    'gi',
  ),
  named(String.raw`\s--?(?:[a-z0-9]{1,30}-){0,5}(?:pass|pwd)\s{1,20}`, 'gi'),
]

/**
 * Whether a value under a secret's name is one: not a type, a call, another
 * name or a word of prose. "secret garden" stays; `password = "correct horse"`
 * and `DB_PASSWORD=horses` do not.
 */
function isSecret(value: string, name: string): boolean {
  // What is masked in it already says nothing about the rest.
  const inner = value
    .replaceAll(MASK, '')
    .replace(/^[\\"']+|(?<![\\"'])[\\"']+$/g, '')
  if (!inner.trim()) return false
  if (/^[$%/.&*]/.test(inner) || inner.includes('::')) return false
  const quoted = /^\\*["']/.test(value)
  return (
    (/[0-9]/.test(inner) && (/[a-z]/i.test(inner) || inner.length >= 6)) ||
    (quoted && /[:=]/.test(name)) ||
    // As a shell or an `.env` file gives a value, never code.
    /^[A-Z0-9_]+=$/.test(name)
  )
}

/** `text` without the secrets that show. */
export function masked(text: string): string {
  let out = text
  for (const shape of SHAPES)
    out = out.replace(shape, (_found, ...rest: unknown[]) =>
      typeof rest[0] === 'string' ? `${rest[0]}${MASK}` : MASK,
    )
  for (const pattern of NAMED) out = maskNamed(out, pattern)
  return out
}

/**
 * `deep`: how often the text of a value that is no secret may be searched for
 * one. What lies deeper goes with it, or `token=token=token=…` would take
 * forever.
 */
function maskNamed(text: string, pattern: RegExp, deep = 3): string {
  return text.replace(pattern, (found, name: string, value: string) => {
    if (isSecret(value, name)) return `${name}${MASK}`
    const quote = /^\\?["']/.test(value) ? value[0] : ''
    if (deep > 0)
      return `${name}${quote}${maskNamed(value.slice(quote.length), pattern, deep - 1)}`
    pattern.lastIndex = 0
    return pattern.test(value) ? `${name}${MASK}` : found
  })
}

/** Whether a database address (`user:password@tcp(host)`) still shows its
 *  password: one with an `@` or a quote in it has no end that can be told. */
function showsPassword(text: string): boolean {
  return text.split(/\s+/).some((word) => {
    const end = Math.max(word.lastIndexOf('@tcp('), word.lastIndexOf('@unix('))
    const colon = word.indexOf(':')
    return colon >= 0 && end > colon + 1
  })
}

/** `text` as it may be kept, or nothing when its secrets can't be told. */
export function maskedOrNothing(
  text: string,
  mask: typeof masked = masked,
): string | undefined {
  try {
    const kept = mask(text)
    return showsPassword(kept) ? undefined : kept
  } catch {
    return undefined
  }
}
