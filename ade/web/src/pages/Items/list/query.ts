// From T3 Code (MIT), see ade/NOTICE.
import type { ItemFilters, ItemKind, Mine } from '../types'

export interface ParsedQuery {
  /** The words that are left, for the services to search. */
  text: string
  filters: ItemFilters
  mine?: Mine
  /** Typed, but nothing this list can apply. Said, never dropped in silence. */
  dropped: string[]
}

const REVIEW: Record<string, ItemFilters['review']> = {
  approved: 'approved',
  changes_requested: 'changes_requested',
  'changes-requested': 'changes_requested',
  required: 'waiting',
  'review-required': 'waiting',
  waiting: 'waiting',
  none: 'none',
}
const CHECKS: Record<string, ItemFilters['checks']> = {
  success: 'passed',
  passing: 'passed',
  passed: 'passed',
  failure: 'failed',
  failing: 'failed',
  failed: 'failed',
  pending: 'running',
  running: 'running',
}
const PEOPLE = {
  author: 'author',
  assignee: 'assignee',
  reviewer: 'reviewer',
  'review-requested': 'reviewer',
} as const
const MINE_OF = {
  author: 'author',
  assignee: 'assignee',
  reviewer: 'review',
} as const

/** What the page shows anyway: nothing is lost without it. */
const SAID_BY_PAGE: Record<ItemKind, string> = {
  pull_request: 'pr',
  issue: 'issue',
}

// Search words of the services that this list has no filter for, or none for
// that value. Everything else with a colon is a label with a namespace, such
// as `area:harbor`.
const NO_FILTER = new Set(
  `archived base checks closed commenter comments created draft head in interactions involves is
  language linked mentions merged milestone no org project reactions repo review
  review-involves reviewed-by sort state status team team-review-requested type updated user
  user-review-requested`
    .trim()
    .split(/\s+/),
)

// `\"` escapes a quote unless a space, comma or the end follows.
const QUOTED = String.raw`"((?:[^"\\]|\\"(?![\s,]|$)|\\)*)"`
const TOKEN = new RegExp(String.raw`(?:[^\s"]|${QUOTED})+`, 'g')
const PHRASE = new RegExp(`^${QUOTED}$`)
const QUOTES = new RegExp(`${QUOTED}|"`, 'g')
const LIST_PART = new RegExp(`(?:[^,"]|${QUOTED})+`, 'g')
const QUALIFIER = /^(-?)([A-Za-z][\w-]*):(.+)$/

const unquoted = (raw: string) =>
  raw
    .replace(QUOTES, (_, inside?: string) =>
      (inside ?? '').replaceAll('\\"', '"'),
    )
    .trim()

const listOf = (raw: string) =>
  (raw.match(LIST_PART) ?? []).map(unquoted).filter(Boolean)

/** One word of the search: what it sets, or `null` when it is only a word. */
function readToken(
  token: string,
  kind?: ItemKind,
): Partial<ParsedQuery> | null {
  const [, minus, name = '', raw = ''] = QUALIFIER.exec(token) ?? []
  const value = unquoted(raw)
  if (!value) return null
  const not = minus === '-'
  const key = name.toLowerCase()
  const word = value.toLowerCase()
  const dropped = { dropped: [token] }

  if (key === 'label') {
    const names = listOf(raw)
    if (not) return { filters: { not_labels: names } }
    // "One of these labels" is nothing the format can say.
    return names.length === 1 ? { filters: { labels: names } } : dropped
  }
  if (Object.hasOwn(PEOPLE, key)) {
    const field = PEOPLE[key as keyof typeof PEOPLE]
    if (not) return dropped
    if (word === 'me' || word === '@me') return { mine: MINE_OF[field] }
    return { filters: { [field]: value.replace(/^@/, '') } }
  }
  if (key === 'draft' && (word === 'true' || word === 'false'))
    return { filters: { draft: (word === 'true') !== not } }
  if (key === 'is' && word === 'draft') return { filters: { draft: !not } }
  if (key === 'review' && Object.hasOwn(REVIEW, word))
    return not ? dropped : { filters: { review: REVIEW[word] } }
  if ((key === 'status' || key === 'checks') && Object.hasOwn(CHECKS, word))
    return not ? dropped : { filters: { checks: CHECKS[word] } }
  if ((key === 'is' || key === 'type') && kind && word === SAID_BY_PAGE[kind])
    return not ? dropped : {}
  if (NO_FILTER.has(key)) return dropped
  // An address or a path is no label.
  if (value.startsWith('/') || /^[A-Za-z]:\\/.test(token)) return null
  const label = `${name}:${value}`
  return { filters: not ? { not_labels: [label] } : { labels: [label] } }
}

const tokensOf = (query: string) => [...query.matchAll(TOKEN)]

/** Reads `label:`, `-label:`, `author:me`, `draft:`, `review:`, `checks:` … */
export function parseQuery(query: string, kind: ItemKind): ParsedQuery {
  const words: string[] = []
  const labels = new Set<string>()
  const notLabels = new Set<string>()
  const dropped: string[] = []
  let single: ItemFilters = {}
  let mine: Mine | undefined
  for (const [token] of tokensOf(query)) {
    const read = readToken(token, kind)
    if (!read) {
      words.push(PHRASE.test(token) ? unquoted(token) : token)
      continue
    }
    const { labels: more, not_labels: less, ...rest } = read.filters ?? {}
    for (const name of more ?? []) labels.add(name)
    for (const name of less ?? []) notLabels.add(name)
    // The list takes one of each; the first stays.
    const twice = Object.entries({ ...rest, ...single }).some(
      ([name, value]) =>
        name in rest && value !== rest[name as keyof typeof rest],
    )
    if (twice || (read.mine && mine && read.mine !== mine)) dropped.push(token)
    else {
      single = { ...single, ...rest }
      mine ??= read.mine
    }
    dropped.push(...(read.dropped ?? []))
  }
  return {
    text: words.join(' ').slice(0, 200).trim(),
    filters: {
      ...single,
      ...(labels.size > 0 ? { labels: [...labels] } : {}),
      ...(notLabels.size > 0 ? { not_labels: [...notLabels] } : {}),
    },
    ...(mine ? { mine } : {}),
    dropped,
  }
}

/**
 * The query without what was typed for this filter. Left in, it would go on
 * outranking what somebody has just picked in the menu.
 */
export const withoutTyped = (query: string, name: keyof ItemFilters | 'mine') =>
  without(query, ({ mine, filters }) =>
    name === 'mine' ? mine !== undefined : filters?.[name] !== undefined,
  )

/** Only the words, for the services to search. */
export const withoutFilters = (query: string) => without(query, () => true)

function without(
  query: string,
  isCut: (read: Partial<ParsedQuery>) => boolean,
): string {
  const cuts = tokensOf(query).filter(([token]) => {
    const read = readToken(token)
    return read !== null && isCut(read)
  })
  // Cut by place, so that everything else stays as it was typed.
  return cuts
    .reduceRight(
      (rest, { 0: token, index }) =>
        rest.slice(0, index) + rest.slice(index + token.length).trimStart(),
      query,
    )
    .trim()
}
