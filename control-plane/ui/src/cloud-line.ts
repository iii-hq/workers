/**
 * What a project has live in iii cloud, on one line (ARCHITECTURE-empresa
 * 6.5.2): the places between this machine and what is live, one of them open
 * with its words, the others a ring and a number. The order, the words and the
 * drawing are the ones iii cloud's own line has (its `path/model.ts`), so the
 * person reads the same line in both. Free of React; it only reads
 * `summary::get`'s `cloud`.
 */

import type { CloudEnvironment, CloudProject, ProjectCloud, ProjectSummary } from './types'

/** wait: needs the person; stuck: broken; run: under way; ok: live; ink: something to see; idle: nothing. */
export type LineTone = 'wait' | 'stuck' | 'run' | 'ok' | 'ink' | 'idle'
/** A step of a deployment: `none` is one it hasn't reached. */
export type LineStep = LineTone | 'none'

/** One place of the line. */
export interface Station {
  at: 'machine' | 'way' | 'live'
  tone: LineTone
  /** The one that matters now: it opens into a tinted pill with its words. */
  loud: boolean
  title: string
  detail: string
  /** The ring, in parts: one part is the whole ring. */
  ring: LineStep[]
  /** What the ring holds: an icon, or a number. */
  inside: 'laptop' | 'globe' | (string & {})
  /** A place with nothing in it yet. */
  dashed: boolean
  /** The line from here to the next place. */
  track: 'plain' | 'dotted' | 'waiting' | 'moving' | 'cut'
}

export interface CloudLine {
  id: string
  stations: Station[]
  /** The whole line as a sentence: its accessible name. */
  say: string
  /** When what is live went live; null when nothing is. */
  since: number | null
  /** The deployment the open place talks about; null when it is about the environment or its commits. */
  deployment: number | null
}

/** The same names iii cloud's console gives the six steps of a deployment, in their order. */
const STAGE: Record<string, string> = {
  validation: 'Validation',
  build: 'Build',
  resources: 'Resources',
  config_secrets: 'Config & secrets',
  workers: 'Workers',
  routes_tls: 'Routes & TLS',
}

/** Which place opens when several have something to say: the highest. */
const RANK = { trouble: 8, failed: 7, plan: 6, deploying: 5, github: 4, absent: 3, local: 2, quiet: 0 }

/** A place before it is known whether it is the one that opens. */
interface Draft {
  rank: number
  deployment?: number
  draw: (loud: boolean) => Station
  say: string
}

const whole = new Intl.NumberFormat('en-US')
const many = (n: number, one: string) => `${whole.format(n)} ${one}${n === 1 ? '' : 's'}`
const commits = (n: number) => many(n, 'commit')
const held = (n: number) => (n > 999 ? '999+' : String(n))
const isAre = (n: number) => (n === 1 ? 'is' : 'are')

function station(s: Pick<Station, 'at' | 'tone' | 'loud' | 'title' | 'inside'> & Partial<Station>): Station {
  return { detail: '', ring: [s.tone], dashed: false, track: 'plain', ...s }
}

/** The six steps by how each stands: what came before the one it is at passed. */
function stepsAt(stage: string | null, tone: LineTone): LineStep[] {
  const at = Object.keys(STAGE).indexOf(stage ?? '')
  return at < 0 ? [tone] : Object.keys(STAGE).map((_, i) => (i < at ? 'ok' : i === at ? tone : 'none'))
}

/** The commits only this machine has. */
function machineOf(e: CloudEnvironment): Draft | null {
  const n = (e.not_live?.count ?? 0) - (e.not_live?.on_github ?? 0)
  if (n <= 0) return null
  return {
    rank: RANK.local,
    say: `${commits(n)} on this machine ${isAre(n)} not live`,
    draw: (loud) =>
      station({
        at: 'machine',
        tone: 'ink',
        loud,
        title: loud ? `${commits(n)} not live` : commits(n),
        detail: 'On this machine',
        inside: held(n),
        track: 'dotted',
      }),
  }
}

/** What is on its way: a deployment that failed, waits or runs, else the branch's commits on GitHub. */
function wayOf(e: CloudEnvironment): Draft | null {
  const d = e.latest
  const serving = e.live ? `#${e.live.number} keeps serving` : 'Nothing is live yet'
  if (d?.status === 'failed') {
    const at = d.stage ? `failed at ${STAGE[d.stage] ?? d.stage}` : 'failed'
    return {
      rank: RANK.failed,
      deployment: d.number,
      say: `#${d.number} ${at}`,
      draw: (loud) =>
        station({ at: 'way', tone: 'stuck', loud, title: loud ? `#${d.number} ${at}` : `#${d.number}`, detail: serving, ring: stepsAt(d.stage, 'stuck'), inside: `#${d.number}`, track: 'cut' }),
    }
  }
  const plans = needOf(e, 'deployment_waits')
  if (d?.status === 'needs_action' || plans > 0) {
    const title = d?.status === 'needs_action' ? `#${d.number} needs you` : plans === 1 ? 'A plan waits for you' : `${plans} plans wait for you`
    return {
      rank: RANK.plan,
      deployment: d?.number,
      say: title,
      draw: (loud) =>
        station({ at: 'way', tone: 'wait', loud, title: loud ? title : d ? `#${d.number}` : '', detail: 'Nothing changes until you approve', inside: d ? `#${d.number}` : held(plans), track: 'waiting' }),
    }
  }
  if (d?.status === 'in_progress' || d?.status === 'queued') {
    const at = d.status === 'queued' ? 'Queued' : d.stage ? (STAGE[d.stage] ?? d.stage) : 'Starting'
    return {
      rank: RANK.deploying,
      deployment: d.number,
      say: `Deploying #${d.number}, ${d.status === 'queued' ? 'queued' : d.stage ? `at ${at}` : 'starting'}`,
      draw: (loud) =>
        station({ at: 'way', tone: 'run', loud, title: loud ? `Deploying #${d.number}` : `#${d.number}`, detail: at, ring: stepsAt(d.stage, 'run'), inside: `#${d.number}`, track: 'moving' }),
    }
  }
  const n = e.not_live?.on_github ?? 0
  if (n <= 0) return null
  return {
    rank: RANK.github,
    say: `${commits(n)}${e.branch ? ` of ${e.branch}` : ' on GitHub'} ${isAre(n)} not live`,
    draw: (loud) =>
      station({
        at: 'way',
        tone: 'ink',
        loud,
        title: loud ? `${commits(n)} not live` : commits(n),
        detail: e.branch ? `On GitHub, ${e.branch}` : 'On GitHub',
        inside: held(n),
        track: 'dotted',
      }),
  }
}

function needOf(e: CloudEnvironment, kind: string): number {
  return e.needs.find((n) => n.kind === kind)?.count ?? 0
}

/** What serves, and how it does. `keeps`: a deployment after it failed, so this one keeps serving. `where`: it is not production. */
function liveOf(e: CloudEnvironment | null, keeps: boolean, where: string | null): Draft {
  const inside = where ? ` in ${where}` : ''
  const at = { at: 'live', inside: 'globe' } as const
  const n = e?.live ? `#${e.live.number}` : null
  if (!e || (e.status === 'active' && !n && needOf(e, 'start_failed') === 0))
    return { rank: RANK.quiet, say: 'Nothing is live yet', draw: (loud) => station({ ...at, tone: 'idle', loud, title: 'Nothing live', dashed: true }) }
  /** It is up and something is wrong with it: one part of the ring says so. */
  const sick = (tone: LineTone, title: string, detail: string, say = `${title}. ${detail}`): Draft => ({
    rank: RANK.trouble,
    deployment: e.live?.number,
    say,
    draw: (loud) => station({ ...at, tone, loud, title: loud ? title : (n ?? title), detail, ring: n ? [tone, 'ok', 'ok'] : [tone] }),
  })
  const off = (rank: number, tone: LineTone, title: string, detail: string): Draft => ({
    rank,
    say: `${title}. ${detail}`,
    draw: (loud) => station({ ...at, tone, loud, title, detail }),
  })
  if (needOf(e, 'start_failed') > 0) return sick('stuck', `${e.name} didn't start`, n ? `${n} was live` : 'Nothing is live')
  if (e.status === 'deleting') return off(RANK.absent, 'idle', 'Deleting', `In ${e.name}`)
  if (e.status !== 'active')
    return needOf(e, 'included_use_spent') > 0 ? off(RANK.plan, 'wait', 'Stopped', 'The included use is spent') : off(RANK.absent, 'idle', 'Stopped', n ? `${n} starts again` : 'Nothing was live')
  const crash = needOf(e, 'crash_loop')
  if (crash > 0) return sick('stuck', crash === 1 ? 'A worker is in a crash loop' : `${crash} workers are in a crash loop`, `${n} is live`)
  if (e.health === 'down') return sick('stuck', `${n} is down`, `In ${e.name}`, `${n} is down in ${e.name}`)
  if (e.health === 'degraded') return sick('wait', `${n} is degraded`, `In ${e.name}`, `${n} is degraded in ${e.name}`)
  return { rank: RANK.quiet, say: `${n} ${keeps ? 'keeps serving' : 'is live'}${inside}`, draw: (loud) => station({ ...at, tone: 'ok', loud, title: `${n ?? ''}${inside}` }) }
}

/** The environment a line is of: production, or the one that has a deployment while production has none. */
const shownOf = (p: CloudProject): CloudEnvironment | null => p.elsewhere ?? p.environment

/** The line of one project of iii cloud: its production, else where it is live, by its name. */
export function lineOf(p: CloudProject): CloudLine {
  const e = shownOf(p)
  const way = e && wayOf(e)
  const live = liveOf(e, e?.latest?.status === 'failed', p.elsewhere?.name ?? null)
  const drafts = [e && machineOf(e), way, live].filter((d): d is Draft => d != null)
  const top = Math.max(...drafts.map((d) => d.rank))
  const open = top > RANK.quiet ? drafts.find((d) => d.rank === top) : undefined
  const stations = drafts.map((d) => d.draw(d === open))
  const only = stations[0]
  if (stations.length === 1 && only?.tone === 'ok') only.title = only.title.replace(/^#\d+/, '$& live')
  const since = e?.live?.at ? Date.parse(e.live.at) : Number.NaN
  return { id: p.id, stations, say: drafts.map((d) => `${d.say}.`).join(' '), since: Number.isNaN(since) ? null : since, deployment: open?.deployment ?? null }
}

// --- where its two links go ---------------------------------------------------------------

/** The page of the environment the line is of; the project's own when it has none. Null while the address isn't known. */
export function cloudHref(url: string | null | undefined, p: CloudProject): string | null {
  if (!url || !p.team_slug || !p.slug) return null
  const e = shownOf(p)
  const parts = [p.team_slug, p.slug, ...(e ? [e.name] : [])]
  return `${url.replace(/\/+$/, '')}/${parts.map(encodeURIComponent).join('/')}`
}

/** Where the `iii-cloud` page opens for a line: on its environment, at the deployment the line talks about. */
export function cloudPageContext(projectId: string, p: CloudProject, line: CloudLine): Record<string, unknown> {
  const e = shownOf(p)
  if (!e) return { at: 'start' }
  return { at: 'env', env: e.id, cloud_project: p.id, project: projectId, deployment: line.deployment }
}

// --- a project with no link ------------------------------------------------------------------

export interface CloudInvite {
  title: string
  /** Why there is nothing to show. */
  reason: string
  /** What the person can do about it here. */
  action: { label: string; context: Record<string, unknown> } | null
  /** Whether a project of iii cloud can be chosen by hand: it takes an account that answers. */
  choose: boolean
}

const SIGN_IN = { label: 'Sign in', context: { at: 'setup', step: 'signin' } }
const NOT_YET: Record<string, string> = {
  not_in_iii_cloud: 'On this machine',
  no_github: 'No GitHub remote yet',
  no_commits: 'No commits yet',
  no_git: 'No Git repository yet',
  no_folder: 'No folder on this machine',
}

export function inviteOf(why: string | null | undefined, folder?: string | null): CloudInvite {
  switch (why) {
    case 'signed_out':
      return { title: 'See what is live', reason: 'Signed out of iii cloud', action: SIGN_IN, choose: false }
    case 'api_key':
      return { title: 'See what is live', reason: "An API key can't link projects", action: SIGN_IN, choose: false }
    case 'unreachable':
      return { title: "iii cloud didn't answer", reason: 'It is asked again every minute', action: null, choose: false }
    case 'error':
      return { title: 'iii cloud answered with an error', reason: 'It is asked again every minute', action: null, choose: false }
  }
  const reason = why ? NOT_YET[why] : undefined
  // Git was slow, or the person took every link out: it says so without a reason.
  if (!reason) return { title: 'Not linked to iii cloud', reason: '', action: null, choose: true }
  return {
    title: 'Not in iii cloud yet',
    reason,
    action: why === 'not_in_iii_cloud' ? { label: 'Put it online', context: { at: 'setup', adding: true, ...(folder ? { path: folder } : {}) } } : null,
    choose: true,
  }
}

// --- a project of the machine ----------------------------------------------------------------

export type CloudView = { kind: 'lines'; projects: { project: CloudProject; line: CloudLine }[]; asOf: number | null } | { kind: 'invite'; invite: CloudInvite }

/**
 * What a project of the machine shows of iii cloud. Null where there is no
 * `iii-cloud` worker, before it answered, and for the invitation outside the
 * project's own view.
 */
export function cloudView(p: Pick<ProjectSummary, 'cloud' | 'cloud_why' | 'cloud_folder'> | null | undefined, inside: boolean): CloudView | null {
  if (!p || p.cloud === undefined) return null
  if (p.cloud) return { kind: 'lines', projects: p.cloud.projects.map((project) => ({ project, line: lineOf(project) })), asOf: staleAt(p.cloud) }
  return inside ? { kind: 'invite', invite: inviteOf(p.cloud_why, p.cloud_folder) } : null
}

/** When what it says is from, while iii cloud doesn't answer. */
function staleAt(cloud: ProjectCloud): number | null {
  const at = cloud.account === 'connected' || !cloud.read_at ? Number.NaN : Date.parse(cloud.read_at)
  return Number.isNaN(at) ? null : at
}
