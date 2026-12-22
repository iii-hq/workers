/** The github worker as the app sees it: the answers it gave over Acme's day (day.json, written by its own tests). */
import { readFileSync } from 'node:fs'
import { createTestHost, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'

export type Json = Record<string, any>

const RECORDED = readFileSync(new URL('./day.json', import.meta.url), 'utf8')
export const NOW = Date.parse('2026-12-18T17:26:00Z')
export const SECOND = 1000
export const MINUTE = 60_000

export interface World {
  /** The answers, by `<function> <payload>`: a test changes them. */
  day: Json
  /** A function that fails, and how. */
  broken: Record<string, HostError>
  /** What a write prints, nothing when it is not here. */
  output: Record<string, string>
  /** How wide and tall the picture at an address is, a phone's when it is not here. */
  shapes: Record<string, { width: number; height: number }>
  /** The picture every address of an attachment has. */
  picture: Uint8Array
}
export const world = (more: Partial<World> = {}): World => ({
  day: JSON.parse(RECORDED),
  broken: {},
  output: {},
  shapes: {},
  picture: new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 0]),
  ...more,
})

const READS = [
  'github::pending',
  'github::item',
  'github::repo::recent',
  'github::repo::overview',
  'github::repo::choices',
  'github::pr::files',
  'github::pr::artifacts',
  'github::pr::artifact',
  'github::run::failed-log',
]
const WRITES = [
  'github::run::rerun',
  'github::pr::review',
  'github::pr::dismiss-review',
  'github::pr::merge',
  'github::pr::disable-auto-merge',
  'github::pr::revert',
  'github::pr::viewed',
  'github::pr::reply',
  'github::pr::comment',
  'github::pr::edit',
  'github::issue::comment',
  'github::issue::edit',
  'github::issue::close',
  'github::issue::reopen',
  'github::issue::create',
]
/**
 * What a write does to what is there, and what gh says of it: as gh 2.107
 * does, one that found it done already ends well with a warning alone.
 */
function carryOut(w: World, fn: string, p: Json): Json {
  const item = w.day[`github::item {"number":${p.number},"repo":"${p.repo}"}`]
  const done = { output: w.output[fn] ?? '' }
  const already = (note: string) => ({ output: '', note, unchanged: true })
  const refuse = (message: string) => {
    throw new HostError('github_error', `${fn}: gh exited 1: ${message}`)
  }
  if (!item) return done
  const { card, pull } = item
  const which = `${p.repo}#${p.number}`
  switch (fn) {
    case 'github::issue::close':
      if (card.state === 'CLOSED') return already(`Issue ${which} (${card.title}) is already closed`)
      card.state = 'CLOSED'
      return done
    case 'github::issue::reopen':
      if (card.state === 'OPEN') return already(`Issue ${which} (${card.title}) is already open`)
      card.state = 'OPEN'
      return done
    case 'github::pr::merge':
      if (card.state === 'MERGED') return already(`Pull request ${which} was already merged`)
      if (pull.in_queue) return already(`Pull request ${which} is already queued to merge`)
      if (card.state === 'CLOSED') return refuse('GraphQL: Pull Request is closed (mergePullRequest)')
      if (p.head_sha !== card.pr.head_sha)
        return refuse('GraphQL: Head branch was modified. Review and try the merge again.')
      if (pull.queue) {
        if (p.delete_branch) return refuse('X Cannot use `-d` or `--delete-branch` when merge queue enabled')
        pull.in_queue = true
        return { ...done, note: `The merge strategy for ${pull.base} is set by the merge queue` }
      }
      if (['CLEAN', 'HAS_HOOKS', 'UNSTABLE'].includes(pull.merge_state)) card.state = 'MERGED'
      else if (p.auto) pull.auto_method = p.method
      else refuse(`X Pull request ${which} is not mergeable: the base branch policy prohibits the merge.`)
      return done
    case 'github::pr::disable-auto-merge':
      if (!pull.auto_method) return refuse('GraphQL: Can’t disable auto-merge for this pull request.')
      pull.auto_method = null
      return done
    case 'github::pr::revert':
      if (card.state !== 'MERGED')
        return refuse(`X Pull request ${which} can’t be reverted because it has not been merged`)
      return { output: w.output[fn] ?? `https://github.com/${p.repo}/pull/600` }
    default:
      return done
  }
}

const sorted = (o: Json) => JSON.stringify(Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1))))
export const keyFor = (fn: string, payload: Json): string => {
  const { fresh: _, ...rest } = payload
  return `${fn} ${sorted(rest)}`
}

export async function app(w: World = world(), options: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const fails = (fn: string) => {
    if (w.broken[fn]) throw w.broken[fn]
  }
  const calls: Json = {
    'github::pr::artifact-media': (p: Json) => {
      fails('github::pr::artifact-media')
      const html = p.artifact ? new TextEncoder().encode('<!doctype html><h1>Orders lost</h1>') : null
      const all = html ?? w.picture
      const from = p.offset ?? 0
      return {
        data: Buffer.from(all.slice(from, from + (p.length ?? all.length))).toString('base64'),
        size: all.length,
        mime: html ? 'text/html' : 'image/png',
        ...(html || from ? {} : (w.shapes[p.url] ?? { width: 390, height: 844 })),
      }
    },
  }
  for (const fn of READS) {
    calls[fn] = (p: Json) => {
      fails(fn)
      const key = keyFor(fn, p ?? {})
      if (!(key in w.day)) throw new HostError('not_found', `GraphQL: Could not resolve to ${key}`)
      return JSON.parse(JSON.stringify(w.day[key]))
    }
  }
  for (const fn of WRITES) {
    calls[fn] = (p: Json) => {
      fails(fn)
      return carryOut(w, fn, p)
    }
  }
  return createTestHost({
    bundle: inject('bundle'),
    ns: 'github',
    now: NOW,
    ...options,
    env: { timeZone: 'America/Sao_Paulo', ...options.env },
    calls: { ...calls, ...options.calls } as TestHostOptions['calls'],
  })
}

/** Every text on screen, in order: what a person reads. */
export function read(host: TestHost, target?: Parameters<TestHost['find']>[0]): string[] {
  const out: string[] = []
  const walk = (node: ReturnType<TestHost['find']> | null) => {
    if (!node || node.props?.visible === false) return
    if (node.type === 'Sheet' && !node.props?.open) return
    for (const name of ['title', 'text', 'subtitle', 'headline', 'detail', 'description', 'badge']) {
      const value = node.props?.[name]
      if (typeof value === 'string' && value) out.push(value)
    }
    for (const step of (node.props?.items as Json[] | undefined) ?? []) if (step.title) out.push(step.title)
    for (const children of Object.values(node.slots ?? {})) for (const child of children) walk(child)
  }
  walk(target ? host.find(target) : host.tree())
  return out
}

/** The calls of a function, newest last. */
export const called = (host: TestHost, fn: string): Json[] =>
  host.requests
    .filter((r) => r.method === 'call' && (r.args.fn ?? r.args.functionId) === fn)
    .map((r) => r.args.payload as Json)
export const shown = (host: TestHost, tag: string): boolean => host.findAll(tag).some((n) => n.props?.visible !== false)
export const deck = (host: TestHost) => host.deck.map((c) => [c.name, c.params])

/** What a wide window says it is. */
export const WIDE = { env: { windowClass: 'wide', width: 1366, height: 860 } } as const
