/**
 * From one environment to the next: the commits one runs and the other's
 * branch doesn't have, up to the one a person stops at, and what those would
 * need and change there, as iii cloud's own plan of that commit says it.
 */

import type { StepItem } from '@iii-dev/native-ui'
import { type Commit, type Env, each, type Json, obj, type Project, readAsks, str, strs } from './api'
import { type Frame, frameOf } from './begin'
import { bringsOf, hostOf, type Plan, readPlan, timeText } from './settings'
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
  // Without the other branch, one that isn't in the list says nothing of the ones that are.
  if (end < 0) return { waiting: there ? mine : [], more: true, base: null, only: [] }
  const base = mine[end]
  const past = there?.findIndex((c) => isSame(c.sha, base.sha)) ?? 0
  return {
    waiting: mine.slice(0, end),
    more: false,
    base,
    only: (there ?? []).slice(0, past).filter((c) => !here.some((x) => isSame(x.sha, c.sha))),
  }
}
/** What another environment runs and this one's branch doesn't have: said, for a person looks for it. */
export function onlyIn(other: readonly Commit[], here: readonly Commit[], runs: string | null): readonly Commit[] {
  const at = other.findIndex((c) => isSame(c.sha, runs))
  const end = other.findIndex((c, i) => i >= at && here.some((x) => isSame(x.sha, c.sha)))
  return at < 0 || end < 0 ? [] : other.slice(at, end)
}

// ── What it would do there ──────────────────────────────────────────────────

/** A setting its file says one way and somebody set another. */
export interface Replaced {
  setting: string
  /** `health check waits 30 s → 60 s`, at most three. */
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
  /** Its workers, their machines, and what is made for them. */
  frame: Frame
}

const SETTING: Record<string, string> = {
  web: 'who can open it',
  build: 'how it is built',
  runtimes: 'its runtimes',
  release: 'what runs first',
  healthcheck: 'its health check',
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
/** Whose each of its parts is: alone, `timeout` says nothing. */
const OF: Record<string, string> = {
  web: 'its address',
  build: 'build',
  runtimes: 'runtime',
  release: 'what runs first',
  healthcheck: 'health check',
}
const PART: Record<string, string> = {
  access: 'is open to',
  timeout: 'waits',
  path: 'asks',
  command: 'runs',
  worker: 'is run by',
}
export function wordsOf(set: unknown, file: unknown, setting = ''): string[] {
  const [was, is] = [new Map(flat(set)), new Map(flat(file))]
  return [...new Set([...was.keys(), ...is.keys()])]
    .filter((k) => was.get(k) !== is.get(k))
    .slice(0, 3)
    .map((k) => {
      const [a, b] = [was, is].map((of) => brief(of.get(k) ?? 'not set')).map(k === 'timeout' ? timeText : (x) => x)
      return [OF[setting], PART[k] ?? k, `${a} → ${b}`].filter((x) => x).join(' ')
    })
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
  const lacks = [...names].map((name) => ({ name, readers: readers.get(name) ?? [] }))
  return {
    ...plan,
    mark: str(o?.fingerprint),
    lacks,
    frame: frameOf(inside, lacks),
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
      return setting ? { setting: SETTING[setting] ?? setting, words: wordsOf(r.console, r.file, setting) } : null
    }),
  }
}
/** Whether somebody has to say yes to it there, and to what. */
export const asksYes = (r: Pick<Review, 'makes' | 'replaces'> | null): string[] => [
  ...(r?.makes.length ? [`it makes ${and(r.makes)}`] : []),
  ...(r?.replaces.length ? [`the file changes ${and(r.replaces.map((x) => x.setting))}`] : []),
]
/** What is sent with that yes. */
export const yesTo = (r: Pick<Review, 'makes' | 'replaces'> | null): Json => ({
  ...(r?.makes.length ? { confirm_resources: true } : {}),
  ...(r?.replaces.length ? { confirm_overrides: true } : {}),
})

/** One thing a commit brings there that it lacks: said in its line, by the one that brought it. */
export interface Fact {
  id: string
  text: string
  /** It stops there until somebody answers. */
  stops: boolean
}
export const factsOf = (r: Review): Fact[] => [
  ...r.lacks.map((x) => ({ id: `lacks ${x.name}`, text: `needs ${x.name}`, stops: true })),
  ...r.makes.map((x) => ({ id: `makes ${x}`, text: `makes ${x}`, stops: false })),
  ...(r.workers?.added ?? []).map((x) => ({ id: `worker ${x}`, text: `a new worker, ${x}`, stops: false })),
  ...r.replaces.map((x) => ({ id: `file ${x.setting}`, text: `the file sets ${x.setting}`, stops: false })),
]

/**
 * Which commit brought something: the oldest whose review has it. What one
 * brings the ones after it have too, so half of what is left is asked for at
 * a time. `has` is null where that commit isn't read yet; `read` is every one
 * this looks at, for whoever keeps them read.
 */
export function broughtBy(
  waiting: readonly Commit[],
  has: (sha: string) => boolean | null,
): { by: Commit | null; read: string[] } {
  let [there, not] = [0, waiting.length]
  const read: string[] = []
  while (not - there > 1) {
    const half = (there + not) >> 1
    const { sha } = waiting[half]
    read.push(sha)
    const known = has(sha)
    if (known === null) return { by: null, read }
    if (known) there = half
    else not = half
  }
  return { by: waiting[there] ?? null, read }
}
/** By commit, what it brought; and the ones to read to know. `newest` is the review of all of it. */
export function broughtAll(
  c: Pick<Crossing, 'waiting' | 'more'>,
  newest: Review | null,
  reviewOf: (sha: string) => Review | null,
): { by: ReadonlyMap<string, readonly Fact[]>; read: readonly string[] } {
  const [by, read] = [new Map<string, Fact[]>(), new Set<string>()]
  for (const fact of newest ? factsOf(newest) : []) {
    if (read.size >= MOST_READ) break
    const found = broughtBy(c.waiting, (sha) => {
      const r = reviewOf(sha)
      return r && factsOf(r).some((f) => f.id === fact.id)
    })
    for (const sha of found.read) read.add(sha)
    // Where the list ended first, the oldest one in it is only the last that could be looked at.
    if (!found.by || (c.more && found.by === c.waiting[c.waiting.length - 1])) continue
    by.set(found.by.sha, [...(by.get(found.by.sha) ?? []), fact])
  }
  return { by, read: [...read] }
}
/** Each is a whole plan of iii cloud's: past so many, what a commit brings isn't said in its line. */
const MOST_READ = 8

// ── In words ────────────────────────────────────────────────────────────────

/** `5 commits wait on staging`, `2 of 5 commits go to production`. */
export function upTitle(way: Ready, c: Crossing, taken: number): string {
  const all = c.waiting.length
  if (!all) return c.more ? 'They can’t be compared' : `${capital(way.to.name)} has all of ${way.from.name}`
  const n = c.more ? `More than ${many(all, 'commit')}` : many(all, 'commit')
  if (taken < all) return `${taken} of ${c.more ? 'more than ' : ''}${many(all, 'commit')} to ${way.to.name}`
  return `${n} ${all === 1 && !c.more ? 'waits' : 'wait'} in ${way.from.name}`
}
/** What is missing on the other side, as a title of its own. */
export function needTitle(to: Env, r: Review | null): string {
  if (!r) return `What ${to.name} lacks isn’t known`
  if (r.blocks.length) return 'Something stands in its way'
  if (r.lacks.length) return `It lacks ${r.lacks.length === 1 ? 'one secret' : `${r.lacks.length} values`}`
  if (r.makes.length || r.replaces.length) return 'It waits there for a yes'
  return `${capital(to.name)} has what it needs`
}
const capital = (text: string): string => `${text.charAt(0).toUpperCase()}${text.slice(1)}`

/** Whether a pull request is between the two: they deploy two branches. */
export const byPull = (way: Ready): boolean => way.from.branch !== way.to.branch

/** From the press on, one thing after the other; `null`: what it does there couldn't be read. */
export function upSteps(way: Ready, taken: number, review: Review | null): StepItem[] {
  const { from, to } = way
  const yes = asksYes(review)
  const [lacks, serves] = [review?.lacks.length ?? 0, to.current?.number ?? null]
  const names = and(review?.lacks.map((x) => x.name) ?? [], 3)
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
            detail: `${many(taken, 'commit')} from ${from.branch} into ${to.branch}. ${capital(to.name)} stays as it is.`,
          },
          { title: 'Somebody merges it there', detail: begins },
        ]
      : []),
    ...(yes.length || lacks
      ? [
          {
            title: 'It waits for you here',
            detail: capital(`${and([...(lacks ? [`it has no value for ${names}`] : []), ...yes])}.`),
          },
        ]
      : []),
    ...bringsOf(review, serves, hostOf(to.url)),
  ]
}
