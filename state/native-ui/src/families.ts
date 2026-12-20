/**
 * Scopes that machines name, as one row with a count (`console-…-batch`, 36).
 *
 * Two names are of one family when they are the same text around one part a
 * machine would make: a uuid, a date, a hash or a number, whole between two
 * separators. What a person named is never hidden, so whatever is doubtful
 * stays out: a name with nothing before the part, digits glued to a word
 * (`v2`, `run1041`), a short hex, and a number a person could have picked
 * (`board-1`, `sprint-2026`), which needs many more of its kind.
 */

export interface Scope {
  name: string
  keys: number
}

export interface Family {
  kind: 'family'
  /** Unique among the rows, and no scope's name. */
  id: string
  /** `console-…-batch` */
  label: string
  members: Scope[]
  keys: number
}

export interface Single extends Scope {
  kind: 'scope'
  id: string
}

export type Group = Single | Family

const MIN_MEMBERS = 3
/** For the parts a person may have typed. */
const MIN_WEAK_MEMBERS = 10

const SEPARATOR = '[-_.:/@#|~+ ]'
const UUID = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
const DATE = '\\d{4}-\\d{2}-\\d{2}(?:[T_ -]\\d{2}[:.-]?\\d{2}(?:[:.-]?\\d{2}(?:\\.\\d+)?)?(?:Z|[+-]\\d{2}:?\\d{2})?)?'
/** Longest first, whole between separators (or at the end). */
const PART = new RegExp(`(?<=${SEPARATOR})(?:${UUID}|${DATE}|[0-9a-f]{7,64}|\\d+)(?=${SEPARATOR}|$)`, 'gi')

type Strength = 'strong' | 'weak' | null

/** How sure it is that a machine made this part. */
function strength(part: string): Strength {
  if (/^\d+$/.test(part)) {
    // `board-12`, `q4-2026`: numbers people use.
    const year = part.length === 4 && /^(?:19|20)/.test(part)
    return part.length < 3 || year ? 'weak' : 'strong'
  }
  if (part.includes('-')) return 'strong' // a uuid or a date
  // A hash has digits among its letters: `feedbac` and `defaced` are words.
  return /[a-f]/i.test(part) && (part.match(/\d/g)?.length ?? 0) >= 2 ? 'strong' : null
}

interface Reading {
  template: string
  strength: 'strong' | 'weak'
}

const NONE: Reading[] = []
/** The readings of the names seen last: a store is listed again and again, and reading a name is most of the work. */
let known = new Map<string, Reading[]>()

/** The ways a name reads as a family's: each of its machine parts in turn, then all of them at once. */
function readings(name: string): Reading[] {
  if (!/\d/.test(name)) return NONE
  const had = known.get(name)
  if (had) return had
  const read = readName(name)
  known.set(name, read)
  return read
}

/**
 * Reads the names ahead, `pause` between slices: with tens of thousands of
 * scopes they do not fit the time the host gives a step.
 */
export async function readNames(scopes: readonly Scope[], pause: () => Promise<void>): Promise<void> {
  const before = known
  known = new Map()
  for (let i = 0; i < scopes.length; i++) {
    if (i && i % 2000 === 0) await pause()
    const { name } = scopes[i]
    const had = before.get(name)
    if (had) known.set(name, had)
    else readings(name)
  }
}

function readName(name: string): Reading[] {
  const parts: { start: number; end: number; strength: 'strong' | 'weak' }[] = []
  PART.lastIndex = 0
  // Not matchAll: QuickJS compiles the expression again for every name, 100 times slower.
  for (let match = PART.exec(name); match; match = PART.exec(name)) {
    const found = strength(match[0])
    if (found) parts.push({ start: match.index, end: match.index + match[0].length, strength: found })
  }
  const out: Reading[] = parts.map((p) => ({
    template: `${name.slice(0, p.start)}…${name.slice(p.end)}`,
    strength: p.strength,
  }))
  if (parts.length > 1) {
    let template = ''
    let from = 0
    for (const p of parts) {
      template += `${name.slice(from, p.start)}…`
      from = p.end
    }
    out.push({
      template: template + name.slice(from),
      strength: parts.some((p) => p.strength === 'strong') ? 'strong' : 'weak',
    })
  }
  // Something a person wrote must be left to call the family by.
  return out.filter((r) => /[\p{L}\p{N}]/u.test(r.template.slice(0, r.template.indexOf('…'))))
}

/** The scopes as rows: families where they are sure, every other scope on its own, in the order given. */
export function groupScopes(scopes: readonly Scope[]): Group[] {
  const sizes = new Map<string, { strong: number; all: number }>()
  const read = scopes.map((scope) => {
    const list = readings(scope.name)
    for (const r of list) {
      const size = sizes.get(r.template) ?? { strong: 0, all: 0 }
      size.all++
      if (r.strength === 'strong') size.strong++
      sizes.set(r.template, size)
    }
    return list
  })
  const holds = (template: string) => {
    const size = sizes.get(template)
    return !!size && (size.strong >= MIN_MEMBERS || size.all >= MIN_WEAK_MEMBERS)
  }

  const families = new Map<string, Family>()
  const chosen = scopes.map((scope, i) => {
    let best: string | undefined
    for (const { template } of read[i]) {
      if (!holds(template)) continue
      if (best === undefined || (sizes.get(template)?.all ?? 0) > (sizes.get(best)?.all ?? 0)) best = template
    }
    if (best !== undefined) {
      const family = families.get(best) ?? {
        kind: 'family',
        id: `family ${best}`,
        label: best,
        members: [],
        keys: 0,
      }
      family.members.push(scope)
      family.keys += scope.keys
      families.set(best, family)
    }
    return best
  })

  const out: Group[] = []
  const done = new Set<string>()
  scopes.forEach((scope, i) => {
    const family = chosen[i] === undefined ? undefined : families.get(chosen[i] as string)
    // Choosing the larger of two readings can leave the other one short.
    if (!family || family.members.length < MIN_MEMBERS) {
      out.push({ kind: 'scope', id: `scope ${scope.name}`, ...scope })
    } else if (!done.has(family.id)) {
      done.add(family.id)
      out.push(family)
    }
  })
  return out
}
