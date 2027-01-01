/**
 * What the worker answers, read entry by entry: a list with one bad entry
 * loses that entry, not the page. The shapes are src/reads' in the worker.
 */

export type Json = Record<string, unknown>

export const obj = (v: unknown): Json | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : null)
export const str = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null)
export const text = (v: unknown): string => (typeof v === 'string' ? v : '')
export const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0)
export const id = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
export const yes = (v: unknown): boolean => v === true
/** Epoch ms of an RFC 3339 time. */
export const moment = (v: unknown): number | null => {
  const at = typeof v === 'string' ? Date.parse(v) : Number.NaN
  return Number.isNaN(at) ? null : at
}
export function list<T>(v: unknown, read: (o: Json) => T | null): T[] {
  if (!Array.isArray(v)) return []
  const out: T[] = []
  for (const entry of v) {
    const o = obj(entry)
    const it = o && read(o)
    if (it) out.push(it)
  }
  return out
}
export const strings = (v: unknown): string[] =>
  Array.isArray(v) ? v.filter((s): s is string => typeof s === 'string') : []

export interface Person {
  login: string
  name: string | null
  bot: boolean
}
export const person = (v: unknown): Person | null => {
  const o = obj(v)
  const login = str(o?.login)
  return o && login ? { login, name: str(o.name), bot: yes(o.bot) } : null
}
/** GitHub shows a deleted account so. */
/** Where it is on GitHub, before it was read: one address serves both kinds. A repository elsewhere names its host. */
export const urlOf = (r: Ref): string =>
  `https://${r.repo.split('/').length > 2 ? '' : 'github.com/'}${r.repo}/issues/${r.number}`

export const GHOST: Person = { login: 'ghost', name: null, bot: false }

export interface Label {
  name: string
  color: string
}
const label = (o: Json): Label | null => (str(o.name) ? { name: text(o.name), color: text(o.color) } : null)

export interface Ref {
  repo: string
  number: number
}
export const ref = (o: Json): Ref | null =>
  str(o.repo) && id(o.number) ? { repo: text(o.repo), number: num(o.number) } : null
export const keyOf = (r: Ref): string => `${r.repo}#${r.number}`

export interface Checks {
  total: number
  passed: number
  failed: number
  cancelled: number
  running: number
  broken: { name: string; run: number | null }[]
}

export interface PullFacts {
  draft: boolean
  additions: number
  deletions: number
  files: number
  head: string
  checks: Checks
  opinions: { who: Person; approved: boolean; at: number | null }[]
  waitsFor: Person[]
  decision: string | null
  conflicts: boolean
  ready: boolean
  autoMerge: boolean
  closes: Ref[]
  /** What GitHub did not answer of it this time, `merge` or `checks`: nothing is known of that. */
  unread: string[]
}

const REASONS = ['ready', 'checks', 'conflicts', 'reply', 'changes', 'review', 'assigned', 'draft'] as const
export type Reason = (typeof REASONS)[number]

export interface Waits {
  reason: Reason
  who: Person | null
  at: number | null
  text: string | null
  question: boolean
  path: string | null
  line: number | null
  side: 'LEFT' | 'RIGHT'
  hunk: string | null
  comment: number | null
}

export interface Card extends Ref {
  kind: 'pr' | 'issue'
  title: string
  url: string
  state: string
  reason: string | null
  author: Person
  created: number | null
  updated: number | null
  excerpt: string
  labels: Label[]
  milestone: string | null
  assignees: Person[]
  comments: number
  pr: PullFacts | null
  closers: Ref[]
  waits: Waits | null
}

function facts(v: unknown): PullFacts | null {
  const o = obj(v)
  if (!o) return null
  const c = obj(o.checks) ?? {}
  return {
    draft: yes(o.draft),
    additions: num(o.additions),
    deletions: num(o.deletions),
    files: num(o.files),
    head: text(o.head_sha),
    checks: {
      total: num(c.total),
      passed: num(c.passed),
      failed: num(c.failed),
      cancelled: num(c.cancelled),
      running: num(c.running),
      broken: list(c.broken, (b) => (str(b.name) ? { name: text(b.name), run: id(b.run_id) } : null)),
    },
    opinions: list(o.opinions, (p) => {
      const who = person(p.who)
      return who && { who, approved: yes(p.approved), at: moment(p.at) }
    }),
    waitsFor: list(o.waits_for, person),
    decision: str(o.decision),
    conflicts: yes(o.conflicts),
    ready: yes(o.ready),
    autoMerge: yes(o.auto_merge),
    closes: list(o.closes, ref),
    unread: strings(o.unread),
  }
}

function waits(v: unknown): Waits | null {
  const o = obj(v)
  if (!o || !(REASONS as readonly string[]).includes(text(o.reason))) return null
  return {
    reason: o.reason as Reason,
    who: person(o.who),
    at: moment(o.at),
    text: str(o.text),
    question: yes(o.question),
    path: str(o.path),
    line: id(o.line),
    side: o.side === 'LEFT' ? 'LEFT' : 'RIGHT',
    hunk: str(o.hunk),
    comment: id(o.comment_id),
  }
}

export function card(v: unknown): Card | null {
  const o = obj(v)
  const r = o && ref(o)
  if (!o || !r) return null
  return {
    ...r,
    kind: o.kind === 'issue' ? 'issue' : 'pr',
    title: text(o.title),
    url: text(o.url),
    state: text(o.state),
    reason: str(o.state_reason),
    author: person(o.author) ?? GHOST,
    created: moment(o.created_at),
    updated: moment(o.updated_at),
    excerpt: text(o.excerpt),
    labels: list(o.labels, label),
    milestone: str(obj(o.milestone)?.title),
    assignees: list(o.assignees, person),
    comments: num(o.comments),
    pr: facts(o.pr),
    closers: list(o.closers, ref),
    waits: waits(o.waits),
  }
}

/** GitHub's code for what went wrong, and its words. */
export interface Problem {
  code: string
  message: string
}
const problem = (o: Json | null): Problem | null =>
  o && str(o.message) ? { code: text(o.code), message: text(o.message) } : null

/** What every read says besides its answer. */
export interface Told {
  /** The host that answered. */
  host: string
  /** When GitHub was read. */
  readAt: number | null
  /** Why this is an older answer. */
  late: Problem | null
  /** How long it may stand, in ms. */
  refresh: number
  /** What GitHub kept back. */
  problems: Problem[]
  /** From before the app was opened, off this device: nothing can be decided from it. */
  kept: boolean
}
const told = (o: Json): Told => ({
  host: text(o.host),
  readAt: moment(o.read_at),
  late: problem(obj(o.late)),
  refresh: num(o.refresh_ms) || 60_000,
  problems: list(o.problems, problem),
  kept: yes(o.kept),
})

export interface Pending extends Told {
  viewer: Person
  /** Where the page after this one begins, null when this is the last. */
  next: string | null
  /** Open and in no page so far. */
  leftOut: number
  /** `problem`: why one of them could not be read. */
  repos: { repo: string; prs: number; issues: number; items: Card[]; problem: Problem | null }[]
  order: Ref[]
}
export function pending(v: unknown): Pending | null {
  const o = obj(v)
  if (!o || !Array.isArray(o.repos)) return null
  return {
    ...told(o),
    viewer: person(o.viewer) ?? GHOST,
    next: str(o.next),
    leftOut: num(o.left_out),
    repos: list(o.repos, (r) =>
      str(r.repo)
        ? {
            repo: text(r.repo),
            prs: num(r.open_prs),
            issues: num(r.open_issues),
            items: list(r.items, card),
            problem: problem(obj(r.problem)),
          }
        : null,
    ),
    order: list(o.order, ref),
  }
}

/** Of what was there, what comes after `now` ends: it stands until that page is read again. */
export function before(was: Pending, now: Pending): Pending {
  const end = now.next ? Date.parse(now.next) : 0
  const after = (c: Card) => (c.updated ?? 0) <= end
  const repos = was.repos.map((r) => ({ ...r, items: r.items.filter(after) }))
  const kept = new Set(repos.flatMap((r) => r.items).map(keyOf))
  const { next, leftOut, late, problems } = now
  return { ...was, next, leftOut, late, problems, repos, order: was.order.filter((r) => kept.has(keyOf(r))) }
}

/** The page `after` under what was there: each thing once, as the first page has it. */
export function joined(p: Pending, after: Pending): Pending {
  const there = new Set(p.repos.flatMap((r) => r.items).map(keyOf))
  const repos = p.repos.map((r) => ({ ...r }))
  for (const more of after.repos) {
    const items = more.items.filter((c) => !there.has(keyOf(c)))
    const known = repos.find((r) => r.repo === more.repo)
    if (known) known.items = [...known.items, ...items]
    else if (items.length) repos.push({ ...more, items })
  }
  // One where nothing waits comes after those where something does.
  const busy = repos.filter((r) => r.items.length)
  return {
    ...p,
    next: after.next,
    leftOut: after.leftOut,
    late: p.late ?? after.late,
    problems: [...p.problems, ...after.problems.filter((x) => !p.problems.some((y) => y.message === x.message))],
    repos: [...busy, ...repos.filter((r) => !r.items.length)],
    order: [...p.order, ...after.order.filter((r) => !there.has(keyOf(r)))],
  }
}

export interface Known {
  repo: string
  description: string | null
  prs: number
  issues: number
}
export const recent = (v: unknown): Known[] | null => {
  const o = obj(v)
  if (!o || !Array.isArray(o.repos)) return null
  return list(o.repos, (r) =>
    str(r.repo)
      ? { repo: text(r.repo), description: str(r.description), prs: num(r.open_prs), issues: num(r.open_issues) }
      : null,
  )
}

export interface Milestone {
  title: string
  due: number | null
  open: number
  closed: number
}
const milestone = (o: Json): Milestone | null =>
  str(o.title) ? { title: text(o.title), due: moment(o.due_on), open: num(o.open), closed: num(o.closed) } : null

export interface Overview extends Told {
  viewer: Person
  repo: string
  url: string
  hasIssues: boolean
  canTriage: boolean
  archived: boolean
  openPrs: number
  openIssues: number
  milestones: Milestone[]
  prs: Card[]
  prsTotal: number
  issues: Card[]
  issuesTotal: number
}
export function overview(v: unknown): Overview | null {
  const o = obj(v)
  if (!o || !str(o.repo)) return null
  return {
    ...told(o),
    viewer: person(o.viewer) ?? GHOST,
    repo: text(o.repo),
    url: text(o.url),
    hasIssues: yes(o.has_issues),
    canTriage: yes(o.can_triage),
    archived: yes(o.archived),
    openPrs: num(o.open_prs),
    openIssues: num(o.open_issues),
    milestones: list(o.milestones, milestone),
    prs: list(o.prs, card),
    prsTotal: num(o.prs_total),
    issues: list(o.issues, card),
    issuesTotal: num(o.issues_total),
  }
}

export interface Choices {
  labels: (Label & { description: string | null })[]
  people: Person[]
  milestones: Milestone[]
  /** Whom GitHub suggests for the review of one pull request: for what they committed, or said, before. */
  suggested: { who: Person; wrote: boolean; reviewed: boolean }[]
}
export function choices(v: unknown): Choices | null {
  const o = obj(v)
  if (!o || !Array.isArray(o.labels)) return null
  return {
    labels: list(o.labels, (l) => {
      const read = label(l)
      return read && { ...read, description: str(l.description) }
    }),
    people: list(o.people, person),
    milestones: list(o.milestones, milestone),
    suggested: list(o.suggested, (s) => {
      const who = person(s.who)
      return who && { who, wrote: yes(s.wrote), reviewed: yes(s.reviewed) }
    }),
  }
}

const OUTCOMES = ['passed', 'failed', 'running', 'skipped', 'cancelled'] as const
export type Outcome = (typeof OUTCOMES)[number]
export interface Check {
  name: string
  workflow: string | null
  outcome: Outcome
  started: number | null
  completed: number | null
  run: number | null
  link: string | null
}

export interface Comment {
  id: number | null
  who: Person
  at: number | null
  body: string
  /** GitHub has more of it than is here. */
  cut: boolean
}
export interface Thread {
  path: string
  line: number | null
  start: number | null
  side: 'LEFT' | 'RIGHT'
  resolved: boolean
  outdated: boolean
  hunk: string | null
  /** What a reply answers. */
  comment: number | null
  comments: Comment[]
  more: number
}
const thread = (o: Json): Thread | null => {
  const comments = list(o.comments, (c) => ({
    id: id(c.id),
    who: person(c.who) ?? GHOST,
    at: moment(c.at),
    body: text(c.body),
    cut: yes(c.cut),
  }))
  if (!str(o.path) || !comments.length) return null
  return {
    path: text(o.path),
    line: id(o.line),
    start: id(o.start_line),
    side: o.side === 'LEFT' ? 'LEFT' : 'RIGHT',
    resolved: yes(o.resolved),
    outdated: yes(o.outdated),
    hunk: str(o.hunk),
    comment: id(o.comment_id) ?? comments[0].id,
    comments,
    more: num(o.more),
  }
}

export interface Tie extends Ref {
  kind: 'pr' | 'issue'
  title: string
  state: string
}
const tie = (v: unknown): Tie | null => {
  const o = obj(v)
  const r = o && ref(o)
  return r && o ? { ...r, kind: o.kind === 'issue' ? 'issue' : 'pr', title: text(o.title), state: text(o.state) } : null
}

export interface Commit {
  sha: string
  headline: string
}
const commit = (o: Json | null): Commit | null =>
  o && str(o.sha) ? { sha: text(o.sha), headline: text(o.headline) } : null

export interface Entry {
  kind: string
  at: number | null
  who: Person
  id: number | null
  body: string
  cut: boolean
  url: string | null
  state: string | null
  hidden: string | null
  target: Person | null
  tie: Tie | null
  commits: Commit[]
  threads: Thread[]
}
const entry = (o: Json): Entry | null =>
  str(o.kind)
    ? {
        kind: text(o.kind),
        at: moment(o.at),
        who: person(o.who) ?? GHOST,
        id: id(o.id),
        body: text(o.body),
        cut: yes(o.cut),
        url: str(o.url),
        state: str(o.state),
        hidden: str(o.hidden),
        target: person(o.target),
        tie: tie(o.tie),
        commits: list(o.commits, commit),
        threads: list(o.threads, thread),
      }
    : null

export interface Pull {
  head: string
  base: string
  fork: boolean
  mergedAt: number | null
  mergedBy: Person | null
  checks: Check[]
  /** While its newest commit has no check: the last one before that had some. */
  lastRun: { sha: string; at: number | null; behind: number; checks: Check[] } | null
  mergeState: string
  methods: string[]
  deletesBranch: boolean
  autoMethod: string | null
  queue: boolean
  inQueue: boolean
  openThreads: number
  myReview: { id: number; approved: boolean; older: boolean } | null
}

export interface Can {
  review: boolean
  merge: boolean
  autoMerge: boolean
  /** Out of draft, and back. */
  ready: boolean
  close: boolean
  reopen: boolean
  triage: boolean
  write: boolean
}

export interface Item extends Told {
  viewer: Person
  card: Card
  body: string
  cut: boolean
  closedAt: number | null
  pull: Pull | null
  milestone: Milestone | null
  ties: Tie[]
  talk: Entry[]
  earlier: string | null
  can: Can
}

const check = (c: Json): Check | null => {
  const outcome = OUTCOMES.find((x) => x === c.outcome)
  if (!outcome || !str(c.name)) return null
  return {
    name: text(c.name),
    workflow: str(c.workflow),
    outcome,
    started: moment(c.started_at),
    completed: moment(c.completed_at),
    run: id(c.run_id),
    link: str(c.link),
  }
}
function pull(v: unknown): Pull | null {
  const o = obj(v)
  if (!o) return null
  const mine = obj(o.my_review)
  const run = obj(o.last_run)
  return {
    head: text(o.head),
    base: text(o.base) || 'main',
    fork: yes(o.fork),
    mergedAt: moment(o.merged_at),
    mergedBy: person(o.merged_by),
    checks: list(o.checks, check),
    lastRun: run && {
      sha: text(obj(run.commit)?.sha),
      at: moment(run.at),
      behind: num(run.behind),
      checks: list(run.checks, check),
    },
    mergeState: text(o.merge_state),
    methods: strings(o.methods),
    deletesBranch: yes(o.deletes_branch),
    autoMethod: str(o.auto_method),
    queue: yes(o.queue),
    inQueue: yes(o.in_queue),
    openThreads: num(o.open_threads),
    myReview: mine && id(mine.id) ? { id: num(mine.id), approved: yes(mine.approved), older: yes(mine.older) } : null,
  }
}

export function item(v: unknown): Item | null {
  const o = obj(v)
  const c = o && card(o.card)
  if (!o || !c) return null
  const can = obj(o.can) ?? {}
  return {
    ...told(o),
    viewer: person(o.viewer) ?? GHOST,
    card: c,
    body: text(o.body),
    cut: yes(o.cut),
    closedAt: moment(o.closed_at),
    pull: pull(o.pull),
    milestone: milestone(obj(o.milestone) ?? {}),
    ties: list(o.ties, tie),
    talk: list(o.talk, entry),
    earlier: str(o.earlier),
    can: {
      review: yes(can.review),
      merge: yes(can.merge),
      autoMerge: yes(can.auto_merge),
      ready: yes(can.ready),
      close: yes(can.close),
      reopen: yes(can.reopen),
      triage: yes(can.triage),
      write: yes(can.write),
    },
  }
}

/** Something to say about a line. */
export interface Remark {
  path: string
  line: number
  side: 'LEFT' | 'RIGHT'
  body: string
}
export interface ChangedFile {
  path: string
  was: string | null
  status: string
  additions: number
  deletions: number
  viewed: boolean
  changedSince: boolean
  openThreads: number
  patch: string | null
  /** Why there is no patch, in words. */
  noPatch: string | null
}
export interface Files extends Told {
  head: string
  total: number
  files: ChangedFile[]
  threads: Thread[]
}
export function files(v: unknown): Files | null {
  const o = obj(v)
  if (!o || !Array.isArray(o.files)) return null
  return {
    ...told(o),
    head: text(o.head_sha),
    total: num(o.total),
    files: list(o.files, (f) =>
      str(f.path)
        ? {
            path: text(f.path),
            was: str(f.was),
            status: text(f.status),
            additions: num(f.additions),
            deletions: num(f.deletions),
            viewed: yes(f.viewed),
            changedSince: yes(f.changed_since),
            openThreads: num(f.open_threads),
            patch: str(f.patch),
            noPatch: str(f.no_patch),
          }
        : null,
    ),
    threads: list(o.threads, thread),
  }
}

export interface FailedStep {
  job: string
  step: string | null
  errors: string[]
  lines: string[]
  leftOut: number
}
export const failedLog = (v: unknown): FailedStep[] | null => {
  const o = obj(v)
  if (!o || !Array.isArray(o.steps)) return null
  return list(o.steps, (s) => ({
    job: text(s.job),
    step: str(s.step),
    errors: strings(s.errors),
    lines: strings(s.lines),
    leftOut: num(s.left_out),
  }))
}

export interface Media {
  kind: 'picture' | 'video'
  url: string
  alt: string
  readable: boolean
  before: boolean
}
const media = (o: Json): Media | null =>
  str(o.url)
    ? {
        kind: o.kind === 'video' ? 'video' : 'picture',
        url: text(o.url),
        alt: text(o.alt),
        readable: yes(o.readable),
        before: yes(o.before),
      }
    : null

export interface ArtifactCard {
  number: number
  name: string
  kind: 'report' | 'html'
  url: string
  by: Person
  updated: number | null
  commit: string | null
  behind: number | null
  pictures: number
  videos: number
  media: Media[]
  excerpt: string
}
export interface Artifacts extends Told {
  viewer: Person
  /** The newest commit then: how far behind each is, is counted from it. */
  head: string
  available: boolean
  why: string | null
  artifacts: ArtifactCard[]
}
export function artifacts(v: unknown): Artifacts | null {
  const o = obj(v)
  if (!o || !Array.isArray(o.artifacts)) return null
  return {
    ...told(o),
    viewer: person(o.viewer) ?? GHOST,
    head: text(o.head_sha),
    available: yes(o.available),
    why: str(o.why),
    artifacts: list(o.artifacts, (a) =>
      id(a.number)
        ? {
            number: num(a.number),
            name: text(a.name),
            kind: a.kind === 'html' ? 'html' : 'report',
            url: text(a.url),
            by: person(a.by) ?? GHOST,
            updated: moment(a.updated_at),
            commit: str(a.commit),
            behind: id(a.behind),
            pictures: num(a.pictures),
            videos: num(a.videos),
            media: list(a.media, media),
            excerpt: text(a.excerpt),
          }
        : null,
    ),
  }
}

export interface Version {
  version: number
  at: number | null
  by: Person
  commit: Commit | null
  behind: number | null
}
export interface Artifact extends Told {
  viewer: Person
  number: number
  name: string
  kind: 'report' | 'html'
  url: string
  by: Person
  version: number
  versions: Version[]
  body: string
  cut: boolean
  /** Where its first pictures are, also how it was before: as many as a list has. */
  pictures: string[]
}
export function artifact(v: unknown): Artifact | null {
  const o = obj(v)
  if (!o || !id(o.number)) return null
  return {
    ...told(o),
    viewer: person(o.viewer) ?? GHOST,
    number: num(o.number),
    name: text(o.name),
    kind: o.kind === 'html' ? 'html' : 'report',
    url: text(o.url),
    by: person(o.by) ?? GHOST,
    version: num(o.version),
    versions: list(o.versions, (w) =>
      id(w.version)
        ? {
            version: num(w.version),
            at: moment(w.at),
            by: person(w.by) ?? GHOST,
            commit: commit(obj(w.commit)),
            behind: id(w.behind),
          }
        : null,
    ),
    body: text(o.body),
    cut: yes(o.cut),
    pictures: list(o.media, media)
      .filter((m) => m.kind === 'picture' && m.readable)
      .slice(0, 12)
      .map((m) => m.url),
  }
}
