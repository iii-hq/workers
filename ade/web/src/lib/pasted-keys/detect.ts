/*! @license
 * MIT License
 *
 * Copyright (c) 2026 T3 Tools Inc.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

interface PastedKeyShape {
  readonly name: string
  /** Group 1 is the documented prefix; group 2, if any, is the random part. */
  readonly pattern: RegExp
  /** The random part's alphabet, checked so camelCase names and readable slugs don't match. */
  readonly body: 'alnum' | 'letters' | null
}

// Whole-token matches on documented prefixes and lengths only: a false positive interrupts an
// ordinary paste, so an unlisted key shape is left alone.
const PASTED_KEY_SHAPES: ReadonlyArray<PastedKeyShape> = [
  {
    name: 'OPENROUTER_API_KEY',
    pattern: /^(sk-or-v1-)[0-9a-f]{64}$/,
    body: null,
  },
  {
    name: 'ANTHROPIC_API_KEY',
    pattern: /^(sk-ant-(?:api03|admin01)-)([A-Za-z0-9_-]{93})AA$/,
    body: 'alnum',
  },
  {
    name: 'CLAUDE_CODE_OAUTH_TOKEN',
    pattern: /^(sk-ant-oat01-)[A-Za-z0-9_-]{80,120}$/,
    body: 'alnum',
  },
  {
    name: 'OPENAI_API_KEY',
    pattern:
      /^(sk-(?:proj|svcacct|admin)-)(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})T3BlbkFJ(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})$/,
    body: 'alnum',
  },
  {
    name: 'OPENAI_API_KEY',
    pattern: /^(sk-)[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}$/,
    body: 'alnum',
  },
  {
    name: 'GITHUB_TOKEN',
    pattern: /^(gh[pousr]_)[A-Za-z0-9]{36}$/,
    body: 'alnum',
  },
  {
    name: 'GITHUB_TOKEN',
    pattern: /^(github_pat_)[A-Za-z0-9]{22}_[A-Za-z0-9]{59}$/,
    body: 'alnum',
  },
  {
    name: 'GOOGLE_API_KEY',
    pattern: /^(AIza)[0-9A-Za-z_-]{35}$/,
    body: 'alnum',
  },
  { name: 'GROQ_API_KEY', pattern: /^(gsk_)[A-Za-z0-9]{52}$/, body: 'alnum' },
  { name: 'XAI_API_KEY', pattern: /^(xai-)[A-Za-z0-9]{80}$/, body: 'alnum' },
  { name: 'HF_TOKEN', pattern: /^(hf_)[A-Za-z]{34}$/, body: 'letters' },
  {
    name: 'PERPLEXITY_API_KEY',
    pattern: /^(pplx-)[A-Za-z0-9]{48}$/,
    body: 'alnum',
  },
  {
    name: 'REPLICATE_API_TOKEN',
    pattern: /^(r8_)[A-Za-z0-9]{37}$/,
    body: 'alnum',
  },
  {
    name: 'STRIPE_SECRET_KEY',
    pattern: /^((?:sk|rk)_(?:live|test)_)[A-Za-z0-9]{24,247}$/,
    body: 'alnum',
  },
  { name: 'NPM_TOKEN', pattern: /^(npm_)[A-Za-z0-9]{36}$/, body: 'alnum' },
  {
    name: 'LINEAR_API_KEY',
    pattern: /^(lin_api_)[A-Za-z0-9]{40}$/,
    body: 'alnum',
  },
  {
    name: 'SENDGRID_API_KEY',
    pattern: /^(SG\.)[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}$/,
    body: 'alnum',
  },
  {
    name: 'SLACK_TOKEN',
    pattern: /^(xox[bp]-)\d{6,}-\d{6,}(?:-\d{6,})?-[A-Za-z0-9]{24,64}$/,
    body: null,
  },
]

// Build tools ship variables with these prefixes to the browser, so a NAME=value line using one
// holds a value its owner already publishes.
const PUBLIC_ENV_PREFIXES = [
  'NEXT_PUBLIC_',
  'NUXT_PUBLIC_',
  'EXPO_PUBLIC_',
  'PUBLIC_',
  'VITE_',
  'REACT_APP_',
  'VUE_APP_',
  'GATSBY_',
  'STORYBOOK_',
]

const PASTED_ASSIGNMENT =
  /^(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]{0,63})[ \t]*=[ \t]*(["']?)([^\s"'#]+)\2(?:[ \t]*#.*)?$/

export interface PastedSecret {
  /** The key alone, without a `NAME=` the paste carried. */
  readonly value: string
  /** The paste's own name, or one guessed from the key's shape. */
  readonly name: string
}

// Random bodies have both cases with two capitals in a row somewhere (and a digit, when the
// alphabet has digits); camelCase names and Title-Case slugs almost never do.
function looksRandom(body: string, alphabet: 'alnum' | 'letters') {
  return (
    /[a-z]/.test(body) &&
    /[A-Z]{2}/.test(body) &&
    (alphabet === 'letters' || /\d/.test(body))
  )
}

function matchPastedKey(value: string) {
  for (const shape of PASTED_KEY_SHAPES) {
    const match = shape.pattern.exec(value)
    if (match === null) continue
    const prefix = match[1] ?? ''
    const body = match[2] ?? value.slice(prefix.length)
    if (shape.body !== null && !looksRandom(body, shape.body)) return null
    return shape.name
  }
  return null
}

/** The key when the whole paste is one known API key shape, optionally as a single `NAME=value`. */
export function detectPastedSecret(text: string): PastedSecret | null {
  const trimmed = text.trim()
  if (trimmed.length === 0 || trimmed.length > 512) return null
  const assignment = PASTED_ASSIGNMENT.exec(trimmed)
  const assigned = assignment?.[1]?.toUpperCase()
  if (
    assigned !== undefined &&
    PUBLIC_ENV_PREFIXES.some((prefix) => assigned.startsWith(prefix))
  ) {
    return null
  }
  const value = assignment?.[3] ?? trimmed
  const name = matchPastedKey(value)
  if (name === null) return null
  return { value, name: assignment?.[1] ?? name }
}

export interface PastedLine extends PastedSecret {
  /** The original line, which may give the key a name. */
  readonly text: string
}

/** The keys of a paste, one per line, and what stays of it without them. */
export function detectPastedSecrets(
  text: string,
): { secrets: PastedLine[]; text: string } | null {
  const secrets: PastedLine[] = []
  let remaining = text.replace(
    /([^\r\n]*)(\r\n?|\n|$)/g,
    (whole, line: string) => {
      const secret = detectPastedSecret(line)
      if (!secret) return whole
      secrets.push({ ...secret, name: fieldName(secret), text: line })
      return ''
    },
  )
  // The same key inside a sentence of the paste goes, too.
  for (const { value, name } of secrets)
    remaining = remaining.replaceAll(value, name)
  return secrets.length === 0
    ? null
    : { secrets, text: remaining.trim() ? remaining : '' }
}

const ASSIGNMENT =
  /^\s*(?:(?:export|set)[ \t]+)?([A-Za-z_][A-Za-z0-9_]{0,63})[ \t]*=[ \t]*(?:(?:"([^"\\]+)"|'([^']+)')[ \t]*;?|([^\s"'=].*?))([ \t]+#.*)?\s*$/

/** A name that says by itself that a secret follows. */
const SAYS_SECRET = /pass(?:word|wd|phrase)?|pwd|secret|token|key|credential/i

/**
 * The name and the value of a `NAME=value` line whose kind of secret isn't
 * known: a name in capitals, with an underscore, or one that says it. Only a
 * guess, as a password can look like one: whoever uses it says so, and also
 * when a `# comment` behind it is left out.
 */
export function splitAssignment(
  text: string,
): (PastedSecret & { comment: boolean }) | null {
  const [, name = '', double, single, bare, comment] =
    ASSIGNMENT.exec(text) ?? []
  const value = double ?? single ?? bare
  if (value === undefined) return null
  return name === name.toUpperCase() ||
    name.includes('_') ||
    SAYS_SECRET.test(name)
    ? { name, value, comment: comment !== undefined }
    : null
}

/** Names used in the message. */
const FIELD_NAME = /^[A-Z_][A-Z0-9_]{0,31}$/

/** Use the kind of key for longer names. */
function fieldName({ name, value }: PastedSecret): string {
  const upper = name.toUpperCase()
  return FIELD_NAME.test(upper) ? upper : (matchPastedKey(value) ?? 'API_KEY')
}

/** Why a key can't have this name, or `null` when it can. */
export function pastedNameProblem(
  name: string,
  taken: readonly string[],
): 'invalid' | 'taken' | null {
  if (!FIELD_NAME.test(name) || detectPastedSecret(name)) return 'invalid'
  return taken.includes(name) ? 'taken' : null
}
