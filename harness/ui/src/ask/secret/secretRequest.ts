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

import type { SavedSecret, SecretAsk, SecretValues } from '../../lib/secret-ask'

/** The http(s) page a secret card may open, or null for anything else. */
export function secretRequestPageUrl(value: string): URL | null {
  // React Native's URL has no `canParse`.
  try {
    const url = new URL(value)
    return (url.protocol === 'https:' || url.protocol === 'http:') && url.host !== '' ? url : null
  } catch {
    return null
  }
}

const SECRET_REQUEST_DEFAULT_PLACEHOLDER = 'Paste the secret'

export interface SecretRequestInput {
  /** Key in the card's values: the field name. */
  readonly key: string
  readonly label: string
  readonly placeholder: string
  /** Masked, with a toggle to show it. */
  readonly secret: boolean
  /** May be left empty. */
  readonly optional: boolean
}

export function secretRequestInputs(item: Pick<SecretAsk, 'fields'>): ReadonlyArray<SecretRequestInput> {
  return item.fields.map((field) => ({
    key: field.name,
    label: field.optional ? `${field.label} (optional)` : field.label,
    placeholder: field.placeholder ?? (field.secret ? SECRET_REQUEST_DEFAULT_PLACEHOLDER : ''),
    secret: field.secret,
    optional: field.optional,
  }))
}

// Backticks, <angle brackets> and markdown link targets (balanced parentheses allowed) keep their
// exact text; a bare link drops trailing sentence punctuation.
const REASON_LINK =
  /`(https?:\/\/[^`\s]+)`|<(https?:\/\/[^>\s]+)>|\]\((https?:\/\/(?:[^()\s]|\([^()\s]*\))+)\)|(https?:\/\/(?:[^\s<>"'`[\]]|\[[^\s<>"'`[\]]*\])+)/giu
/** Drops trailing sentence punctuation; a `)` stays when the link opened a matching `(`. */
function trimPunctuation(link: string): string {
  let end = link.length
  let extraClosers = 0
  for (const char of link) {
    if (char === '(') extraClosers -= 1
    if (char === ')') extraClosers += 1
  }
  while (end > 0 && '.,;:!?)'.includes(link[end - 1]!)) {
    if (link[end - 1] === ')') {
      if (extraClosers <= 0) break
      extraClosers -= 1
    }
    end -= 1
  }
  return link.slice(0, end)
}

/** Drops a closing `*` or `_` run only when the same run opened emphasis before the link and is still open. */
function trimEmphasis(link: string, before: string) {
  const run = /(\*{1,3}|_{1,3})$/u.exec(link)?.[1]
  if (run === undefined) return link
  const escaped = run.replaceAll('*', '\\*')
  // Nested emphasis (`**_url_**`) opens one run right after another.
  const opener = [...before.matchAll(new RegExp(`(?:^|[\\s(*_])${escaped}(?=\\S|$)`, 'gu'))].at(-1)
  if (opener === undefined) return link
  const closed = new RegExp(`\\S${escaped}(?:[\\s.,;:!?)]|$)`, 'u').test(before.slice(opener.index + opener[0].length))
  return closed ? link : trimPunctuation(link.slice(0, -run.length))
}

function reasonLinks(reason: string) {
  return Array.from(reason.matchAll(REASON_LINK), (match) => {
    const [, ticked, angled, target, bare] = match
    const start = match.index
    let link = ticked ?? angled ?? target ?? ''
    if (bare !== undefined) {
      const before = reason.slice(0, start)
      link = trimPunctuation(bare)
      for (let next = trimEmphasis(link, before); next !== link; next = trimEmphasis(link, before)) {
        link = next
      }
    }
    const end = start + (bare === undefined ? match[0].length : link.length)
    return { start, end, href: secretRequestPageUrl(link)?.href ?? link, target }
  })
}

function requestLink(url: string | undefined, links: ReturnType<typeof reasonLinks>) {
  const first = links[0]?.href
  const raw = url ?? (links.every((link) => link.href === first) ? first : undefined)
  const page = raw === undefined ? null : secretRequestPageUrl(raw)
  return page === null ? null : { href: page.href, host: page.host }
}

/** Match normalized destinations, but split at the original spelling in the reason. */
export function secretRequestReasonParts(item: Pick<SecretAsk, 'url' | 'reason'>) {
  const reason = item.reason.trim()
  const links = reasonLinks(reason)
  const link = requestLink(item.url, links)
  if (link === null) return { before: reason, link, after: '' }
  const span = links.find(({ href, end }) => href === link.href && !reason.startsWith('](', end))
  if (span === undefined) return { before: reason === '' ? '' : reason + ' ', link, after: '' }
  const after = reason.slice(span.end)
  const before = reason.slice(0, span.start)
  if (span.target !== undefined) {
    const open = before.lastIndexOf('[')
    if (open !== -1) {
      const label = before.slice(open + 1)
      const prefix = before.slice(0, open)
      return label && label.toLowerCase() !== link.host && secretRequestPageUrl(label)?.href !== link.href
        ? { before: prefix + label + ' (', link, after: ')' + after }
        : { before: prefix, link, after }
    }
  }
  return { before, link, after }
}

/** A card value by input key. Own keys only: a field may be named `constructor`. */
export const secretRequestValue = (values: Readonly<Record<string, string>>, key: string) =>
  Object.hasOwn(values, key) ? (values[key] ?? '') : ''

/** Null until every required input (and at least one) has a value. Values go as typed; of a
 *  saved secret the person chose, only its name goes. */
export function secretRequestAnswerInput(
  item: Pick<SecretAsk, 'fields'>,
  values: Readonly<Record<string, string>>,
  chosen: ReadonlyMap<string, SavedSecret> = new Map(),
): SecretValues | null {
  const entries: Array<SecretValues[number]> = []
  for (const input of secretRequestInputs(item)) {
    const saved = chosen.get(input.key)
    if (saved !== undefined) {
      entries.push({ name: input.key, from: { name: saved.name, store: saved.store } })
      continue
    }
    const value = secretRequestValue(values, input.key)
    if (value.trim().length > 0) entries.push({ name: input.key, value, ...(input.secret ? {} : { open: true }) })
    else if (!input.optional) return null
  }
  return entries.length === 0 ? null : entries
}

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
  { name: 'OPENROUTER_API_KEY', pattern: /^(sk-or-v1-)[0-9a-f]{64}$/, body: null },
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
  { name: 'GITHUB_TOKEN', pattern: /^(gh[pousr]_)[A-Za-z0-9]{36}$/, body: 'alnum' },
  {
    name: 'GITHUB_TOKEN',
    pattern: /^(github_pat_)[A-Za-z0-9]{22}_[A-Za-z0-9]{59}$/,
    body: 'alnum',
  },
  { name: 'GOOGLE_API_KEY', pattern: /^(AIza)[0-9A-Za-z_-]{35}$/, body: 'alnum' },
  { name: 'GROQ_API_KEY', pattern: /^(gsk_)[A-Za-z0-9]{52}$/, body: 'alnum' },
  { name: 'XAI_API_KEY', pattern: /^(xai-)[A-Za-z0-9]{80}$/, body: 'alnum' },
  { name: 'HF_TOKEN', pattern: /^(hf_)[A-Za-z]{34}$/, body: 'letters' },
  { name: 'PERPLEXITY_API_KEY', pattern: /^(pplx-)[A-Za-z0-9]{48}$/, body: 'alnum' },
  { name: 'REPLICATE_API_TOKEN', pattern: /^(r8_)[A-Za-z0-9]{37}$/, body: 'alnum' },
  {
    name: 'STRIPE_SECRET_KEY',
    pattern: /^((?:sk|rk)_(?:live|test)_)[A-Za-z0-9]{24,247}$/,
    body: 'alnum',
  },
  { name: 'NPM_TOKEN', pattern: /^(npm_)[A-Za-z0-9]{36}$/, body: 'alnum' },
  { name: 'LINEAR_API_KEY', pattern: /^(lin_api_)[A-Za-z0-9]{40}$/, body: 'alnum' },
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
  return /[a-z]/.test(body) && /[A-Z]{2}/.test(body) && (alphabet === 'letters' || /\d/.test(body))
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
  if (assigned !== undefined && PUBLIC_ENV_PREFIXES.some((prefix) => assigned.startsWith(prefix))) {
    return null
  }
  const value = assignment?.[3] ?? trimmed
  const name = matchPastedKey(value)
  if (name === null) return null
  return { value, name: assignment?.[1] ?? name }
}
