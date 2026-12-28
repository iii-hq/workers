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
  /** Who gh is signed in as at github.com: the worker answers a picture to nobody else. */
  reader: string
}
/** The day as it was recorded, with the files of a pull request whose files nobody asked for then. */
function recorded(): Json {
  const day: Json = JSON.parse(RECORDED)
  const { card, read_at } = day['github::item {"number":477,"repo":"acme/shop"}']
  const file = { path: 'web/src/address.ts', status: 'modified', additions: 311, deletions: 280, viewed: false }
  day['github::pr::files {"number":477,"patches":true,"repo":"acme/shop"}'] = {
    read_at,
    head_sha: card.pr.head_sha,
    total: 12,
    files: [{ ...file, was: null, changed_since: false, open_threads: 0, patch: null, no_patch: 'too_big' }],
    threads: [],
  }
  return day
}
export const world = (more: Partial<World> = {}): World => ({
  day: recorded(),
  broken: {},
  output: {},
  shapes: {},
  picture: new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 0]),
  reader: 'ana',
  ...more,
})

/** The day when only these wait. */
export const only = (...numbers: number[]): World => {
  const w = world()
  const p = w.day['github::pending {}']
  for (const r of p.repos) r.items = r.items.filter((c: Json) => numbers.includes(c.number))
  p.order = numbers.map((number) => p.order.find((r: Json) => r.number === number))
  return w
}

const REPOS = 'github::pending {}'
type Went = [workflow: string, outcome: string, many: number]
export const checksOf = (went: Went[]): Json[] =>
  went.flatMap(([workflow, outcome, many], w) =>
    Array.from({ length: many }, (_, i) => ({
      name: `${workflow} ${i + 1}`,
      workflow,
      outcome,
      started_at: new Date(NOW - 250 * SECOND).toISOString(),
      completed_at: outcome === 'running' ? null : new Date(NOW - 60 * SECOND).toISOString(),
      run_id: 491_000 + w,
      link: null,
    })),
  )
/** Ana's own drafts, over the day: one with checks that run, one that failed, one that passed, one with conflicts and no checks. */
export function drafts(w: World = world()): World {
  const day = w.day[REPOS]
  const from = (repo: string) => day.repos.find((r: Json) => r.repo === repo)
  const like = from(SHOP).items.find((c: Json) => c.number === 477)
  const add = (repo: string, number: number, title: string, minutes: number, went: Went[], more: Json = {}) => {
    const card = JSON.parse(JSON.stringify(like))
    const all = checksOf(went)
    const many = (o: string) => all.filter((c) => c.outcome === o).length
    const checks = {
      passed: many('passed'),
      failed: many('failed'),
      cancelled: 0,
      running: many('running'),
      broken: [],
    }
    const at = new Date(NOW - minutes * MINUTE).toISOString()
    Object.assign(card, {
      repo,
      number,
      title,
      author: day.viewer,
      updated_at: at,
      waits: { ...card.waits, reason: 'draft', who: null },
    })
    card.url = `https://github.com/${repo}/pull/${number}`
    Object.assign(card.pr, { draft: true, waits_for: [], checks: { total: all.length, ...checks }, ...more })
    from(repo).items.push(card)
    from(repo).items.sort((a: Json, b: Json) => (a.updated_at < b.updated_at ? 1 : -1))
    day.order.push({ repo, number })
    const item = JSON.parse(JSON.stringify(itemOf(w, 477)))
    item.card = card
    item.can = { ...item.can, review: false, ready: true }
    item.talk = []
    Object.assign(item.pull, { head: `ana/${number}`, checks: all })
    const files = 'github::pr::files {"number":477,"patches":true,"repo":"acme/shop"}'
    w.day[`github::pr::files {"number":${number},"patches":true,"repo":"${repo}"}`] = w.day[files]
    w.day[`github::item {"number":${number},"repo":"${repo}"}`] = item
  }
  add(SHOP, 491, 'Address form keeps what was typed', 40, [
    ['Unit', 'passed', 8],
    ['Lint and types', 'passed', 5],
    ['End to end', 'passed', 3],
    ['End to end', 'running', 2],
  ])
  const choices = JSON.parse(JSON.stringify(w.day['github::repo::choices {"repo":"acme/shop"}']))
  const [mira, leo] = ['mira', 'leo'].map((login) => choices.people.find((p: Json) => p.login === login))
  choices.suggested = [
    { who: mira, wrote: false, reviewed: true },
    { who: leo, wrote: true, reviewed: false },
  ]
  w.day['github::repo::choices {"number":491,"repo":"acme/shop"}'] = choices
  add('acme/mailer', 99, 'Retry a 421 after a minute', 2880, [], { conflicts: true })
  itemOf(w, 99, 'acme/mailer').pull.last_run = {
    commit: { sha: '4be0d17', headline: 'Wait before the second try' },
    at: new Date(NOW - 2 * 24 * 60 * MINUTE).toISOString(),
    behind: 1,
    checks: checksOf([
      ['Unit', 'passed', 6],
      ['Lint', 'passed', 3],
    ]),
  }
  add('acme/billing', 214, 'Refund receipt shows the net total', 1440, [['CI', 'passed', 11]])
  add('acme/billing', 215, 'Round the tax once', 1500, [
    ['CI', 'passed', 10],
    ['CI', 'failed', 1],
  ])
  return w
}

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
  'github::pr::ready',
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
const SHOP = 'acme/shop'
export const itemOf = (w: World, number: number, repo = SHOP): Json =>
  w.day[`github::item {"number":${number},"repo":"${repo}"}`]
/** Every answer that has a card of it. */
const cardsOf = (w: World, number: number, repo: string): Json[] =>
  Object.values(w.day)
    .flatMap((a: Json) => [
      a.card,
      ...(a.prs ?? []),
      ...(a.issues ?? []),
      ...(a.repos ?? []).flatMap((r: Json) => r.items ?? []),
    ])
    .filter((c) => c?.number === number && c.repo === repo)

/** Somebody pushes these commits, by their headlines: GitHub says so from now on. The newest of them. */
export function push(w: World, number: number, headlines: string[], repo = SHOP): string {
  const item = itemOf(w, number, repo)
  const old = item.talk.flatMap((e: Json) => e.commits ?? []).length
  const shas = headlines.map((_, i) => `e${String(old + i).padStart(2, '0')}`.repeat(14).slice(0, 40))
  item.talk.push({
    kind: 'commits',
    at: new Date(NOW).toISOString(),
    who: { login: 'mira', name: 'Mira', bot: false },
    commits: headlines.map((headline, i) => ({ sha: shas[i].slice(0, 7), headline })),
  })
  const head = shas[shas.length - 1]
  for (const c of cardsOf(w, number, repo)) c.pr.head_sha = head
  const files = w.day[`github::pr::files {"number":${number},"patches":true,"repo":"${repo}"}`]
  if (files) files.head_sha = head
  return head
}
/** It waits for the person no more. */
export function leave(w: World, number: number, repo = SHOP): void {
  const all = w.day['github::pending {}']
  for (const r of all.repos) r.items = r.items.filter((c: Json) => c.number !== number || c.repo !== repo)
  all.order = all.order.filter((r: Json) => r.number !== number || r.repo !== repo)
  const item = itemOf(w, number, repo)
  if (item) item.card.waits = null
}

/**
 * What a write does to what is there, and what gh says of it: as gh 2.107
 * does, one that found it done already ends well with a warning alone. What
 * GitHub or the worker refuse is refused here.
 */
function carryOut(w: World, fn: string, p: Json): Json {
  const item = itemOf(w, p.number, p.repo)
  const done = { output: w.output[fn] ?? '' }
  const already = (note: string) => ({ output: '', note, unchanged: true })
  const refuse = (message: string) => {
    throw new HostError('github_error', `${fn}: gh exited 1: ${message}`)
  }
  if (fn === 'github::run::rerun') {
    const runs = Object.values(w.day).flatMap((a: Json) => a.pull?.checks ?? [])
    return runs.some((c: Json) => c.run_id === p.run_id) ? done : refuse(`run ${p.run_id} cannot be rerun`)
  }
  if (!item) return done
  const { card, pull } = item
  const which = `${p.repo}#${p.number}`
  const moved = (read: string) => {
    const [head, was] = [card.pr.head_sha, read ?? 'none'].map((s) => s.slice(0, 7))
    throw new HostError('head_moved', `${which}: the newest commit is ${head}, not ${was}. Nothing was sent.`)
  }
  const me = item.viewer
  switch (fn) {
    case 'github::pr::review': {
      const yes = p.event === 'approve'
      if (!yes && p.event !== 'request-changes') {
        if (!/^[0-9a-f]{40}$/.test(p.commit_sha ?? '')) return refuse('No commit found for SHA (HTTP 422)')
        if (!p.body && !p.comments?.length) return refuse('Unprocessable Entity (HTTP 422)')
        return done
      }
      if (card.state !== 'OPEN') return refuse('Can not review a closed pull request')
      if (card.author.login === me.login) return refuse('Can not approve your own pull request (HTTP 422)')
      if (!yes && !p.body) return refuse('body cannot be blank for request-changes review')
      if (p.commit_sha !== card.pr.head_sha) return moved(p.commit_sha)
      pull.my_review = { id: 900, approved: yes, older: false }
      for (const c of cardsOf(w, p.number, p.repo))
        c.pr.opinions = [...c.pr.opinions.filter((o: Json) => o.who.login !== me.login), { who: me, approved: yes }]
      if (card.waits?.reason === 'review') leave(w, p.number, p.repo)
      return done
    }
    case 'github::pr::dismiss-review':
      if (pull.my_review?.id !== p.review_id) return refuse('Not Found (HTTP 404)')
      pull.my_review = null
      return done
    case 'github::issue::edit':
    case 'github::pr::edit': {
      const choices = w.day[`github::repo::choices {"repo":"${p.repo}"}`]
      for (const name of p.add_labels ?? [])
        if (choices && !choices.labels.some((l: Json) => l.name === name)) return refuse(`'${name}' not found`)
      const names = (all: Json[], add: string[] = [], remove: string[] = [], key: string) => [
        ...all.filter((x) => !remove.includes(x[key])),
        ...add.filter((n) => !all.some((x) => x[key] === n)).map((n) => ({ [key]: n })),
      ]
      card.labels = names(card.labels, p.add_labels, p.remove_labels, 'name')
      card.assignees = names(card.assignees, p.add_assignees, p.remove_assignees, 'login')
      return done
    }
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
      if (p.head_sha !== card.pr.head_sha) return moved(p.head_sha)
      if (p.base !== undefined && p.base !== pull.base)
        throw new HostError(
          'base_moved',
          `${which} goes into ${pull.base} now, not into ${p.base}. Nothing was merged.`,
        )
      if (pull.queue) {
        if (p.delete_branch) return refuse('X Cannot use `-d` or `--delete-branch` when merge queue enabled')
        pull.in_queue = true
        return { ...done, note: `The merge strategy for ${pull.base} is set by the merge queue` }
      }
      if (['CLEAN', 'HAS_HOOKS', 'UNSTABLE'].includes(pull.merge_state)) {
        Object.assign(card, { state: 'MERGED' })
        pull.merged_by = me
        leave(w, p.number, p.repo)
      } else if (p.auto) pull.auto_method = p.method
      else refuse(`X Pull request ${which} is not mergeable: the base branch policy prohibits the merge.`)
      return done
    case 'github::pr::ready': {
      if (card.state !== 'OPEN')
        return refuse(`X Pull request ${which} is closed. Only draft pull requests can be marked as "ready for review"`)
      const draft = p.undo === true
      const unchanged = card.pr.draft === draft
      const why = w.broken['github::pr::ready reviewers']
      for (const c of cardsOf(w, p.number, p.repo)) c.pr.draft = draft
      if (!draft && card.waits?.reason === 'draft') leave(w, p.number, p.repo)
      return {
        draft,
        unchanged,
        asked: why ? [] : (p.reviewers ?? []),
        not_asked: why ? { code: why.code, message: why.message } : null,
      }
    }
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

/**
 * The device's own watch on a step is wall time. On a machine that does much
 * else it says nothing of the script: test/work.ts looks at what a step takes.
 */
const NET = { stepBudgetMs: 5_000 } as const

export async function app(w: World = world(), options: Partial<TestHostOptions> = {}): Promise<TestHost> {
  const fails = (fn: string) => {
    if (w.broken[fn]) throw w.broken[fn]
  }
  const calls: Json = {
    'github::pr::artifact-media': (p: Json) => {
      fails('github::pr::artifact-media')
      if (p.login !== undefined && p.login !== w.reader)
        throw new HostError('account_changed', 'gh signed in as somebody else meanwhile; ask again')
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
    ...NET,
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

/** Every file that is on screen or could be: what the app is asked to fetch. */
export const files = (host: TestHost): Json[] => {
  const out: Json[] = []
  const walk = (v: unknown): void => {
    if (!v || typeof v !== 'object') return
    if (typeof (v as Json).fn === 'string') out.push(v as Json)
    for (const x of Object.values(v)) walk(x)
  }
  walk(host.tree())
  return out
}

/** The most that one answer of the worker has: 240,000 characters, six texts whole and the others as long as still fit. */
export const sent = (comments: Json[]): Json[] =>
  comments.map((c, i) => {
    const body = i < 6 ? c.body : c.body.slice(0, Math.floor(120_000 / (comments.length - 6)))
    return { ...c, body, cut: body.length < c.body.length }
  })

/** Presses as somebody who looked first: a button that decides hears nothing in its first half second. */
export async function pressed(host: TestHost, tag: string): Promise<void> {
  if (host.find(tag).props?.enabled === false) await host.tick(500)
  await host.press(tag)
  await host.settle()
}

/** What a wide window says it is. */
export const WIDE = { env: { windowClass: 'wide', width: 1366, height: 860 } } as const
