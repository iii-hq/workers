// Home (canvas Ov12, Ov13): the projects on this machine as iii cloud's Projects page. A card per project with a
// row per environment (what needs the person first), Add a project in the next cell; beside them what needs the
// person, the recent deployments and the account. Every read is a GET through `iii-cloud::api`.

import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  ConfirmDialog,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  EmptyState,
  Eyebrow,
  Kbd,
  PageMain,
  SearchField,
  Skeleton,
} from '@iii-dev/console-ui'
import { ChevronDown, Cloud, Ellipsis, ExternalLink, FolderOpen, Plus } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { ConnectView } from './ConnectView'
import * as cl from './cloud'
import { useReportCounts } from './cloud'
import { query, startOfLocalDay } from './cloudData'
import { blockingCount, valuesLine, needsYou as youOf } from './findings'
import { hubOf, LOCKED_WHY, useActions, useLocked } from './hub'
import { canOpenIde, openInIde } from './ide'
import {
  agoWords,
  barParts,
  barPartsOfCloud,
  chatDidntStart,
  deletionsUrl,
  deployableCheck,
  deployState,
  doingOfGroup,
  handoffPr,
  healthNow,
  heldCall,
  liveOf,
  minutesLabel,
  needsAction,
  openProblems,
  percent,
  plainDetail,
  plainMessage,
  planHeld,
  plural,
  roleLabel,
  sha7,
  shortDate,
  type Tone,
  tilde,
  unsent,
  wantsTo,
  when,
  whoName,
} from './model'
import { openDeploy } from './openDeploy'
import {
  Dot,
  ErrorPanel,
  focusPlaceHeading,
  LinkButton,
  Mono,
  moving,
  NewTabHint,
  Notice,
  PathMono,
  ResetNotice,
  RetryButton,
  Spinner,
  StaleNotice,
  Tile,
  useLeave,
  useNow,
} from './parts'
import type { AreaProps, Route, RouteAt } from './route'
import type {
  AgentRun,
  CloudDeployment,
  Deploy,
  DeploymentList,
  EnvironmentSummary,
  Project,
  ProjectForgotten,
  ProjectSummary,
  ProjectsSummary,
  Status,
  TrafficPeriod,
  Values,
  WorkerError,
} from './types'
import { useValues } from './ValuesEditor'

/** One project on this machine: a folder and a cloud project, and how the worker takes it up again. */
export type Place = {
  key: string
  current: boolean
  path: string
  repository: string
  cp: string | null
  name: string
  teamId: string | null
  teamName: string | null
  /** The environment it was on (the selected one for the current project), and its name when known. */
  env: string | null
  envName?: string | null
  mode: 'worktree' | 'checkout'
  /** A project used here before (not the one in use): the person can take it off the list. */
  recent?: boolean
  /** The folder is gone (moved or deleted): nothing is read, the row says so and Remove stays. */
  missing?: boolean
  /** Linked to a folder of another repository: it can be read, and not worked on from here. */
  lookOnly?: boolean
}

/** Where a project that can only be read opens; null for one that `project::use` takes up. */
export const lookAt = (p: Place, envId: string | null): Route | null =>
  p.lookOnly && p.cp ? { at: 'env', env: envId ?? '', of: { project: p.cp } } : null

/** An older recent entry has only the team's name: it counts when exactly one of the person's teams has it. */
function teamByName(s: Status, name: string | null | undefined): string | null {
  const teams = s.connection.teams.filter((t) => t.name === name)
  return teams.length === 1 ? teams[0].id : null
}

/**
 * The rows, in order: the project in use, the recent ones (newest first), then the other cloud projects of
 * this folder's repository; one per folder and cloud project, however many. Last, the ones a folder is only linked
 * to (in the Console, or by its repository). An API key reaches one row.
 */
export function placesOf(s: Status): Place[] {
  const p = s.project
  const out: Place[] = []
  const add = (x: Omit<Place, 'key'>) => {
    const key = `${x.path}:${x.cp ?? ''}`
    if (!out.some((o) => o.key === key)) out.push({ ...x, key })
  }
  const mode = p?.workspace?.mode ?? 'worktree'
  if (p) {
    add({
      current: true,
      path: p.path,
      repository: p.repository,
      cp: p.cloud_project?.id ?? null,
      name: p.cloud_project?.name ?? p.repository,
      teamId: p.team?.id ?? null,
      teamName: p.team?.name ?? null,
      env: p.environment?.id ?? null,
      mode,
      // The worker says when the project in use lost its folder (it is never in `recent_projects`).
      missing: s.project_missing || undefined,
    })
  }
  if (s.connection.api_key) return out
  const used = (iso?: string) => Date.parse(iso ?? '') || 0
  for (const r of [...(s.recent_projects ?? [])].sort((a, b) => used(b.used_at) - used(a.used_at))) {
    add({
      current: false,
      path: r.path,
      repository: r.repository,
      cp: r.cloud_project_id,
      name: r.cloud_project_name || r.repository,
      teamId: r.team_id ?? teamByName(s, r.team_name),
      teamName: r.team_name ?? null,
      env: r.environment_id ?? null,
      envName: r.environment_name ?? null,
      mode: r.mode ?? 'worktree',
      recent: true,
      missing: r.missing || undefined,
    })
  }
  for (const c of p?.cloud_projects ?? []) {
    if (c.deleted || !p) continue
    add({
      current: false,
      path: p.path,
      repository: p.repository,
      cp: c.id,
      name: c.name,
      teamId: c.team?.id ?? p.team?.id ?? null,
      teamName: c.team?.name ?? p.team?.name ?? null,
      env: null,
      mode,
      // Its folder is the one in use: gone for the project in use, gone for its siblings.
      missing: s.project_missing || undefined,
    })
  }
  for (const l of s.linked_projects ?? []) {
    if (!l.path || out.some((o) => o.cp === l.cloud_project_id)) continue
    add({
      current: false,
      path: l.path,
      repository: l.repository ?? '',
      cp: l.cloud_project_id,
      name: l.cloud_project_name,
      teamId: l.team_id,
      teamName: l.team_name,
      env: null,
      mode: 'worktree',
      lookOnly: l.other_repository || undefined,
    })
  }
  return out
}

export type CloudEnv = { id: string; name: string; production: boolean; status?: string; branch?: string | null }
type Deletions = {
  deletions: { kind: string; project?: { id: string } | null; restorable: boolean; restorable_until: string | null }[]
}

/**
 * A place's environments and the first page of the deployments of the one its row shows: the project in use has
 * its environments in the status, another project's are listed by iii cloud. Start's rows and the sidebar's
 * project menu read the same way.
 */
export function usePlaceRead(host: Host, status: Status, place: Place, offline = false) {
  const key = status.connection.api_key
  const team = key ? key.team_id : place.teamId
  const envs = useCloud<{ environments: CloudEnv[] }>(
    host,
    status,
    null,
    !offline && !place.current && team && place.cp ? `/teams/${team}/projects/${place.cp}/environments` : null,
  )
  const listed = place.current
    ? status.project?.environments
    : envs.data?.environments?.filter((e) => e.status !== 'deleting')
  const env = place.current
    ? (status.project?.environment ?? null)
    : (listed?.find((e) => e.id === place.env) ?? listed?.find((e) => e.production) ?? listed?.[0] ?? null)
  const deploys = useCloud<DeploymentList>(
    host,
    status,
    null,
    !offline && team && env ? `/teams/${team}/environments/${env.id}/deployments` : null,
  )
  return { team, envs, listed, env, deploys }
}

/** One environment's state in a chip or a menu line: the dot and the word. `n`: the deployment going on. */
export function chipOf(
  list: CloudDeployment[] | null | undefined,
  nextCursor: string | null | undefined,
  held = false,
  none = 'not deployed',
): { tone: Tone; word: string; n?: number } | null {
  if (!list) return null
  const newest = list[0]
  if (newest && (newest.status === 'queued' || newest.status === 'in_progress'))
    return { tone: 'live', word: 'deploying', n: newest.number }
  if (held || newest?.status === 'needs_action') return { tone: 'warn', word: 'needs you', n: newest?.number }
  const live = liveOf(list, nextCursor)
  if (live?.label === 'Last deployment failed') return { tone: 'alert', word: 'failed', n: newest?.number }
  if (live?.label === 'Live') return { tone: 'ok', word: 'live' }
  return { tone: 'ghost', word: none }
}

/** What a row hands the list: the project's environments with the first page of each one's deployments. */
export type Snapshot = {
  place: Place
  envs: {
    id: string
    name: string
    production: boolean
    branch?: string | null
    list: CloudDeployment[] | null
    cursor?: string | null
    /** Its deployments could not be read (the message): the row says so. */
    failed?: string | null
  }[]
}

/** Reads one more environment of a row and says what it read; draws nothing. */
function EnvFeed({
  host,
  status,
  team,
  envId,
  onRead,
  retry,
  poll,
}: {
  host: Host
  status: Status
  team: string
  envId: string
  onRead: (id: string, list: DeploymentList | null, failure: string | null) => void
  retry: number
  /** Moves while its row deploys (0 otherwise): the deployments are read again. */
  poll: number
}) {
  const c = useCloud<DeploymentList>(host, status, null, `/teams/${team}/environments/${envId}/deployments`)
  const refetch = c.refetch
  // An error over an answer still held is reported too: the row says it, and keeps what it holds.
  const failure = c.error ? plainMessage(c.error) : null
  useEffect(() => onRead(envId, c.data, failure), [envId, c.data, failure, onRead])
  useEffect(() => {
    if (retry || poll) refetch()
  }, [retry, poll, refetch])
  return null
}

/** Reads the board of another of the person's teams and says what it read; draws nothing. */
function BoardFeed({
  host,
  status,
  team,
  path,
  onRead,
}: {
  host: Host
  status: Status
  team: string
  path: string
  onRead: (team: string, board: ProjectsSummary | null) => void
}) {
  const { data } = useCloud<ProjectsSummary>(host, status, null, `/teams/${team}${path}`)
  useEffect(() => onRead(team, data), [team, data, onRead])
  return null
}

/**
 * How what is live does, in iii cloud's words: a deployment that went out well can keep restarting since. Null when it
 * does well, or when nobody knows. `need`: iii cloud says it needs a person.
 */
export function troubleOf(
  e: EnvironmentSummary | undefined,
): { word: string; detail: string; tone: Tone; need: boolean } | null {
  if (!e) return null
  const needs = (kind: EnvironmentSummary['needs'][number]['kind']) => e.needs.some((n) => n.kind === kind)
  const loop = e.health?.crashlooping ?? []
  if (loop.length || needs('crash_loop')) {
    const one = loop.length < 2
    const who = loop.length > 2 ? `${loop.length} workers` : loop.join(' and ') || 'A worker'
    const word = one ? 'keeps restarting' : 'keep restarting'
    return { word, detail: `${who} ${word}`, tone: 'alert', need: true }
  }
  if (needs('start_failed'))
    return { word: "didn't start", detail: e.start_failure?.message ?? "It didn't start", tone: 'alert', need: true }
  if (e.status === 'stopped') {
    const need = needs('included_use_spent')
    return { word: 'stopped', detail: e.stopped_for?.message ?? 'Stopped', tone: need ? 'warn' : 'ghost', need }
  }
  if (!e.current) return null
  if (healthNow(e.health, e.current.finished_at)?.status === 'down')
    return { word: 'down', detail: "It isn't answering", tone: 'alert', need: false }
  if (e.health?.status === 'degraded')
    return { word: 'degraded', detail: 'Part of it is not well', tone: 'warn', need: false }
  return null
}

type NeedKind = 'down' | 'failed' | 'held' | 'agent' | 'check' | 'first'
/** What a row says when it has several: the worst first (what is live, failed, held, the agent, the check, the first deploy). */
const ORDER: Record<NeedKind, number> = { down: 0, failed: 1, held: 2, agent: 3, check: 4, first: 5 }

/** Something only the person can do in one environment: what its row says, and the one action. */
type Need = {
  place: string
  env: string
  envName?: string | null
  kind: NeedKind
  tone: 'warn' | 'alert'
  word: string
  /** What its environment's chip says of it, when `kind` alone doesn't. */
  chip?: string
  detail: string
  /** How old it is: "since 14:20", "asked 12 min ago". */
  age: string | null
  /** When it began (ISO), to put the oldest first. */
  at: string | null
  /** Where the press goes, in words, for the row's name. */
  goes: string
  n?: number
  label: string
  off: boolean
  onClick: () => void
}
const needText = (n: Need) => (n.age ? `${n.detail} · ${n.age}` : n.detail)

/** One environment's row: its state, what it serves, its newest deployment, and what waits on the person there. */
export type EnvLine = {
  id: string
  name: string
  tone: Tone
  /** '' while its deployments are read. */
  word: string
  detail: string | null
  /** What is live is not well: "down", "degraded". */
  trouble: string | null
  /** The worst thing that waits on the person here; the state above stays. */
  need: Need | null
  /** What is said when nothing waits: the agent at work, or a chat this machine can't show. */
  note: string | null
  serving: CloudDeployment | null
  last: CloudDeployment | null
  /** The deployment going on: the worker's own when it follows one (fresher between reads), else iii cloud's newest. */
  going: { cloud: CloudDeployment | null; local: Deploy | null } | null
  /** The order of the rows: needs the person 0, deploying 1, the rest 2. */
  rank: number
}

function envLine(
  s: Status,
  place: Place,
  e: Snapshot['envs'][number],
  needs: Need[],
  local: Deploy | null,
  note: string | null,
  trouble: ReturnType<typeof troubleOf>,
): EnvLine {
  const list = e.list
  const need =
    needs.filter((n) => n.place === place.key && n.env === e.id).sort((a, b) => ORDER[a.kind] - ORDER[b.kind])[0] ??
    null
  const newest = list?.[0] ?? null
  const cloudGoing = newest && (newest.status === 'queued' || newest.status === 'in_progress') ? newest : null
  const going = local ? { cloud: null, local } : cloudGoing ? { cloud: cloudGoing, local: null } : null
  const serving = list?.find((d) => d.current) ?? null
  const rank = need ? 0 : going ? 1 : 2
  const base = { id: e.id, name: e.name, trouble: null, need, note, serving, last: newest, going, rank }
  // The state leads, whatever waits: Live #n, Deploying #n, Failed #n, Held #n, Not deployed yet.
  // The worker knows a deployment is held before iii cloud's list says so: the hold is the state.
  if (need?.kind === 'held' && !local)
    return { ...base, tone: 'warn', word: `Held #${need.n ?? chipOf(list, e.cursor)?.n}`, detail: null }
  if (going) return { ...base, tone: 'live', word: `Deploying #${local?.number ?? cloudGoing?.number}`, detail: null }
  if (e.failed && !list) return { ...base, tone: 'ghost', word: "Couldn't be read", detail: null }
  const chip = chipOf(list, e.cursor)
  if (chip?.word === 'needs you') return { ...base, tone: 'warn', word: `Held #${chip.n}`, detail: null }
  if (!chip) return { ...base, tone: 'ghost', word: '', detail: null }
  const p = s.project
  const here = place.current && e.id === p?.environment?.id
  if (chip.word === 'failed') {
    const serves = list?.find((d) => d.current)
    return {
      ...base,
      tone: 'alert',
      word: `Failed #${chip.n}`,
      detail: serves ? `It still serves #${serves.number}.` : 'Nothing serves it yet.',
    }
  }
  if (chip.word === 'live') {
    const n = here ? (p?.checkout.not_served?.length ?? 0) : 0
    const detail = n ? `${plural(n, 'commit')} in your folder ${n === 1 ? "isn't" : "aren't"} on it` : null
    const word = serving ? `Live #${serving.number}` : 'Live'
    if (trouble) return { ...base, tone: trouble.tone, word, detail: `${trouble.detail}.`, trouble: trouble.word }
    return { ...base, tone: 'ok', word, detail }
  }
  const pr = here && s.pr?.state === 'OPEN' ? s.pr : null
  const branch = place.current ? p?.environments.find((x) => x.id === e.id)?.branch : e.branch
  const detail = pr
    ? `waiting for PR #${pr.number}`
    : e.production && branch
      ? `deploys when a pull request into ${branch} is merged`
      : null
  return { ...base, tone: 'ghost', word: 'Not deployed yet', detail }
}

const toneOf = (t: Tone): cl.CloudTone =>
  t === 'ok' ? 'ok' : t === 'warn' ? 'warn' : t === 'alert' ? 'alert' : t === 'live' ? 'info' : 'idle'

/** A need in a few words: what the environment's chip and the agent column say. */
function shortNeed(n: Need): { chip: string; agent: string } {
  const d = n.detail
  if (n.chip) return { chip: n.chip, agent: '' }
  if (n.kind === 'failed') return { chip: `#${n.n} failed`, agent: '' }
  if (n.kind === 'held') return { chip: `#${n.n} waits for you`, agent: '' }
  if (n.kind === 'check') return { chip: 'The check needs you', agent: '' }
  if (n.kind === 'first') return { chip: 'Not deployed yet', agent: '' }
  if (/^Your agent asks/.test(d)) return { chip: 'Your agent asks you', agent: 'Asks you' }
  if (/is done/.test(d)) return { chip: 'Your agent is done', agent: 'Done' }
  if (/finished/.test(d)) return { chip: 'Your agent finished', agent: 'Finished' }
  if (/stopped making/.test(d)) return { chip: 'Your agent stalled', agent: 'Stalled' }
  if (/hasn't started/.test(d)) return { chip: "Your agent hasn't started", agent: 'Not started' }
  return { chip: "Can't reach your agent", agent: "Can't reach" }
}

/** A chart's buckets in at most 24 bars. */
function thin(xs: number[], n = 24): number[] {
  if (xs.length <= n) return xs
  const k = Math.ceil(xs.length / n)
  const out: number[] = []
  for (let i = 0; i < xs.length; i += k) out.push(xs.slice(i, i + k).reduce((a, b) => a + b, 0))
  return out
}
/** The bars (as `thin` makes them) that had a 5xx. */
function alertAt(s: { requests: number[]; errors: number[] }): number[] {
  const k = Math.ceil(s.requests.length / 24) || 1
  const out: number[] = []
  for (let i = 0; i < s.errors.length; i += k) if (s.errors.slice(i, i + k).some((e) => e > 0)) out.push(i / k)
  return out
}
/** A share as the cloud writes it: 0%, 0.23%, 4.1%. */
const pct = (n: number, of: number) => percent((n / of) * 100)
/** 1,840 -> "1,840"; 463,300 -> "463.3k". */
export function compact(n: number): string {
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)}M`
  if (n >= 1e4) return `${(n / 1e3).toFixed(1)}k`
  return n.toLocaleString('en-US')
}
/** The repository only when the name doesn't already say it. */
const showRepo = (place: Place, name: string) => place.repository !== name && place.repository.split('/').pop() !== name

type RowProps = {
  host: Host
  status: Status
  place: Place
  /** Not signed in: no reads, no live state, and nothing to open that is not in use. */
  offline: boolean
  locked: boolean
  switching: string | null
  go: (r: Route) => void
  open: (
    key: string,
    name: string,
    payload: Record<string, unknown>,
    envName?: string | null,
    then?: Route,
    opened?: () => void,
  ) => void
  /** The row's read failed (the message; `held`: rows still show an earlier answer) or works again (null). */
  report: (key: string, failure: Failure | null) => void
  /** The row is still reading its project (true) or is done, with rows or with a message (false). */
  wait: (key: string, reading: boolean) => void
  /** Moves when the person presses "Try again" on the list: everything is read again. */
  retry: number
  /** Moves every 20 s while a row deploys: only a row that deploys reads its deployments again. */
  poll: number
  /** The project's environments and their deployments, for the list to order, count and draw (null: gone). */
  feed: (key: string, snapshot: Snapshot | null) => void
  /** Its environments' rows, made by the list from what `feed` gave; null until then. */
  lines: EnvLine[] | null
  /** The time the rows are drawn as of (the last read). */
  now: number
  /** The clock that ticks: how long a deployment has been going. */
  ticking: number
  /** Switch account, asked by the list's one guard (the dialog lives there). */
  switchAccount: () => void
  /** The person's role in the project's team, when known. */
  role: string | null
  /** Several teams on this account: the card names its own. */
  manyTeams: boolean
  /** A phone: the team is in the project's cell. */
  narrow: boolean
  /** iii cloud's summary of this project (traffic); null when the team's summary has no such project. */
  summary: ProjectSummary | null
  /** The summary was read: the traffic columns are drawn. */
  traffic: boolean
  /** The numbers are still being read: their cells are drawn, empty. */
  numbersPending?: boolean
  /** Your agent's state for this project, in a word. */
  agent: AgentCell | null
  /** The filter leaves it out: it stays mounted, for what it reads feeds Needs you. */
  hidden: boolean
}

/** What the agent column says, and the peek's sentence. */
type AgentCell = { tone: 'warn' | 'info'; word: string; detail: string }

/** A project whose read failed: `held` when its rows still show an earlier answer. */
type Failure = { message: string; held: boolean; name: string }

/** One project: its name, folder and team, then a row per environment (or one line saying why there are none). */
/** Under this share of requests answered in 300 ms the meter turns amber. */
const SLOW_BELOW = 90
const count = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

/** What Remove deletes, and the work it loses, in the person's words. */
export function forgetText(a: ProjectForgotten, folder: string, missing = false): string {
  const lost = a.unsaved.map((u) => {
    const what = [
      u.files ? count(u.files, 'changed file') : '',
      u.commits ? `${count(u.commits, 'commit')} not on GitHub` : '',
    ]
      .filter(Boolean)
      .join(' and ')
    return `${tilde(u.place)} has ${what}`
  })
  return [
    `${missing ? `Its folder ${tilde(folder)} is already gone.` : `Your folder ${tilde(folder)} stays,`} ${missing ? 'Everything in iii cloud stays.' : 'and so does everything in iii cloud.'} What this machine keeps for it is deleted: iii cloud's copies of your code, their branches, your choices and its checks. The iii-cloud/ branches it pushed stay on GitHub.`,
    a.agent_working ? 'Your agent working on it stops.' : '',
    lost.length ? `Saved nowhere else, and lost for good: ${lost.join('; ')}.` : '',
    'To delete it in iii cloud too, open its Settings in iii cloud.',
  ]
    .filter(Boolean)
    .join(' ')
}

function PlaceRow({
  host,
  status,
  place,
  offline,
  locked,
  switching,
  go,
  open,
  report,
  retry,
  poll,
  feed,
  wait,
  lines,
  now,
  ticking,
  switchAccount,
  role,
  manyTeams,
  narrow,
  summary,
  traffic,
  numbersPending,
  agent,
  hidden,
}: RowProps) {
  const key = status.connection.api_key
  const p = status.project
  const rid = useId()
  // The project's team isn't one this account is in: iii cloud would answer 404, which is not "deleted". Nothing is read.
  const teams = status.connection.teams
  // The teams were read at sign-in and may be old (a person can be added later): the project is always read, and the
  // list of teams only words a 404.
  const outside = !key && teams.length > 0 && !!place.teamId && !teams.some((t) => t.id === place.teamId)
  // A folder that is gone still has its project in iii cloud: what it holds or failed there is read, and said.
  const quiet = offline
  const { team, envs, listed, env, deploys } = usePlaceRead(host, status, place, quiet)
  // The project in use is not listed (its environments are in the status): its deployments' 404 says it.
  const notInTeam = outside && !quiet && (place.current ? deploys.error : envs.error)?.status === 404
  const gone =
    !place.missing &&
    ((!place.current && !outside && envs.error?.status === 404) ||
      (place.current && !!status.problems?.some((x) => x.code === 'PROJECT_DELETED')))
  const deletions = useCloud<Deletions>(host, status, null, gone && team ? `/teams/${team}/deletions` : null)
  const list = deploys.data?.deployments
  // A read that failed over an answer we still hold keeps the answer, and the list says it ("Showing what was read at").
  // Not being in the team is the card's own sentence, not a failed read.
  // A folder that is gone whose project is gone too (404) has nothing to read: not a failed read either.
  const envError =
    envs.error && !gone && !notInTeam && !(place.missing && envs.error.status === 404) ? envs.error : null
  const deployError = notInTeam ? null : deploys.error
  const readError = deploys.data ? null : (envError ?? deployError ?? null)
  const name = key ? place.repository : place.name
  const rowKey = place.key
  const refetchEnvs = envs.refetch
  const refetchDeploys = deploys.refetch
  // The project's other environments (an API key reaches one): each is read once, for its row.
  const [more, setMore] = useState<Record<string, { list: DeploymentList | null; failed: string | null }>>({})
  const onMore = useCallback(
    (id: string, l: DeploymentList | null, failed: string | null) =>
      setMore((m) => (m[id]?.list === l && m[id]?.failed === failed ? m : { ...m, [id]: { list: l, failed } })),
    [],
  )
  const others = key || quiet || gone || notInTeam || !team ? [] : (listed ?? []).filter((e) => e.id !== env?.id)
  const shown = (listed ?? []).filter((e) => !key || e.id === env?.id)
  const moreBad = others.find((e) => more[e.id]?.failed)
  const failure = readError
    ? { message: plainMessage(readError), held: false }
    : envError || deployError
      ? { message: plainMessage((envError ?? deployError) as NonNullable<typeof envError>), held: true }
      : moreBad
        ? { message: more[moreBad.id].failed as string, held: !!more[moreBad.id].list }
        : null
  const failedMessage = failure?.message ?? null
  const failedHeld = failure?.held ?? false
  useEffect(() => {
    report(rowKey, failedMessage === null ? null : { message: failedMessage, held: failedHeld, name })
    return () => report(rowKey, null)
  }, [report, rowKey, failedMessage, failedHeld, name])
  // When the rows still shown were last read: said on them while a later read fails.
  const [readAt, setReadAt] = useState<string | null>(null)
  useEffect(() => {
    if (deploys.data) setReadAt(new Date().toISOString())
  }, [deploys.data])
  const asOf = failedHeld && readAt ? ` · as of ${clock(readAt)}` : ''
  const snapshot = useMemo<Snapshot | null>(
    () =>
      gone || quiet || !team || !listed
        ? null
        : {
            place,
            envs: shown.map((e) => ({
              id: e.id,
              name: e.name,
              production: e.production,
              branch: 'branch' in e ? e.branch : null,
              list: e.id === env?.id ? (list ?? null) : (more[e.id]?.list?.deployments ?? null),
              cursor: e.id === env?.id ? deploys.data?.next_cursor : more[e.id]?.list?.next_cursor,
              failed: e.id === env?.id ? null : (more[e.id]?.failed ?? null),
            })),
          },
    // `place`, `listed` and `shown` are rebuilt each render (a loop through `feed`): what they hold is listed here.
    [place.key, gone, quiet, team, place.current ? p?.environments : envs.data, env?.id, list, more],
  )
  useEffect(() => {
    feed(rowKey, snapshot)
    return () => feed(rowKey, null)
  }, [feed, rowKey, snapshot])
  // Still reading: the project's own, and each of the other environments until it answered or failed.
  const pending = others.some((e) => !more[e.id] || (!more[e.id].list && !more[e.id].failed))
  // The row's own deployments too: ranked before they are read, a row would be calm for a moment.
  const ownPending = !!env && !deploys.data && !deployError
  const waiting =
    (!snapshot && !gone && !quiet && !notInTeam && !!team && !envs.error && !readError) ||
    (!!snapshot && (pending || ownPending))
  useEffect(() => {
    wait(rowKey, waiting)
    return () => wait(rowKey, false)
  }, [wait, rowKey, waiting])
  // Only a press of "Try again" reads everything again; a deploying row reads its deployments every 20 s.
  useEffect(() => {
    if (!retry) return
    refetchEnvs()
    refetchDeploys()
  }, [retry, refetchEnvs, refetchDeploys])
  const polled = lines?.some((l) => l.going) ? poll : 0
  useEffect(() => {
    if (polled) refetchDeploys()
  }, [polled, refetchDeploys])

  const mine = switching === place.key
  // Only what is in iii cloud stays: the worker first says what goes (nothing is deleted), the person confirms.
  const removing = useActions(host)
  const [asked, setAsked] = useState<ProjectForgotten | null>(null)
  const [peek, setPeek] = useState(false)
  const target = { path: place.path, cloud_project_id: place.cp }
  // iii cloud's own page for the team: where the project's Settings are, for the part Remove leaves.
  const consoleHome = deletionsUrl(status, status.connection.teams.find((t) => t.id === team)?.slug)?.replace(
    /\/deletions$/,
    '',
  )
  // The project in use too, once it has a workspace (then it is on this machine): it may be the only one.
  const canRemove = (place.recent || (place.current && !!p?.workspace)) && !!place.cp
  const removeDialog = canRemove ? (
    <ConfirmDialog
      open={!!asked}
      onOpenChange={(open) => {
        if (!open) setAsked(null)
      }}
      title={`Remove ${name} from this machine?`}
      description={
        asked ? (
          <>
            {forgetText(asked, place.path, !!place.missing)}
            {/* The person would see it stay, and think Remove did nothing. */}
            {status.linked_projects?.some((l) => l.path && l.cloud_project_id === place.cp)
              ? " It stays in this list while it's linked to a folder of this machine: unlink it in the Console."
              : ''}
            {consoleHome ? (
              <>
                {' '}
                <a className="iii-cloud-link" href={consoleHome} target="_blank" rel="noreferrer">
                  Open iii cloud
                  <NewTabHint />
                </a>
              </>
            ) : null}
          </>
        ) : (
          ''
        )
      }
      confirmLabel="Remove"
      busyLabel="Removing…"
      tone="danger"
      onConfirm={async () => {
        await removing.call('forget', 'iii-cloud::project::forget', { ...target, confirm: true })
        setAsked(null)
      }}
    />
  ) : null
  // Only an Owner or Admin can add an environment: say why it can't be done, rather than offer a button that fails.
  const cannotAdd = !!role && !/^(owner|admin)$/i.test(role)
  const listedEnv = listed?.some((e) => e.id === place.env) ? place.env : null
  // The project in use opens where it is; another is taken up with project::use, on the environment asked for.
  const openAt = (envId: string | null, envName?: string | null, then?: Route) => {
    const look = lookAt(place, envId)
    if (look) return go(look)
    if (place.current) return go(p?.workspace ? (then ?? { at: 'env', env: envId ?? '' }) : { at: 'setup' })
    open(place.key, name, openPayload(place, envId), envName ?? place.envName, then)
  }
  const cloud = deletionsUrl(status, status.connection.teams.find((t) => t.id === team)?.slug)
  // Until iii cloud lists the project's environments, Open can't tell which one to ask for.
  const reading = !place.current && envs.loading && !envs.data && !envs.error
  const off = !!switching || (!place.current && (offline || locked || reading))
  const lockedWhy = !switching && !place.current && locked
  const openButton = (
    <Button
      size="sm"
      variant="secondary"
      aria-label={`Open ${name} in ${tilde(place.path)}`}
      aria-busy={reading || mine || undefined}
      aria-describedby={lockedWhy ? `${rid}-why` : undefined}
      title={lockedWhy ? LOCKED_WHY : undefined}
      // While its own call runs it stays focusable (`aria-disabled`); for any other reason it is plainly disabled.
      disabled={off && !switching}
      aria-disabled={(off && !!switching) || undefined}
      onClick={() => {
        if (!off) openAt(listedEnv)
      }}
    >
      {mine || reading ? <Spinner /> : null}
      Open
    </Button>
  )
  // The project's one line when it has no environments to show: deleted, signed out, unknown or still read.
  let word: ReactNode = null
  let detail: ReactNode = null
  let action: ReactNode = null
  let msg = true
  if (place.missing) {
    detail = `Folder not found at ${tilde(place.path)}: moved or deleted`
  } else if (notInTeam) {
    const team = place.teamName ?? 'that team'
    detail = `Not in team ${team} with this account. Ask an Owner of ${team} to add you, or switch account.`
    action = (
      <Button size="sm" variant="secondary" disabled={!!removing.busy} onClick={switchAccount}>
        Switch account
      </Button>
    )
  } else if (gone) {
    const rec = deletions.data?.deletions.find((d) => d.kind === 'project' && d.project?.id === place.cp)
    word = <cl.StateWord tone="idle">Deleted</cl.StateWord>
    detail =
      rec?.restorable && rec.restorable_until
        ? `restorable until ${shortDate(rec.restorable_until)}`
        : 'deleted in iii cloud'
    action = cloud ? <LinkButton href={cloud}>Open in iii cloud</LinkButton> : null
  } else if (offline) {
    detail = "Sign in to see what's live"
    action = openButton
  }
  // Only the folder and the names are known: say what exists, and how to see the rest.
  else if (!team) {
    detail = "Open it to see what's live"
    action = openButton
  } else if (readError) {
    detail = "What is live isn't known yet"
    action = openButton
  } else if (listed && !listed.length && cannotAdd)
    detail = `No environment yet. Adding one takes an Owner or Admin of the team; you are ${roleLabel(role)}.`
  else if (listed && !listed.length) {
    detail = 'No environment yet'
    action = (
      <Button
        size="sm"
        variant="secondary"
        aria-label={`Add an environment to ${name}`}
        disabled={off}
        onClick={() =>
          go(
            place.current
              ? { at: 'setup', open: 'env' }
              : { at: 'setup', adding: true, open: 'env', path: place.path, ...(place.cp ? { cp: place.cp } : {}) },
          )
        }
      >
        Add one
      </Button>
    )
  } else if (!lines) {
    word = <Skeleton className="iii-cloud-skeleton-row" />
    action = openButton
  } else msg = false

  // One chip per environment, as iii cloud's Projects table: the name and number, then the state in a few words.
  const chips = msg
    ? null
    : (lines ?? []).map((l) => {
        const need = l.need
        let line: ReactNode = ''
        if (need) line = shortNeed(need).chip
        else if (l.going) line = 'deploying'
        else if (l.trouble) line = l.trouble
        else if (l.note) line = 'agent working'
        else if (l.serving && l.word.startsWith('Live')) line = `ready · ${when(l.serving.created_at)}`
        else if (l.word.startsWith('Failed')) line = 'failed'
        else if (l.word.startsWith('Held')) line = 'held'
        else line = (l.word || 'reading').toLowerCase()
        const number = need?.n ?? /#(\d+)/.exec(l.word)?.[1]
        const dis = need ? need.off : !!switching || (!place.current && locked)
        // The whole of it, for the chip's tooltip: what waits, what is going on, what serves it.
        let more = ''
        if (need) more = needText(need)
        else if (l.going) {
          const since = Date.parse((l.going.cloud ?? l.going.local)?.created_at ?? '')
          const parts = l.going.cloud ? barPartsOfCloud(l.going.cloud, {}, now) : barParts(l.going.local!, {}, now)
          const doing = doingOfGroup(parts.find((x) => x.state === 'run')?.key ?? '')
          more = [doing?.toLowerCase(), `${minutesLabel(ticking - since)} so far`].filter(Boolean).join(' · ')
        } else if (l.trouble) more = l.detail ?? ''
        else if (l.note) more = l.note
        else if (l.serving && l.word.startsWith('Live'))
          more = `${sha7(l.serving.commit?.sha)} · ${when(l.serving.created_at)}`
        else more = l.detail ?? ''
        const chip = (
          <cl.EnvChip
            name={l.name}
            number={number}
            line={line}
            tone={need ? toneOf(need.tone) : toneOf(l.tone)}
            onClick={need ? need.onClick : () => openAt(l.id, l.name)}
            disabled={dis}
          />
        )
        return (
          <span key={l.id} className="iii-cloud-prow-chip" title={dis && lockedWhy ? LOCKED_WHY : more || undefined}>
            {chip}
          </span>
        )
      })

  const last = (lines ?? [])
    .map((l) => l.last)
    .filter((d): d is CloudDeployment => !!d)
    .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at))[0]
  const lastTone: cl.CloudTone = !last
    ? 'idle'
    : last.status === 'failed'
      ? 'alert'
      : last.status === 'needs_action'
        ? 'warn'
        : last.status === 'queued' || last.status === 'in_progress'
          ? 'info'
          : 'idle'
  const lastWord = !last
    ? ''
    : last.status === 'failed'
      ? ' failed'
      : last.status === 'needs_action'
        ? ' waits'
        : last.status === 'queued' || last.status === 'in_progress'
          ? ' deploying'
          : ''
  const series = summary?.traffic
  const total = series ? series.requests.reduce((a, b) => a + b, 0) : 0
  const errors = series ? series.errors.reduce((a, b) => a + b, 0) : 0
  const fast = series?.timed ? Math.round((series.under_300ms / series.timed) * 100) : null
  const first = (lines ?? [])[0]
  // The environment the buttons of the peek go to: the one that needs the person, else the first.
  const goal = first?.id ?? listedEnv ?? env?.id ?? null
  const goTo = (route: (id: string) => Route) => () => {
    if (!off && goal) openAt(goal, first?.name, route(goal))
  }
  const ide = !place.missing && canOpenIde(host)
  const folderMenu = ide ? (
    <DropdownMenuItem onSelect={() => openInIde(host, { type: 'source-control', cwd: place.path })}>
      Open folder in IDE
    </DropdownMenuItem>
  ) : null

  const readers = others.map((e) => (
    <EnvFeed
      key={e.id}
      host={host}
      status={status}
      team={team ?? ''}
      envId={e.id}
      onRead={onMore}
      retry={retry}
      poll={polled}
    />
  ))
  const foot = [manyTeams && place.teamName ? `team ${place.teamName}` : null, roleLabel(role)]
    .filter(Boolean)
    .join(' · ')
  const branch = place.current ? p?.checkout.branch : null
  const notServed = place.current ? (p?.checkout.not_served?.length ?? 0) : 0
  const changed = place.current ? (p?.checkout.changed_files.length ?? 0) : 0
  const folderFacts = [
    branch,
    place.current ? (changed ? `${plural(changed, 'file')} uncommitted` : 'nothing uncommitted') : null,
    notServed ? `${plural(notServed, 'commit')} not on ${p?.environment?.name ?? 'it'}` : null,
  ].filter(Boolean)
  // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
  return (
    <div
      role="rowgroup"
      aria-label={name}
      className="iii-cloud-prow"
      data-held={failedHeld || undefined}
      data-open={peek || undefined}
      hidden={hidden || undefined}
    >
      {readers}
      {lockedWhy ? (
        <span id={`${rid}-why`} hidden>
          {LOCKED_WHY}
        </span>
      ) : null}
      <div role="row" className="iii-cloud-prow-main" data-tone={lines?.[0]?.need?.tone}>
        <span role="cell" className="iii-cloud-prow-id">
          <Tile size="lg" mark={markOf(name)} />
          <span className="iii-cloud-home-id">
            <span role="rowheader" className="iii-cloud-home-name" title={name}>
              {name}
            </span>
            <PathMono path={tilde(place.path)} />
            {narrow && manyTeams && place.teamName ? (
              <span className="iii-cloud-home-team">{`team ${place.teamName}${role ? ` · ${roleLabel(role)}` : ''}`}</span>
            ) : null}
          </span>
        </span>
        <span role="cell" className="iii-cloud-prow-envs">
          {msg ? (
            <span className="iii-cloud-prow-msg">
              {word}
              {detail ? <span className="iii-cloud-desc">{detail}</span> : null}
              {action}
            </span>
          ) : (
            chips
          )}
          {asOf ? <span className="iii-cloud-desc">{asOf.slice(3)}</span> : null}
        </span>
        {traffic ? (
          <>
            <span role="cell" className="iii-cloud-prow-req">
              {series && total ? (
                <>
                  <cl.Bars values={thin(series.requests)} alert={alertAt(series)} label="Requests" />
                  <span className="iii-cloud-prow-sub">{`${compact(total)} requests`}</span>
                </>
              ) : numbersPending ? (
                <Skeleton className="iii-cloud-skeleton-cell" />
              ) : (
                <span className="iii-cloud-prow-sub">{summary ? 'never live' : ''}</span>
              )}
            </span>
            <span role="cell" className="iii-cloud-prow-5xx">
              {series && total ? (
                <>
                  <span className="iii-cloud-prow-num">{pct(errors, total)}</span>
                  <span className="iii-cloud-prow-sub">{`${compact(errors)} 5xx`}</span>
                </>
              ) : numbersPending ? (
                <Skeleton className="iii-cloud-skeleton-cell" />
              ) : (
                <span className="iii-cloud-prow-sub">{summary ? '–' : ''}</span>
              )}
            </span>
            <span role="cell" className="iii-cloud-prow-fast">
              {fast !== null && total ? (
                <>
                  <span className="iii-cloud-prow-num">{`${fast}%`}</span>
                  <span className="iii-cloud-prow-track" aria-hidden>
                    <span style={{ width: `${fast}%` }} data-tone={fast < SLOW_BELOW ? 'warn' : undefined} />
                  </span>
                </>
              ) : numbersPending ? (
                <Skeleton className="iii-cloud-skeleton-cell" />
              ) : (
                <span className="iii-cloud-prow-sub">{summary ? '–' : ''}</span>
              )}
            </span>
          </>
        ) : null}
        <span role="cell" className="iii-cloud-prow-agent">
          {agent ? (
            <span data-tone={agent.tone}>
              <Dot tone={agent.tone === 'warn' ? 'warn' : 'live'} />
              {agent.word}
            </span>
          ) : (
            <span className="iii-cloud-prow-sub">–</span>
          )}
        </span>
        <span role="cell" className="iii-cloud-prow-last">
          {last ? (
            <>
              <span className="iii-cloud-prow-lastline" data-tone={lastTone}>
                {`#${last.number}${lastWord} · ${when(last.created_at)}`}
              </span>
              <span className="iii-cloud-prow-sub" title={last.commit?.message?.split('\n')[0] || undefined}>
                <Mono>{sha7(last.commit?.sha)}</Mono>
                {last.commit?.message ? ` · ${last.commit.message.split('\n')[0]}` : ''}
              </span>
            </>
          ) : (
            <span className="iii-cloud-prow-sub">–</span>
          )}
        </span>
        <span role="cell" className="iii-cloud-prow-acts">
          <DropdownMenu defaultOpen={false}>
            <DropdownMenuTrigger className="iii-cloud-prow-btn" aria-label={`More for ${name}`}>
              <Ellipsis aria-hidden />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" aria-label={`${name} actions`}>
              {folderMenu}
              {canRemove ? (
                <DropdownMenuItem
                  disabled={!!switching || !!removing.busy}
                  aria-label={`Remove ${name} in ${tilde(place.path)} from this machine`}
                  onSelect={async () => {
                    const a = await removing.call<ProjectForgotten>('forget', 'iii-cloud::project::forget', target)
                    if (a) setAsked(a)
                  }}
                >
                  Remove from this machine
                </DropdownMenuItem>
              ) : null}
              {!folderMenu && !canRemove ? <DropdownMenuItem disabled>Nothing to do here</DropdownMenuItem> : null}
            </DropdownMenuContent>
          </DropdownMenu>
          <button
            type="button"
            className="iii-cloud-prow-btn"
            aria-expanded={peek}
            aria-label={`${peek ? 'Hide' : 'Show'} ${name}`}
            onClick={() => setPeek(!peek)}
          >
            <ChevronDown aria-hidden />
          </button>
        </span>
      </div>
      {removing.error ? (
        <span role="alert" className="iii-cloud-desc iii-cloud-prow-err">
          {plainMessage(removing.error)}
        </span>
      ) : null}
      {peek ? (
        <div role="row" className="iii-cloud-prow-peek">
          <cl.PeekColumns>
            <cl.PeekColumn label="Environments">
              {msg ? (
                <span>{detail ?? word}</span>
              ) : (
                (lines ?? []).map((l) => (
                  <span key={l.id} className="iii-cloud-peekline">
                    <cl.Dot tone={toneOf(l.need ? l.need.tone : l.tone)} />
                    <Mono>{l.name}</Mono>
                    <span className="iii-cloud-desc">
                      {[l.need ? needText(l.need) : l.word || 'reading', l.need ? null : l.detail]
                        .filter(Boolean)
                        .join(' · ')}
                    </span>
                  </span>
                ))
              )}
            </cl.PeekColumn>
            <cl.PeekColumn label="Folder">
              <Mono>{tilde(place.path)}</Mono>
              {folderFacts.length ? <span className="iii-cloud-desc">{folderFacts.join(' · ')}</span> : null}
              {showRepo(place, name) ? <span className="iii-cloud-desc">{place.repository}</span> : null}
              {foot ? <span className="iii-cloud-desc">{foot}</span> : null}
            </cl.PeekColumn>
            <cl.PeekColumn label="Your agent">
              <span>{agent ? agent.detail : `Not working on ${name}.`}</span>
              <span className="iii-cloud-desc">It works in a copy, never in your folder.</span>
            </cl.PeekColumn>
          </cl.PeekColumns>
          <cl.PeekActions>
            <Button
              size="sm"
              variant="secondary"
              disabled={msg || off}
              onClick={goTo((id) => ({ at: 'env', env: id }))}
            >
              Overview
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={msg || off}
              onClick={goTo((id) => ({ at: 'deploy', env: id }))}
            >
              Check
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={msg || off}
              onClick={goTo((id) => ({ at: 'deployments', env: id }))}
            >
              Deployments
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={msg || off}
              onClick={goTo((id) => ({ at: 'logs', env: id }))}
            >
              Logs
            </Button>
            {ide ? (
              <Button
                size="sm"
                variant="secondary"
                onClick={() => openInIde(host, { type: 'source-control', cwd: place.path })}
              >
                <FolderOpen aria-hidden />
                Open folder
              </Button>
            ) : null}
            {canRemove ? (
              <Button
                size="sm"
                variant="secondary"
                disabled={!!switching || !!removing.busy}
                aria-label={`Remove ${name} in ${tilde(place.path)} from this machine`}
                onClick={async () => {
                  const a = await removing.call<ProjectForgotten>('forget', 'iii-cloud::project::forget', target)
                  if (a) setAsked(a)
                }}
              >
                Remove from this machine
              </Button>
            ) : null}
          </cl.PeekActions>
        </div>
      ) : null}
      {removeDialog}
    </div>
  )
  // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
}

/** Who is signed in, and on which teams with which role: the path bar's words. */
function whoIs(s: Status): string {
  const c = s.connection
  const who = whoName(c, 'you')
  const teams = c.teams.map((t) => (t.role ? `${t.name} · ${roleLabel(t.role)}` : t.name)).join(', ')
  return `${who}${c.teams.length ? ` · ${c.teams.length === 1 ? 'team' : 'teams'} ${teams}` : ''}`
}

/** The account's actions, with their one leave guard (render `dialog` once): sign out, switch, a browser sign-in. */
function useAccount(host: Host, status: Status) {
  const { busy, error, call } = useActions(host)
  const { leave, dialog } = useLeave(host, status)
  const disconnect = () => call('signout', 'iii-cloud::disconnect', {})
  const browser = () => call('connect', 'iii-cloud::connect', { method: 'browser' })
  return {
    busy,
    error,
    dialog,
    connect: () => void browser(),
    // Both ask, at every width: the guard says what really happens (`useLeave`).
    signOut: () => leave('Sign out', () => void disconnect(), true),
    switchAccount: () =>
      leave(
        'Switch account',
        () =>
          void (async () => {
            if ((await disconnect()) !== null) await browser()
          })(),
        'switch',
      ),
    // An API key's way to a browser sign-in: its own question (cancelling the sign-in forgets the key).
    browserFromKey: () => leave('Sign in with your browser', () => void browser(), 'browser'),
  }
}
type Acct = ReturnType<typeof useAccount>

/** What is not in order with the account: a sign-in under way, signed out, expired, or an API key (one environment only). */
function Account({ host, status, acct, projects }: { host: Host; status: Status; acct: Acct; projects: number }) {
  const { busy } = acct
  const c = status.connection
  // A browser sign-in refused earlier is not news once an API key (or anything) has connected.
  const error = c.status === 'connected' && acct.error?.code === 'BROWSER_SIGN_IN_UNAVAILABLE' ? null : acct.error
  const signIn = (label: string, variant: 'primary' | 'secondary') => (
    <Button
      size="sm"
      variant={variant}
      aria-disabled={busy === 'connect' || undefined}
      onClick={() => {
        if (busy !== 'connect') acct.connect()
      }}
    >
      {label}
    </Button>
  )
  const leaveButton = (
    <Button size="sm" variant="secondary" disabled={!!busy} onClick={acct.signOut}>
      Sign out
    </Button>
  )
  if (c.status === 'waiting') return <ConnectView host={host} connection={c} />
  // This iii cloud has no browser sign-in yet: the sign-in screen has the way that works (the API key), not a notice.
  const blocked = [c.error, error].find((e) => e?.code === 'BROWSER_SIGN_IN_UNAVAILABLE')
  if (c.status !== 'connected' && blocked) return <ConnectView host={host} connection={{ ...c, error: blocked }} />
  if (c.status !== 'connected') {
    const expired = c.status === 'expired'
    return (
      <>
        <Notice
          variant="warn"
          headline={expired ? 'Your sign-in to iii cloud expired' : 'Not signed in to iii cloud'}
          detail={
            c.error
              ? [plainMessage(c.error), plainDetail(c.error)].filter(Boolean).join(' ')
              : projects
                ? 'Sign in to see what each project serves and to open them.'
                : undefined
          }
          action={expired ? signIn('Sign in again', 'primary') : signIn('Sign in with your browser', 'primary')}
        />
        {error ? <ErrorPanel error={error} /> : null}
      </>
    )
  }
  if (!c.api_key)
    return (
      <>
        <div className="iii-cloud-start-account">
          <span
            className="iii-cloud-grow"
            title={`Signed in as ${whoIs(status)}`}
          >{`Signed in as ${whoIs(status)}`}</span>
          {leaveButton}
          <Button size="sm" variant="secondary" disabled={!!busy} onClick={acct.switchAccount}>
            Switch account
          </Button>
        </div>
        {error ? <ErrorPanel error={error} /> : null}
      </>
    )
  const p = status.project
  const reaches = p?.environments.find((e) => e.id === c.api_key?.environment_id)
  const others = (status.recent_projects ?? []).filter(
    (r) => !(r.path === p?.path && r.cloud_project_id === p?.cloud_project?.id),
  ).length
  return (
    <>
      <div className="iii-cloud-start-account">
        <span className="iii-cloud-grow">
          {`API key ${c.api_key.secret} · reaches ${reaches ? `${p?.cloud_project?.name ?? p?.repository} · ${reaches.name}` : 'one environment'}`}
        </span>
        <span className="iii-cloud-grow iii-cloud-desc">
          {`Adding a project needs a browser sign-in.${others ? ` ${plural(others, 'more project')} on this machine ${others === 1 ? 'needs' : 'need'} a browser sign-in.` : ''}`}
        </span>
        <Button size="sm" variant="secondary" disabled={busy === 'connect'} onClick={acct.browserFromKey}>
          Sign in with your browser
        </Button>
        {leaveButton}
      </div>
      {error ? <ErrorPanel error={error} /> : null}
    </>
  )
}

/** A project's letter: its own name's first character, not the `owner/` before it. */
export const markOf = (name: string) => (name.split('/').pop() ?? name).slice(0, 1).toLowerCase()

export const nameOf = (s: Status, p: Place) => (s.connection.api_key ? p.repository : p.name)

/** What `project::use` is asked for to open `envId` of a place. */
export const openPayload = (place: Place, envId: string | null) => ({
  path: place.path,
  ...(place.cp ? { cloud_project_id: place.cp } : {}),
  ...(envId ? { environment_id: envId } : {}),
  mode: place.mode,
})

/** Every open hand-off: the worker's list, and the selected one for a worker that sends only that. */
function agentsOf(s: Status): AgentRun[] {
  const all = s.agents ?? []
  const sel = s.agent
  if (!sel || all.some((a) => a.handoff_id === sel.handoff_id)) return all
  const p = s.project
  return [
    {
      ...sel,
      environment_id: sel.environment_id ?? p?.environment?.id,
      path: sel.path ?? p?.path,
      cloud_project_id: sel.cloud_project_id ?? p?.cloud_project?.id ?? null,
    },
    ...all,
  ]
}

type Ctx = {
  s: Status
  values: Values | null
  places: Place[]
  snaps: Record<string, Snapshot>
  /** How what is live in an environment does, as iii cloud's board of its team says. */
  troubleIn: (pl: Place, envId: string) => ReturnType<typeof troubleOf>
  go: (r: Route) => void
  /** Goes to `route` of an environment of a place, taking the project up first when it is not the one in use. */
  to: (pl: Place, envId: string, route: Route, opened?: () => void) => void
  /** Sign-in expired or out: only the agent's own state is known. */
  offline: boolean
  busy: boolean
  /** A project is being opened: nothing else can be pressed. */
  opening: boolean
  now: number
  /** Opens the hand-off's mini chat on arrival. */
  mini: (handoffId: string) => void
}

/**
 * What needs the person, environment by environment: values the check waits for, the agent's question or its finished
 * work, a deployment iii cloud holds, a deployment that failed, and the first check of a project never deployed. The
 * project in use is answered from the status; another project's can be a held or a failed deployment, its agent, or
 * its first check. `notes` are said on a row when nothing waits: the agent at work, a chat this machine can't show.
 */
function needsYou(c: Ctx): { needs: Need[]; notes: Record<string, string> } {
  const { s, values, places, snaps, troubleIn, go, to, offline, now, mini, opening } = c
  const out: Need[] = []
  const notes: Record<string, string> = {}
  const p = s.project
  const held = moving(s).filter((m) => needsAction(m.deploy))
  const usedHeld = new Set<string>()
  const agents = agentsOf(s)
  const listed = new Set((s.agents ?? []).map((a) => a.handoff_id))
  const usedAgents = new Set<string>()
  const roleIn = (pl: Place) =>
    s.connection.teams.find((t) => t.id === (pl.teamId ?? s.connection.api_key?.team_id))?.role ?? null
  const envsOf = (x: Place) => (x.current ? p?.environments : snaps[x.key]?.envs)
  // A place whose folder is gone can't be opened here: what iii cloud holds or failed there opens in iii cloud, on the
  // project's page when it has a slug known here, else the team's.
  const pageOf = (pl: Place) => {
    const team = s.connection.teams.find((t) => t.id === pl.teamId)?.slug ?? (pl.current ? p?.team?.slug : null)
    if (!team) return null
    const project = pl.current ? p?.cloud_project?.slug : null
    return `${s.connection.cloud_url.replace(/\/$/, '')}/${team}${project ? `/${project}` : ''}`
  }
  const inCloud = (url: string) => () => void window.open(url, '_blank', 'noopener,noreferrer')
  for (const pl of places) {
    const gone = !!pl.missing
    const off = opening || (!pl.current && (c.busy || offline))
    const add = (env: string, n: Omit<Need, 'place' | 'env' | 'off'>) => out.push({ ...n, place: pl.key, env, off })
    const envs = envsOf(pl)
    const envInfo = (id: string) => envs?.find((e) => e.id === id)
    if (!offline && !gone && pl.current && p?.environment) {
      const envId = p.environment.id
      // The same two measures every screen reads: what iii cloud lacks, and what only this machine lacks.
      const you = youOf(s, values)
      const waiting = you.values.length
      const mineToDo = waiting + you.items.length + you.decide.length
      const atWork = s.agent?.state === 'working' && !s.agent.unreachable
      // A stale agent has nothing current to say it is fixing; only what the agent owns is its to fix.
      const fixing = atWork ? openProblems(s).filter((x) => x.owner === 'agent').length : 0
      const fixes = fixing ? ` Your agent is fixing ${plural(fixing, 'problem')}.` : ''
      // A check that found problems is a need too: the number is the one that locks Deploy (the check's head says it).
      // Not while the agent is at work on all of it: nothing in it is the person's.
      const locking = blockingCount(s, envId)
      const asked = s.secrets
        .filter((r) => r.state === 'waiting' && r.environment_id === envId)
        .map((r) => r.asked_at)
        .sort()[0]
      if (waiting || (locking && !(atWork && !mineToDo)))
        add(envId, {
          kind: 'check',
          tone: 'warn',
          word: 'Needs you',
          detail: waiting ? `${valuesLine(you)}.${fixes}` : `The check found ${plural(locking, 'problem')}.${fixes}`,
          age: asked ? `since ${clock(asked)}` : null,
          at: asked ?? null,
          goes: 'the check',
          label: 'Open the check',
          onClick: () => go({ at: 'deploy', env: envId }),
        })
    }
    // The agents: every open hand-off of this project, whichever environment it is for.
    for (const a of gone ? [] : agents) {
      if (usedAgents.has(a.handoff_id)) continue
      // Its environment says which project it is for (an environment other than the one last used has no folder);
      // a hand-off with no environment known here is matched by its folder or its cloud project.
      const owner = a.environment_id
        ? places.find((x) => !x.missing && envsOf(x)?.some((e) => e.id === a.environment_id))
        : undefined
      const mine = owner
        ? owner === pl
        : a.path
          ? a.path === pl.path && (!a.cloud_project_id || !pl.cp || a.cloud_project_id === pl.cp)
          : !!pl.cp && a.cloud_project_id === pl.cp
      if (!mine) continue
      usedAgents.add(a.handoff_id)
      const envId = a.environment_id ?? (pl.current ? p?.environment?.id : pl.env)
      if (!envId) continue
      // The mini chat opens on arrival: marked once the project is taken up, not before it is tried.
      const press = (route: Route) => () => to(pl, envId, route, () => mini(a.handoff_id))
      const chat: Route = { at: 'env', env: envId }
      const heard = a.last_activity_at ?? a.started_at
      const base = { kind: 'agent' as const, tone: 'warn' as const, at: a.last_activity_at ?? a.started_at ?? null }
      const stopped = chatDidntStart({ agent: a } as Status)
      const held = heldCall(a)
      let note: string | null = null
      if (a.unreachable && !a.chat_unsupported)
        add(envId, {
          ...base,
          word: 'Needs you',
          detail: `Can't reach your agent's chat${a.last_activity_at ? ` · last heard ${agoWords(a.last_activity_at, now)}` : ''}`,
          age: null,
          goes: "your agent's chat",
          label: 'Open',
          onClick: press(chat),
        })
      else if (
        a.state === 'waiting_for_you' &&
        !stopped &&
        // The check shows a question of its own project's hand-off; another project's is only here.
        !(a.question_source === 'check' && pl.current && a.handoff_id === s.agent?.handoff_id)
      )
        add(envId, {
          ...base,
          word: 'Needs you',
          detail: held
            ? `Your agent waits for your OK: it ${wantsTo(held)}`
            : `Your agent asks: ${a.question ?? 'it has a question in its chat'}`,
          age: heard ? `asked ${agoWords(heard, now)}` : null,
          goes: "your agent's chat",
          label: a.chat_unsupported ? 'Open' : held ? 'Review' : 'Answer',
          onClick: press(chat),
        })
      else if (a.state === 'done' && (listed.has(a.handoff_id) || (a.pr_open ?? handoffPr(s)?.state === 'OPEN'))) {
        const mineDone = a.handoff_id === s.agent?.handoff_id
        const pr = mineDone ? handoffPr(s) : null
        // The worker says the pull request is open (`pr_open`) only where it can read it: the selected environment's.
        // Another project's done hand-off is only known to have finished.
        if (a.pr_open ?? (mineDone && pr?.state === 'OPEN'))
          add(envId, {
            ...base,
            word: 'Needs you',
            detail: `Your agent is done: ${pr ? `PR #${pr.number}` : 'its PR'} waits for you to merge`,
            age: null,
            goes: 'the check',
            label: 'Merge and deploy',
            onClick: press({ at: 'deploy', env: envId }),
          })
        else if (!seenDone().has(a.handoff_id))
          // Finished, its PR not known: pressed once, it is not news again (the worker keeps it listed for 24 h).
          add(envId, {
            ...base,
            word: 'Needs you',
            detail: `Your agent finished${heard ? ` · ${agoWords(heard, now)}` : ''}`,
            age: null,
            goes: "your agent's chat",
            label: 'Open',
            onClick: () =>
              to(pl, envId, chat, () => {
                mini(a.handoff_id)
                markSeenDone(a.handoff_id)
              }),
          })
      } else if (a.state === 'stalled' && !stopped)
        add(envId, {
          ...base,
          word: 'Needs you',
          detail: `Your agent stopped making progress · ${minutesLabel(now - (Date.parse(heard) || now))}`,
          age: null,
          goes: "your agent's chat",
          label: 'Open',
          onClick: press(chat),
        })
      else if (unsent(a))
        add(envId, {
          ...base,
          word: 'Needs you',
          detail: "Your agent hasn't started: send the message in its chat",
          age: null,
          goes: 'the check',
          label: 'Open the check',
          onClick: press({ at: 'deploy', env: envId }),
        })
      else if (a.chat_unsupported && a.state !== 'done' && a.state !== 'stopped')
        note = "This machine's harness can't show your agent's chat here"
      else if (['working', 'starting', 'waiting'].includes(a.state)) {
        const mineOpen = pl.current && a.handoff_id === s.agent?.handoff_id
        const fixing = mineOpen ? openProblems(s).filter((x) => x.owner === 'agent').length : 0
        const doing = a.note || (fixing ? `fixing ${plural(fixing, 'problem')}` : a.current)
        note = ['Agent working', doing].filter(Boolean).join(' · ')
      }
      if (note) notes[`${pl.key}/${envId}`] = note
    }
    if (offline) continue
    // A deployment iii cloud holds: matched by its environment first, then by its project or folder.
    for (const m of held) {
      if (usedHeld.has(m.deploy.id)) continue
      const id = m.deploy.environment_id
      const hit =
        envs?.some((e) => e.id === id) ||
        (pl.current ? !m.other : pl.cp ? m.cloudProject === pl.cp : m.path === pl.path)
      if (!hit) continue
      const link = gone ? m.deploy.console_url || pageOf(pl) : null
      if (gone && !link) continue
      usedHeld.add(m.deploy.id)
      const role = roleIn(pl)
      const production = !!envInfo(id)?.production
      const approver = production && role && !/^(owner|admin)$/i.test(role)
      add(id, {
        kind: 'held',
        envName: m.env,
        // Production waits on someone with its customers behind it: an alert, ranked with what failed.
        tone: production ? 'alert' : 'warn',
        word: 'Needs you',
        n: m.deploy.number,
        detail: planHeld(m.deploy)
          ? `iii cloud's plan blocks #${m.deploy.number}: push a fix or cancel it.`
          : `iii cloud holds #${m.deploy.number} until ${approver ? 'an Owner or Admin approves it' : 'you approve it'}.`,
        age: `since ${clock(m.deploy.created_at)}`,
        at: m.deploy.created_at,
        goes: gone ? 'iii cloud' : 'the held deployment',
        label: link ? 'Open in iii cloud' : planHeld(m.deploy) ? 'Open' : 'Review plan',
        onClick: link ? inCloud(link) : () => to(pl, id, openDeploy(m.deploy)),
      })
    }
    for (const e of snaps[pl.key]?.envs ?? []) {
      const newest = e.list?.[0]
      if (!newest) continue
      const chip = chipOf(e.list, null)?.word
      const page = gone ? pageOf(pl) : null
      if (gone && !page) continue
      const trouble = troubleIn(pl, e.id)
      if (trouble?.need) {
        const live = e.list?.find((d) => d.current)
        add(e.id, {
          kind: 'down',
          tone: trouble.tone === 'alert' ? 'alert' : 'warn',
          word: 'Needs you',
          chip: trouble.word,
          n: live?.number,
          detail: `${trouble.detail}.`,
          age: null,
          at: null,
          goes: gone ? 'iii cloud' : 'what is live',
          label: page ? 'Open in iii cloud' : 'Open',
          onClick: page ? inCloud(page) : () => to(pl, e.id, { at: 'env', env: e.id }),
        })
      }
      if (chip === 'failed') {
        const serves = e.list?.find((d) => d.current)
        add(e.id, {
          kind: 'failed',
          tone: 'alert',
          word: `Failed #${newest.number}`,
          n: newest.number,
          detail: serves ? `It still serves #${serves.number}.` : 'Nothing serves it yet.',
          age: `since ${clock(newest.finished_at ?? newest.created_at)}`,
          at: newest.finished_at ?? newest.created_at,
          goes: gone ? 'iii cloud' : 'what failed',
          label: page ? 'Open in iii cloud' : pl.current ? 'See what failed' : 'Open',
          onClick: page ? inCloud(page) : () => to(pl, e.id, { at: 'env', env: e.id }),
        })
      } else if (
        newest.status === 'needs_action' &&
        !out.some((n) => n.place === pl.key && n.env === e.id && n.kind === 'held')
      ) {
        // Only iii cloud's list knows it: Review plan reads its plan from iii cloud. A project that is gone from this
        // machine has no place to review it in: its page in iii cloud.
        const url = page
        add(e.id, {
          kind: 'held',
          tone: e.production ? 'alert' : 'warn',
          word: 'Needs you',
          n: newest.number,
          detail: `iii cloud holds #${newest.number}: ${url ? 'open it in iii cloud' : 'review its plan'} to see what it needs.`,
          age: `since ${clock(newest.created_at)}`,
          at: newest.created_at,
          goes: url ? 'iii cloud' : 'Review plan',
          label: url ? 'Open in iii cloud' : 'Review plan',
          onClick: url
            ? () => void window.open(url, '_blank', 'noopener,noreferrer')
            : () => to(pl, e.id, { at: 'deploy', env: e.id, deploy: newest.id, review: true }),
        })
      }
    }
    // A project never deployed (no environment has a deployment): its next step is the first check, and once the
    // check passes, the first deploy. Said once for the project (the Overview's Next card says the same).
    const all = snaps[pl.key]?.envs ?? []
    if (!gone && all.length && all.every((e) => e.list && !e.list.length)) {
      const c = pl.current ? s.check : null
      const checked = c ? all.find((e) => e.id === (c.environment_id ?? p?.environment?.id)) : undefined
      const passed = !!c && !s.check_stale && deployableCheck(c)
      // A check that is not done or found problems is the check's own need (above); nothing more to say here.
      // A passed check the code has moved past is not one to deploy from: the check is asked for again.
      const stale = !!c && !!s.check_stale && deployableCheck(c)
      const target = checked ?? all.find((e) => !e.production)
      if (target && !(checked && !passed && !stale))
        add(target.id, {
          kind: 'first',
          tone: 'warn',
          word: 'Needs you',
          detail:
            checked && passed
              ? `Deploy ${nameOf(s, pl)} for the first time`
              : `Check ${nameOf(s, pl)} ${checked ? 'again ' : ''}before its first deploy`,
          age: null,
          at: null,
          goes: checked && passed ? 'the deploy' : 'the check',
          label: checked && passed ? 'Deploy' : 'Open the check',
          onClick: () => to(pl, target.id, { at: 'deploy', env: target.id }),
        })
    }
  }
  return { needs: out, notes }
}

/**
 * Taking a project up again: `project::use`, then its home (or `then`, once the status has the project). Leaving asks
 * only with something typed (`useLeave`). The opening line says so after 20 s and lets the person stop waiting (the
 * worker goes on; the page does not). A refusal clears when the status is read again, or with Dismiss.
 */
function useOpening(host: Host, status: Status, go: (r: Route) => void) {
  const { error, setError: setActionError, lastFailure, call } = useActions(host)
  const { leave, dialog } = useLeave(host, status)
  const [target, setTarget] = useState<{ key: string; name: string } | null>(null)
  const [slow, setSlow] = useState(false)
  const turn = useRef(0)
  // The newest turn's own refusal: an abandoned open that ends late sets its own, and puts this one back.
  const refusal = useRef<WorkerError | null>(null)
  const setError = (e: WorkerError | null) => {
    refusal.current = e
    setActionError(e)
  }
  useEffect(() => {
    setSlow(false)
    if (!target) return
    const t = setTimeout(() => setSlow(true), 20_000)
    return () => clearTimeout(t)
  }, [target])
  const read = status.refreshed_at
  const seen = useRef(read)
  useEffect(() => {
    if (read !== seen.current && error) setError(null)
    seen.current = read
  }, [read, error, setError])
  const switchTo = (
    key: string,
    name: string,
    payload: Record<string, unknown>,
    envName?: string | null,
    then?: Route,
    // Runs once the project is taken up, just before `then`: what the page after it should find done.
    opened?: () => void,
  ) =>
    leave(name, () => {
      const mine = ++turn.current
      refusal.current = null
      setTarget({ key, name })
      void call<Project>('use', 'iii-cloud::project::use', payload).then(async (out) => {
        // Abandoned (Stop waiting, or another project since): what it ends with is not reported against another one;
        // the newest turn's own refusal (or none yet) stays.
        if (mine !== turn.current) return out === null ? setActionError(refusal.current) : undefined
        setTarget(null)
        if (out === null) {
          refusal.current = lastFailure.current
          return
        }
        const note = out?.fell_back_from
          ? `${envName ?? 'That environment'} no longer exists; showing ${out.environment?.name ?? 'the default environment'}`
          : undefined
        if (then && !note) {
          await hubOf(host).refresh(false)
          opened?.()
          return go(then)
        }
        go(note ? { at: 'env', env: '', note } : { at: 'env', env: '' })
      })
    })
  return {
    switching: target?.key ?? null,
    error,
    setError,
    switchTo,
    dialog: (
      <>
        {dialog}
        {target ? (
          <div className="iii-cloud-switching" role="status">
            <Spinner />
            {`Opening ${target.name}…${slow ? ' this can take a minute' : ''}`}
            {slow ? (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  turn.current++
                  // This container goes with the press: the place's heading keeps focus from falling to the page.
                  focusPlaceHeading()
                  setTarget(null)
                }}
              >
                Stop waiting
              </Button>
            ) : null}
          </div>
        ) : null}
      </>
    ),
  }
}

/**
 * Marks a hand-off's mini chat open, in the storage the console's `usePaneState` reads (one map, by hand-off). Written
 * here and now: pressing a need goes to another page at once, and the page's own state would never be written.
 */
function openMini(handoffId: string) {
  try {
    const key = 'iii-cloud:mini:open'
    const map = JSON.parse(window.localStorage.getItem(key) ?? '{}')
    window.localStorage.setItem(key, JSON.stringify({ ...map, [handoffId]: true }))
  } catch {
    // best effort, as the console's own
  }
}

const SEEN_DONE = 'iii-cloud:seen-done'
const DAY = 86_400_000

/** The finished hand-offs the person already opened, by id with the time: at most 50, none older than 24 h. */
function seenDone(): Set<string> {
  try {
    const map: Record<string, number> = JSON.parse(window.localStorage.getItem(SEEN_DONE) ?? '{}')
    return new Set(Object.keys(map).filter((id) => Date.now() - map[id] < DAY))
  } catch {
    return new Set()
  }
}

function markSeenDone(handoffId: string) {
  try {
    const map: Record<string, number> = JSON.parse(window.localStorage.getItem(SEEN_DONE) ?? '{}')
    map[handoffId] = Date.now()
    const kept = Object.entries(map)
      .filter(([, at]) => Date.now() - at < DAY)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 50)
    window.localStorage.setItem(SEEN_DONE, JSON.stringify(Object.fromEntries(kept)))
  } catch {
    // best effort, as the mini chat's own mark
  }
}

const bySeverity = (a: Need, b: Need) => {
  if (a.tone !== b.tone) return a.tone === 'alert' ? -1 : 1
  const x = Date.parse(a.at ?? '')
  const y = Date.parse(b.at ?? '')
  if (Number.isNaN(x) || Number.isNaN(y)) return Number.isNaN(x) === Number.isNaN(y) ? 0 : Number.isNaN(x) ? 1 : -1
  return x - y
}

/** The projects on this machine as iii cloud's Projects page; Home's other tabs hold what used to be panels beside it. */
export function StartArea({ host, status, go, narrow, route }: AreaProps<RouteAt<'start'>>) {
  const locked = useLocked(host, status)
  const { switching, error, setError, switchTo, dialog } = useOpening(host, status, go)
  const acct = useAccount(host, status)
  const [tried, setTried] = useState('')
  const [failures, setFailures] = useState<Record<string, Failure>>({})
  const [retry, setRetry] = useState(0)
  const [poll, setPoll] = useState(0)
  const [period, setPeriod] = useState<TrafficPeriod>('24h')
  const [view, setView] = useState<'all' | 'needs' | 'failed' | 'undeployed'>('all')
  const [filter, setFilter] = useState('')
  const [allNeeds, setAllNeeds] = useState(false)
  const report = useCallback((k: string, failure: Failure | null) => {
    setFailures((f) => {
      if (f[k]?.message === failure?.message && f[k]?.held === failure?.held && f[k]?.name === failure?.name) return f
      const { [k]: _gone, ...rest } = f
      return failure ? { ...rest, [k]: failure } : rest
    })
  }, [])
  const [reading, setReading] = useState<string[]>([])
  const wait = useCallback(
    (k: string, on: boolean) =>
      setReading((r) => (r.includes(k) === on ? r : on ? [...r, k] : r.filter((x) => x !== k))),
    [],
  )
  const [snaps, setSnaps] = useState<Record<string, Snapshot>>({})
  const feed = useCallback((k: string, snap: Snapshot | null) => {
    setSnaps((m) => {
      if (snap) return m[k] === snap ? m : { ...m, [k]: snap }
      const { [k]: _gone, ...rest } = m
      return k in m ? rest : m
    })
  }, [])
  // What is going on is drawn as of the last read ("as of 14:40"), not as of this second; ages are as of now.
  const ticking = useNow(15_000)
  const now = status.refreshed_at ? Date.parse(status.refreshed_at) || ticking : ticking
  const failed = Object.values(failures)
  const places = placesOf(status)
  const key = status.connection.api_key
  const offline = status.connection.status !== 'connected'
  // iii cloud's own numbers for the team's projects (one read); a failed read leaves the columns out.
  // Signed out, or through an API key (one environment), nothing is asked.
  const board = `/projects/summary${query({ period, deployments_since: startOfLocalDay() })}`
  const summaryRead = useCloud<ProjectsSummary>(host, status, null, offline || key ? null : board)
  const summary = summaryRead.data
  // The board read above is the team of the project in use; the other teams with a project here have theirs.
  const teamId = status.project?.team?.id ?? key?.team_id ?? null
  const [boards, setBoards] = useState<Record<string, ProjectsSummary | null>>({})
  const onBoard = useCallback(
    (team: string, read: ProjectsSummary | null) => setBoards((m) => (m[team] === read ? m : { ...m, [team]: read })),
    [],
  )
  const otherTeams =
    offline || key
      ? []
      : status.connection.teams.map((t) => t.id).filter((t) => t !== teamId && places.some((pl) => pl.teamId === t))
  const summaryOf = (pl: Place) => {
    const read = !pl.teamId || pl.teamId === teamId ? summary : boards[pl.teamId]
    return (pl.cp && read?.projects.find((x) => x.id === pl.cp)) || null
  }
  const troubleIn = (pl: Place, envId: string) => troubleOf(summaryOf(pl)?.environments.find((e) => e.id === envId))
  // Until the read answers the strip and the table are drawn in their final shape, with the numbers still to come.
  const summaryLoading = summaryRead.loading && !summary
  // Adding starts clean and keeps the project in use until the confirmation's button. The first project too: its
  // first choice is a project already in iii cloud or a new one.
  const addRoute: Route = { at: 'setup', adding: true }
  // Adding needs iii cloud: an API key reaches one environment, and signed out the sign-in comes first.
  const canAdd = !key && !offline
  const open: RowProps['open'] = (k, name, payload, envName, then, opened) => {
    setTried(name)
    switchTo(k, name, payload, envName, then, opened)
  }
  const to = (pl: Place, envId: string, route: Route, opened?: () => void) => {
    const look = lookAt(pl, envId)
    if (look) return go(look)
    if (!pl.current) return open(pl.key, nameOf(status, pl), openPayload(pl, envId), null, route, opened)
    opened?.()
    go(route)
  }
  // The same values read as the Check page's (its counts are Home's counts), and what iii cloud already has is not
  // asked for again.
  const values = useValues(
    host,
    status,
    status.project?.environment && (status.check || status.secrets.some((r) => r.state === 'waiting'))
      ? { manifest: status.check?.manifest || null }
      : null,
  )
  // Rows and needs keep the order of `placesOf` until every read has answered or failed, then are ranked once.
  const settled = reading.length === 0
  const built = needsYou({
    s: status,
    values: values.data,
    places,
    snaps,
    troubleIn,
    go,
    to,
    offline,
    busy: !!switching || locked,
    opening: !!switching,
    now: ticking,
    mini: openMini,
  })
  const needs = settled ? [...built.needs].sort(bySeverity) : built.needs
  // The Needs you tab wears this count in the frame's header.
  useReportCounts('', { needs: needs.length })
  // The worker's own deploys going on, by environment: fresher than iii cloud's list between reads.
  const going = moving(status).filter((m) => !needsAction(m.deploy))
  const lines: Record<string, EnvLine[]> = {}
  for (const [k, sn] of Object.entries(snaps))
    lines[k] = sn.envs
      .map((e) =>
        envLine(
          status,
          sn.place,
          e,
          needs,
          going.find((m) => m.deploy.environment_id === e.id)?.deploy ?? null,
          built.notes[`${k}/${e.id}`] ?? null,
          troubleIn(sn.place, e.id),
        ),
      )
      .sort((a, b) => a.rank - b.rank)
  const all = Object.values(lines).flat()
  // A deploying row reads its deployments again every 20 s (what moves in another project is not pushed to this
  // page), and not while the page is hidden.
  const deploying = all.some((l) => l.going)
  useEffect(() => {
    if (!deploying) return
    const t = setInterval(() => {
      if (!document.hidden) setPoll((r) => r + 1)
    }, 20_000)
    return () => clearInterval(t)
  }, [deploying])
  // A need's place in words: the project and the environment.
  const whereOf = (n: Need) => {
    const pl = places.find((x) => x.key === n.place)
    // The project in use's selected environment names only the project in use's needs.
    const env =
      lines[n.place]?.find((l) => l.id === n.env)?.name ??
      n.envName ??
      (pl?.current ? status.project?.environment?.name : undefined)
    return [pl ? nameOf(status, pl) : null, env].filter(Boolean).join(' · ')
  }
  // The newest deployment of every environment here, as iii cloud's Recent deployments.
  const recent = Object.values(snaps)
    .flatMap((sn) =>
      sn.envs.flatMap((e) =>
        e.list?.[0] ? [{ d: e.list[0], pl: sn.place, envId: e.id, at: `${nameOf(status, sn.place)} · ${e.name}` }] : [],
      ),
    )
    .sort((x, y) => Date.parse(y.d.created_at) - Date.parse(x.d.created_at))
    .slice(0, 30)
  const asked = (pl: Place) => (summaryOf(pl)?.traffic.requests ?? []).reduce((a, b) => a + b, 0)
  // Red needs first, then amber, then what deploys, then the busiest.
  const rank = (pl: Place) =>
    Math.min(3, ...(lines[pl.key] ?? []).map((l) => (l.need ? (l.need.tone === 'alert' ? 0 : 1) : l.going ? 2 : 3)))
  const ordered = settled ? [...places].sort((a, b) => rank(a) - rank(b) || asked(b) - asked(a)) : places
  const manyTeams = status.connection.teams.length > 1
  const roleOf = (pl: Place) => status.connection.teams.find((t) => t.id === (pl.teamId ?? key?.team_id))?.role ?? null
  const agentOf = (pl: Place): AgentCell | null => {
    const n = needs.find((x) => x.place === pl.key && x.kind === 'agent')
    if (n)
      return {
        tone: 'warn',
        word: [shortNeed(n).agent, n.at ? when(n.at) : ''].filter(Boolean).join(' · '),
        detail: needText(n),
      }
    const note = Object.entries(built.notes).find(([k]) => k.startsWith(`${pl.key}/`))
    return note ? { tone: 'info', word: 'Working', detail: note[1] } : null
  }
  // The filter tabs and the field: a project that doesn't match stays mounted (its reads feed Needs you), hidden.
  const needsOf = (pl: Place) => needs.filter((n) => n.place === pl.key)
  const matches = (pl: Place) => {
    const word = filter.trim().toLowerCase()
    if (word) {
      const hay = [
        nameOf(status, pl),
        pl.repository,
        tilde(pl.path),
        ...(snaps[pl.key]?.envs ?? []).flatMap((e) => [e.name, e.branch ?? '']),
      ]
      if (!hay.some((h) => h.toLowerCase().includes(word))) return false
    }
    if (view === 'needs') return needsOf(pl).length > 0
    if (view === 'failed') return (lines[pl.key] ?? []).some((l) => l.word.startsWith('Failed'))
    if (view === 'undeployed') return (lines[pl.key] ?? []).some((l) => l.word.startsWith('Not deployed'))
    return true
  }
  const shown = places.filter(matches)
  const countOf = (v: 'needs' | 'failed' | 'undeployed') =>
    places.filter((pl) =>
      v === 'needs'
        ? needsOf(pl).length > 0
        : (lines[pl.key] ?? []).some((l) => l.word.startsWith(v === 'failed' ? 'Failed' : 'Not deployed')),
    ).length
  const boardFeeds = otherTeams.map((t) => (
    <BoardFeed key={t} host={host} status={status} team={t} path={board} onRead={onBoard} />
  ))
  const rows = ordered.map((pl) => (
    <PlaceRow
      key={pl.key}
      host={host}
      status={status}
      place={pl}
      offline={offline}
      locked={locked}
      switching={switching}
      go={go}
      open={open}
      report={report}
      retry={retry}
      poll={poll}
      feed={feed}
      wait={wait}
      lines={lines[pl.key] ?? null}
      now={now}
      ticking={ticking}
      switchAccount={acct.switchAccount}
      role={roleOf(pl)}
      manyTeams={manyTeams}
      narrow={!!narrow}
      summary={summaryOf(pl)}
      traffic={(!!summary || summaryLoading) && !narrow}
      numbersPending={summaryLoading}
      agent={agentOf(pl)}
      hidden={!shown.includes(pl)}
    />
  ))
  // Not drawn signed out: the account's notice says what is wrong, and the rows are not read.
  const refreshError = offline ? null : status.refresh_error
  // The environments are counted once every project is read, and none failed: not a number of what is still on its way.
  const count = (w: string) => all.filter((l) => l.word.startsWith(w)).length
  const live = count('Live')
  const team =
    status.project?.team?.name ?? (status.connection.teams.length === 1 ? status.connection.teams[0].name : null)
  const needsCount = needs.length
  const sub = (
    <>
      {[
        places.length ? `${plural(places.length, 'project')} on this machine` : null,
        settled && all.length ? plural(all.length, 'environment') : null,
      ]
        .filter(Boolean)
        .join(' · ')}
      {needsCount ? (
        <>
          {places.length ? ' · ' : ''}
          <span className="iii-cloud-warnword">{`${needsCount} need you`}</span>
        </>
      ) : null}
    </>
  )
  const showing = refreshError && status.refreshed_at ? ` Showing what was read at ${clock(status.refreshed_at)}.` : ''
  const cloudLink = (
    <Button size="sm" variant="secondary" className="iii-cloud-start-add" asChild>
      <a href={status.connection.cloud_url} target="_blank" rel="noreferrer">
        <ExternalLink aria-hidden />
        Open in iii cloud
        <NewTabHint />
      </a>
    </Button>
  )
  const addButton = (
    <Button size="sm" variant="primary" className="iii-cloud-start-add" onClick={() => go(addRoute)}>
      <Plus aria-hidden />
      Add a project
    </Button>
  )
  // What needs the person, each a row to it, the red ones first. Calm says so, once it is known.
  const limit = narrow && !allNeeds && tabOf(route) === 'projects' ? 2 : needs.length
  const needsPanel =
    needs.length || reading.length ? (
      <cl.NeedsYou
        count={needs.length}
        hint={
          reading.length ? (
            <span className="iii-cloud-needs-reading">{`Reading ${plural(reading.length, 'more project')}…`}</span>
          ) : needs.length > 1 && !narrow ? (
            'the first row is the one to look at'
          ) : undefined
        }
      >
        {needs.slice(0, limit).map((n) => (
          <cl.NeedsRow
            key={`${n.place}/${n.env}/${n.label}/${n.kind}/${n.n ?? ''}`}
            tone={n.tone}
            title={`${n.word === 'Needs you' ? '' : `${n.word}. `}${n.detail}`}
            sub={
              <>
                {whereOf(n)}
                {n.age ? <span className="iii-cloud-needs-age">{`${whereOf(n) ? ' · ' : ''}${n.age}`}</span> : null}
              </>
            }
            action={<span className="iii-cloud-prow-act">{n.label}</span>}
            onClick={n.onClick}
            disabled={n.off}
          />
        ))}
        {limit < needs.length ? (
          <button type="button" className="cl-row iii-cloud-needs-more" onClick={() => setAllNeeds(true)}>
            {`${needs.length - limit} more`}
          </button>
        ) : null}
      </cl.NeedsYou>
    ) : null
  // Signed in, the account is a tab of its own; otherwise it leads the page.
  const accountAside = status.connection.status === 'connected' && places.length > 0
  const accountProps = { host, status, acct, projects: places.length }
  const tab = tabOf(route)
  const failure = error ? (
    <Notice
      variant="alert"
      className="iii-cloud-notice"
      headline={`Couldn't open ${tried || 'the project'}`}
      detail={[plainMessage(error), plainDetail(error)].filter(Boolean).join(' ')}
      action={
        tab === 'projects' ? (
          <Button size="sm" variant="secondary" onClick={() => setError(null)}>
            Dismiss
          </Button>
        ) : undefined
      }
    />
  ) : null
  // Home's other tabs (the frame's scope tabs) show one thing each, made of what the Projects tab already reads.
  if (tab !== 'projects') {
    // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the rows keep the table's roles; native table elements would change their layout
    const deployments = recent.length ? (
      <div role="table" aria-label="Deployments" className="iii-cloud-dtable">
        <div role="row" className="iii-cloud-drow" data-head="">
          {['Deployment', 'Project and environment', 'State', 'Commit', 'When'].map((h) => (
            <span key={h} role="columnheader">
              <Eyebrow>{h}</Eyebrow>
            </span>
          ))}
        </div>
        {recent.map(({ d, pl, envId, at }) => {
          const st = deployState(d)
          const first = d.commit?.message?.split('\n')[0]
          const dis = !switching && !pl.current && (offline || locked)
          return (
            <button
              key={d.id}
              type="button"
              role="row"
              className="iii-cloud-drow"
              disabled={dis}
              aria-busy={!!switching || undefined}
              onClick={() => to(pl, envId, { at: 'env', env: envId, deploy: d.id })}
            >
              <span role="cell" className="iii-cloud-mono">{`#${d.number}`}</span>
              <span role="cell">{at}</span>
              <span role="cell">
                <cl.StateWord tone={toneOf(st.tone)}>{st.label}</cl.StateWord>
              </span>
              <span role="cell" className="iii-cloud-desc">
                <Mono>{sha7(d.commit?.sha)}</Mono>
                {first ? ` · ${first}` : ''}
              </span>
              <span role="cell" className="iii-cloud-desc">
                {clock(d.created_at)}
              </span>
            </button>
          )
        })}
      </div>
    ) : (
      <EmptyState
        compact
        icon={Cloud}
        title="No deployments yet"
        description="The newest deployment of every environment shows here."
      />
    )
    // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the rows keep the table's roles; native table elements would change their layout
    const title = tab === 'needs' ? 'Needs you' : tab === 'deployments' ? 'Deployments' : 'Account'
    return (
      <PageMain className="iii-cloud-main">
        <div className="iii-cloud-body iii-cloud-place iii-cloud-scroll iii-cloud-start">
          {/* The rows read each project; their answers are what Needs you and Deployments are made of, so they stay mounted. */}
          <div hidden>
            {boardFeeds}
            {rows}
          </div>
          <StaleNotice host={host} status={status} home />
          <cl.PageHead
            eyebrow={team ? `Team · ${team}` : undefined}
            title={title}
            sub={tab === 'needs' ? (needsCount ? `${needsCount} waiting for you` : undefined) : undefined}
            actions={cloudLink}
          />
          {failure}
          {tab === 'needs' ? (
            (needsPanel ?? (
              <EmptyState
                compact
                icon={Cloud}
                title="Nothing needs you"
                description="Failed, held and asking deployments show here."
              />
            ))
          ) : tab === 'deployments' ? (
            <cl.Panel
              title="Recent deployments"
              count={recent.length || undefined}
              flush
              role="region"
              aria-label="Recent deployments"
              foot={
                recent.length ? `${plural(recent.length, 'deployment')} · the newest of every environment` : undefined
              }
            >
              {deployments}
            </cl.Panel>
          ) : (
            <cl.Panel title="Account" role="region" aria-label="Signed in">
              <Account {...accountProps} />
            </cl.Panel>
          )}
        </div>
        {dialog}
        {acct.dialog}
      </PageMain>
    )
  }
  const sums = summary?.team
  const sumTotal = sums ? sums.traffic.requests.reduce((a, b) => a + b, 0) : 0
  const sumErrors = sums ? sums.traffic.errors.reduce((a, b) => a + b, 0) : 0
  const atAsOf = summary?.as_of ? `counted at ${clock(summary.as_of)}` : undefined
  const asking = needs.filter((n) => n.kind === 'agent').length
  const checks = needs.filter((n) => n.kind === 'check' || n.kind === 'first').length
  const fromCloud = needs.length - asking - checks
  const stats = sums?.deployments
  const agentsAtWork = Object.keys(built.notes).length
  const kpis =
    places.length && !offline ? (
      <cl.KpiStrip label="This team and this machine">
        {sums ? (
          <>
            <cl.Kpi
              label={`Requests · ${period}`}
              value={compact(sumTotal)}
              sub={atAsOf}
              chart={
                <cl.Bars values={thin(sums.traffic.requests, 30)} alert={alertAt(sums.traffic)} label="Requests" />
              }
            />
            <cl.Kpi
              label={`5xx · ${period}`}
              value={sumTotal ? pct(sumErrors, sumTotal) : '–'}
              sub={plural(sumErrors, 'error')}
              chart={
                <cl.Bars
                  values={thin(sums.traffic.errors, 30)}
                  alert={thin(sums.traffic.errors, 30)
                    .map((v, i) => (v ? i : -1))
                    .filter((i) => i >= 0)}
                  label="5xx"
                />
              }
            />
            <cl.Kpi
              label="Deployments today"
              value={stats?.total ?? 0}
              sub={
                stats
                  ? `${stats.ready} went live · ${stats.in_progress + stats.queued} running · ${stats.needs_action} waiting`
                  : undefined
              }
            />
            <cl.Kpi
              label="Environments"
              value={sums.environments.live}
              unit={`of ${sums.environments.total} running`}
              sub={
                [
                  sums.environments.paused_idle ? `${sums.environments.paused_idle} paused while idle` : null,
                  sums.environments.stopped ? `${sums.environments.stopped} stopped` : null,
                ]
                  .filter(Boolean)
                  .join(' · ') || 'none stopped'
              }
            />
          </>
        ) : summaryLoading ? (
          [`Requests · ${period}`, `5xx · ${period}`, 'Deployments today', 'Environments'].map((l) => (
            <cl.Kpi key={l} label={l} value={<Skeleton className="iii-cloud-skeleton-kpi" />} />
          ))
        ) : (
          <>
            <cl.Kpi
              label="Environments"
              value={settled && all.length ? live : '–'}
              unit={settled && all.length ? `of ${all.length} live` : undefined}
              sub={
                settled && all.length ? `${count('Failed')} failed · ${count('Not deployed')} not deployed` : undefined
              }
            />
            <cl.Kpi
              label="Your agents"
              value={asking + agentsAtWork}
              sub={`${asking} ask you · ${agentsAtWork} at work`}
            />
          </>
        )}
        <cl.Kpi
          label="Needs you"
          value={needsCount}
          tone={needsCount ? 'warn' : undefined}
          sub={
            needsCount
              ? [
                  fromCloud ? `${fromCloud} from iii cloud` : null,
                  asking ? `${asking} agent${asking === 1 ? '' : 's'} ask` : null,
                  checks ? plural(checks, 'check') : null,
                ]
                  .filter(Boolean)
                  .join(' · ')
              : 'nothing waits'
          }
        />
      </cl.KpiStrip>
    ) : null
  const tabs = [
    { value: 'all' as const, label: 'All', count: places.length },
    {
      value: 'needs' as const,
      label: 'Needs you',
      count: countOf('needs'),
      tone: countOf('needs') ? ('warn' as const) : undefined,
    },
    { value: 'failed' as const, label: 'Failed', count: countOf('failed') },
    { value: 'undeployed' as const, label: 'Not deployed', count: countOf('undeployed') },
  ]
  const withTraffic = (!!summary || summaryLoading) && !narrow
  // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the rows keep the table's roles; native table elements would change their layout
  const table = (
    <div
      role="table"
      aria-label="Projects on this machine"
      aria-busy={!settled || undefined}
      className="iii-cloud-ptable"
      data-traffic={withTraffic ? '' : undefined}
      data-opening={switching ? '' : undefined}
    >
      <div role="row" className="iii-cloud-prow-main iii-cloud-prow-head">
        {[
          'Project',
          'Environments',
          ...(withTraffic ? [`Requests · ${period}`, '5xx', '< 300 ms'] : []),
          'Your agent',
          'Last deploy',
        ].map((h) => (
          <span key={h} role="columnheader">
            <Eyebrow>{h}</Eyebrow>
          </span>
        ))}
        <span />
      </div>
      {boardFeeds}
      {rows}
      {shown.length === 0 ? (
        <p className="iii-cloud-none">{filter.trim() ? `No project matches "${filter.trim()}"` : 'No project here'}</p>
      ) : null}
      <p className="iii-cloud-ptable-foot">
        {`${plural(places.length, 'project')} · a row's ⋮ opens it in your IDE or removes it from this machine; iii cloud keeps it.`}
      </p>
    </div>
  )
  // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the rows keep the table's roles; native table elements would change their layout
  return (
    <PageMain className="iii-cloud-main">
      <div className="iii-cloud-body iii-cloud-place iii-cloud-scroll iii-cloud-start">
        <StaleNotice host={host} status={status} home />
        <ResetNotice host={host} status={status} />
        <cl.PageHead
          eyebrow={team ? `Team · ${team}` : undefined}
          title={'Projects'}
          sub={places.length ? sub : undefined}
          actions={
            <>
              {narrow ? null : cloudLink}
              {canAdd && places.length ? addButton : null}
            </>
          }
        />
        {accountAside ? null : <Account {...accountProps} />}
        {failure}
        {failed.length || refreshError ? (
          <Notice
            variant="warn"
            className="iii-cloud-notice"
            headline={
              failed.length
                ? `Couldn't read ${failed.length <= 2 ? failed.map((f) => f.name).join(' and ') : `${failed.length} projects`} from iii cloud`
                : "iii cloud couldn't be reached"
            }
            detail={`${failed[0]?.message ?? (refreshError ? plainMessage(refreshError) : '')}${showing}`}
            action={
              <RetryButton
                label="Try again"
                onRetry={() => {
                  setRetry(retry + 1)
                  // The rows read again on their own: busy for a moment, so the press is seen.
                  return refreshError ? hubOf(host).refresh(true) : new Promise((done) => setTimeout(done, 1500))
                }}
              />
            }
          />
        ) : null}
        {places.length ? (
          <>
            {/* A phone (b10) has Needs you right after the head; the strip follows it. */}
            {narrow ? needsPanel : kpis}
            {narrow ? kpis : needsPanel}
            <div className="iii-cloud-filters">
              <div className="iii-cloud-filterfield">
                <SearchField
                  data-slash="own"
                  aria-label="Filter by project, folder or branch"
                  placeholder="Filter by project, folder or branch"
                  value={filter}
                  onChange={setFilter}
                />
                <Kbd className="iii-cloud-filterkey">/</Kbd>
              </div>
              <cl.FilterTabs label="Show" value={view} onChange={setView} options={tabs} />
              {summary ? <cl.RangeToggle value={period} onChange={setPeriod} ranges={['1h', '24h', '7d']} /> : null}
            </div>
            {table}
          </>
        ) : (
          <EmptyState
            icon={Cloud}
            title="No projects on this machine yet"
            description={
              offline
                ? 'Sign in to add your first project.'
                : 'Add the folder of a project. The page reads it and checks it before the first deploy.'
            }
            action={canAdd ? { label: 'Add a project', onClick: () => go(addRoute) } : undefined}
          />
        )}
      </div>
      {dialog}
      {acct.dialog}
    </PageMain>
  )
}

const tabOf = (route: RouteAt<'start'>) => route.tab ?? 'projects'
