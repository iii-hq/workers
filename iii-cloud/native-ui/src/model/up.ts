/**
 * From one environment to the next: the commits one runs and the other's
 * branch doesn't have, up to the one a person stops at, and what those would
 * need and change there, as iii cloud's own plan of that commit says it.
 */

import type { StepItem } from '@iii-dev/native-ui'
import { type Commit, type Env, each, type Json, obj, type Project, readAsks, str, strs } from './api'
import { bringsOf, hostOf, type Plan, readPlan } from './settings'
import { inOrder, type Ready } from './versions'
import { and, many, Refusal, why } from './words'

// ── The ways there are ──────────────────────────────────────────────────────

/** Every way up of a project, the one to production first: from what is before it, and from each other one to that. */
export function waysUp(project: Project): Ready[] {
  const [to, next, ...rest] = inOrder(project.envs)
  if (!project.repository || !to?.production || !next) return []
  const way = (from: Env, into: Env): Ready[] => (from.branch && into.branch ? [{ project, from, to: into }] : [])
  // Two that are both called staging, or a second production, aren't one after the other.
  return [...way(next, to), ...rest.filter((e) => !e.production).flatMap((e) => way(e, next.production ? to : next))]
}

/** A commit's id is written whole, or by its beginning. */
export const isSame = (a: string | null | undefined, b: string | null | undefined): boolean =>
  !!a && !!b && a.length > 6 && b.length > 6 && (a.startsWith(b) || b.startsWith(a))

/** What stands between two environments, the newest first. */
export interface Crossing {
  /** What `from` runs and the branch of `to` doesn't have. */
  waiting: readonly Commit[]
  /** The list ended before a commit that both have. */
  more: boolean
  /** The newest one both have. */
  base: Commit | null
  /** What went to `to` without passing here. */
  only: readonly Commit[]
}
/** `there` is the branch of the other one, or null when it couldn't be read: then what it serves is all that is known. */
export function crossing(
  here: readonly Commit[],
  there: readonly Commit[] | null,
  runs: string | null,
  serves: string | null,
): Crossing {
  const has = (c: Commit) => (there ? there.some((x) => isSame(x.sha, c.sha)) : isSame(c.sha, serves))
  const start = here.findIndex((c) => isSame(c.sha, runs))
  if (start < 0) return { waiting: [], more: true, base: null, only: [] }
  const mine = here.slice(start)
  const end = mine.findIndex(has)
  if (end < 0) return { waiting: mine, more: true, base: null, only: [] }
  const base = mine[end]
  const past = there?.findIndex((c) => isSame(c.sha, base.sha)) ?? 0
  return {
    waiting: mine.slice(0, end),
    more: false,
    base,
    only: (there ?? []).slice(0, past).filter((c) => !here.some((x) => isSame(x.sha, c.sha))),
  }
}
/** What is newer still in another environment, and not here: said, for a person looks for it. */
export function onlyIn(other: readonly Commit[], here: readonly Commit[], runs: string | null): readonly Commit[] {
  const at = other.findIndex((c) => isSame(c.sha, runs))
  return at > 0 ? other.slice(0, at).filter((c) => !here.some((x) => isSame(x.sha, c.sha))) : []
}

// ── What it would do there ──────────────────────────────────────────────────

/** A setting its file says one way and somebody set another. */
export interface Replaced {
  setting: string
  /** `timeout 30s → 60s`, at most three. */
  words: readonly string[]
}
export interface Review extends Plan {
  /** What iii cloud knows this plan by, to be told "this one, and no other". */
  mark: string | null
  /** What has no value there. */
  lacks: readonly { name: string; readers: readonly string[] }[]
  /** What else stands in its way. */
  blocks: readonly string[]
  replaces: readonly Replaced[]
}

const SETTING: Record<string, string> = {
  web: 'who can open it',
  build: 'how it is built',
  runtimes: 'its runtimes',
  release: 'what runs first',
  healthcheck: 'when it is live',
  groups: 'its machines',
}
/** `{timeout: '30s'}` as `timeout` → `30s`, however deep. */
function flat(value: unknown, at = ''): [string, string][] {
  const o = obj(value)
  if (o) return Object.entries(o).flatMap(([k, v]) => flat(v, at ? `${at} ${k}` : k))
  if (Array.isArray(value)) return [[at, value.map((v) => (typeof v === 'object' ? '…' : String(v))).join(', ')]]
  return value === null || value === undefined ? [] : [[at, String(value)]]
}
const LONG = 40
const brief = (text: string): string => (text.length > LONG ? `${text.slice(0, LONG)}…` : text)
export function wordsOf(set: unknown, file: unknown): string[] {
  const [was, is] = [new Map(flat(set)), new Map(flat(file))]
  return [...new Set([...was.keys(), ...is.keys()])]
    .filter((k) => was.get(k) !== is.get(k))
    .slice(0, 3)
    .map((k) => `${k} ${brief(was.get(k) ?? 'not set')} → ${brief(is.get(k) ?? 'not set')}`.trim())
}

/** Codes an approval answers: they are told by what they are about, not as something wrong. */
const ASKED = /^(RESOURCE_CONFIRM|RESOURCES?_|OVERRIDE|CREATES_RESOURCES|REPLACES_)/
export function readReview(raw: unknown): Review | null {
  const [plan, o] = [readPlan(raw), obj(raw)]
  const inside = obj(o?.plan)
  if (!plan || !inside) return null
  const readers = new Map(each(inside.variables, (v) => (str(v.name) ? [String(v.name), strs(v.required_by)] : null)))
  const asks = readAsks(inside.issues)
  const names = new Set(asks.flatMap((a) => (a.code === 'SECRET_MISSING' && a.name ? [a.name] : [])))
  return {
    ...plan,
    mark: str(o?.fingerprint),
    lacks: [...names].map((name) => ({ name, readers: readers.get(name) ?? [] })),
    blocks: [
      ...new Set(
        each(inside.issues, (i) => {
          const code = str(i.code) ?? ''
          if (i.severity !== 'block' || ASKED.test(code) || (code === 'SECRET_MISSING' && names.size)) return null
          return why(new Refusal(code, str(i.message) ?? 'iii cloud gives no reason'))
        }),
      ),
    ],
    replaces: each(inside.overrides, (r) => {
      const setting = str(r.setting)
      return setting ? { setting: SETTING[setting] ?? setting, words: wordsOf(r.console, r.file) } : null
    }),
  }
}
/** Whether somebody has to say yes to it there, and to what. */
export const asksYes = (r: Pick<Review, 'makes' | 'replaces'> | null): string[] => [
  ...(r?.makes.length ? [`it makes ${and(r.makes)}`] : []),
  ...(r?.replaces.length ? [`its file changes ${and(r.replaces.map((x) => x.setting))}`] : []),
]
/** What is sent with that yes. */
export const yesTo = (r: Pick<Review, 'makes' | 'replaces'> | null): Json => ({
  ...(r?.makes.length ? { confirm_resources: true } : {}),
  ...(r?.replaces.length ? { confirm_overrides: true } : {}),
})

/**
 * Which commit brought a need: the oldest whose plan has it. What one needs
 * the ones after it do too, so half of what is left is asked for at a time.
 * `has` is null where it isn't read yet; `ask` is the one to read next.
 */
export function broughtBy(
  taken: readonly Commit[],
  has: (sha: string) => boolean | null,
): { by: Commit | null; ask: Commit | null } {
  let [there, not] = [0, taken.length]
  while (not - there > 1) {
    const half = (there + not) >> 1
    const known = has(taken[half].sha)
    if (known === null) return { by: null, ask: taken[half] }
    if (known) there = half
    else not = half
  }
  return { by: taken[there] ?? null, ask: null }
}

// ── In words ────────────────────────────────────────────────────────────────

/** `5 commits wait on staging`, `2 of 5 commits go to production`. */
export function upTitle(way: Ready, c: Crossing, taken: number): string {
  const all = c.waiting.length
  if (!all) return c.more ? 'Its commits can’t be compared' : `${called(way.to)} has all of ${way.from.name}`
  const n = c.more ? `More than ${many(all, 'commit')}` : many(all, 'commit')
  if (taken < all) return `${taken} of ${c.more ? 'more than ' : ''}${many(all, 'commit')} to ${way.to.name}`
  return `${n} ${all === 1 && !c.more ? 'waits' : 'wait'} on ${way.from.name}`
}
const called = (e: Env): string => `${e.name.charAt(0).toUpperCase()}${e.name.slice(1)}`

/** Whether a pull request is between the two: they deploy two branches. */
export const byPull = (way: Ready): boolean => way.from.branch !== way.to.branch

/** From the press on, one thing after the other; `null`: what it does there couldn't be read. */
export function upSteps(way: Ready, taken: number, review: Review | null): StepItem[] {
  const { from, to } = way
  const yes = asksYes(review)
  const [lacks, serves] = [review?.lacks.length ?? 0, to.current?.number ?? null]
  const begins = {
    push: 'Then it goes up by itself.',
    ci: 'Then your CI sends it there.',
    prebuilt: 'Then your CI builds it and sends it there.',
  }[to.trigger]
  return [
    ...(byPull(way)
      ? [
          {
            title: 'A pull request opens on GitHub',
            detail: `${many(taken, 'commit')} from ${from.branch} into ${to.branch}. ${called(to)} stays as it is.`,
          },
          { title: 'Somebody merges it there', detail: begins },
        ]
      : []),
    ...(yes.length || lacks
      ? [
          {
            title: 'It waits for you here',
            detail:
              `${and([...(lacks ? [`it has no value for ${and(review?.lacks.map((x) => x.name) ?? [], 3)}`] : []), ...yes])}.`.replace(
                /^i/,
                'I',
              ),
          },
        ]
      : []),
    ...bringsOf(review, serves, hostOf(to.url)),
  ]
}
