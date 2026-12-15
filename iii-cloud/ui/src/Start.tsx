// Home (canvas Ov12, Ov13): the projects on this machine as iii cloud's Projects page. A card per project with a
// row per environment (what needs the person first), Add a project in the next cell; beside them what needs the
// person, the recent deployments and the account. Every read is a GET through `iii-cloud::api`.

import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog, EmptyState, PageMain, Panel, PanelHeader, Skeleton, Toolbar } from '@iii-dev/console-ui'
import { ChevronRight, Cloud, ExternalLink, FolderGit2, Plus } from 'lucide-react'
import { type ReactNode, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { ConnectView } from './ConnectView'
import { useReportCounts } from './cloud'
import { blockingCount, valuesLine, needsYou as youOf } from './findings'
import { hubOf, LOCKED_WHY, useActions, useLocked } from './hub'
import {
  agoWords,
  barParts,
  barPartsOfCloud,
  chatDidntStart,
  deletionsUrl,
  deployableCheck,
  deployState,
  doingOfGroup,
  envPageUrl,
  handoffPr,
  liveOf,
  minutesLabel,
  needsAction,
  openProblems,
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
  when,
  whoName,
} from './model'
import { openDeploy } from './openDeploy'
import {
  Dot,
  ErrorPanel,
  focusPlaceHeading,
  LinkButton,
  ListRow,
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
  Project,
  ProjectForgotten,
  Status,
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
}

/** An older recent entry has only the team's name: it counts when exactly one of the person's teams has it. */
function teamByName(s: Status, name: string | null | undefined): string | null {
  const teams = s.connection.teams.filter((t) => t.name === name)
  return teams.length === 1 ? teams[0].id : null
}

/**
 * The rows, in order: the project in use, the recent ones (newest first), then the other cloud projects of
 * this folder's repository; one per folder and cloud project, however many. An API key reaches one row.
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

type NeedKind = 'failed' | 'held' | 'agent' | 'check' | 'first'
/** What a row says when it has several: the worst first (failed, held, the agent, the check, the first deploy). */
const ORDER: Record<NeedKind, number> = { failed: 0, held: 1, agent: 2, check: 3, first: 4 }

/** Something only the person can do in one environment: what its row says, and the one action. */
type Need = {
  place: string
  env: string
  envName?: string | null
  kind: NeedKind
  tone: 'warn' | 'alert'
  word: string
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
): EnvLine {
  const list = e.list
  const need =
    needs.filter((n) => n.place === place.key && n.env === e.id).sort((a, b) => ORDER[a.kind] - ORDER[b.kind])[0] ??
    null
  const newest = list?.[0] ?? null
  const cloudGoing = newest && (newest.status === 'queued' || newest.status === 'in_progress') ? newest : null
  const going = local ? { cloud: null, local } : cloudGoing ? { cloud: cloudGoing, local: null } : null
  const serving = list?.find((d) => d.current) ?? null
  const base = { id: e.id, name: e.name, need, note, serving, last: newest, going, rank: need ? 0 : going ? 1 : 2 }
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
    return { ...base, tone: 'ok', word: serving ? `Live #${serving.number}` : 'Live', detail }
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
  /** A phone: its card has no foot, so the team is in the card's head. */
  narrow: boolean
}

/** A project whose read failed: `held` when its rows still show an earlier answer. */
type Failure = { message: string; held: boolean; name: string }

/** One project: its name, folder and team, then a row per environment (or one line saying why there are none). */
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
  const target = { path: place.path, cloud_project_id: place.cp }
  // iii cloud's own page for the team: where the project's Settings are, for the part Remove leaves.
  const consoleHome = deletionsUrl(status, status.connection.teams.find((t) => t.id === team)?.slug)?.replace(
    /\/deletions$/,
    '',
  )
  // The project in use too, once it has a workspace (then it is on this machine): it may be the only one.
  const remove =
    (place.recent || (place.current && !!p?.workspace)) && place.cp ? (
      <>
        <Button
          size="sm"
          variant="ghost"
          className="iii-cloud-home-remove"
          aria-label={`Remove ${name} in ${tilde(place.path)} from this machine`}
          aria-busy={!!removing.busy || undefined}
          disabled={!!switching || !!removing.busy}
          onClick={async () => {
            const a = await removing.call<ProjectForgotten>('forget', 'iii-cloud::project::forget', target)
            if (a) setAsked(a)
          }}
        >
          Remove
        </Button>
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
      </>
    ) : null
  // Only an Owner or Admin can add an environment: say why it can't be done, rather than offer a button that fails.
  const cannotAdd = !!role && !/^(owner|admin)$/i.test(role)
  const listedEnv = listed?.some((e) => e.id === place.env) ? place.env : null
  // The project in use opens where it is; another is taken up with project::use, on the environment asked for.
  const openAt = (envId: string | null, envName?: string | null) =>
    place.current
      ? go(p?.workspace ? { at: 'env', env: envId ?? '' } : { at: 'setup' })
      : open(place.key, name, openPayload(place, envId), envName ?? place.envName)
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
  // The project's one line when it has no rows to show: deleted, signed out, unknown or still read.
  // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
  const message = (word: ReactNode, detail: ReactNode, action: ReactNode, envName?: string | null) => (
    <div role="row" className="iii-cloud-home-row iii-cloud-home-msg">
      <span role="cell" className="iii-cloud-home-env">
        {envName ?? ''}
      </span>
      <span role="cell" className="iii-cloud-home-now">
        {word}
        {detail ? <span className="iii-cloud-desc">{detail}</span> : null}
      </span>
      <span role="cell" className="iii-cloud-home-last">
        {action}
      </span>
    </div>
  )
  // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
  let body: ReactNode
  if (place.missing) {
    // A phone's card has no foot: Remove is the row's own action there.
    body = message(
      null,
      `Folder not found at ${tilde(place.path)}: moved or deleted`,
      narrow ? remove : null,
      place.envName,
    )
  } else if (notInTeam) {
    const team = place.teamName ?? 'that team'
    body = message(
      null,
      `Not in team ${team} with this account. Ask an Owner of ${team} to add you, or switch account.`,
      <Button size="sm" variant="secondary" disabled={!!removing.busy} onClick={switchAccount}>
        Switch account
      </Button>,
      place.envName,
    )
  } else if (gone) {
    const rec = deletions.data?.deletions.find((d) => d.kind === 'project' && d.project?.id === place.cp)
    body = message(
      <span className="iii-cloud-home-word">
        <Dot tone="ghost" />
        Deleted
      </span>,
      rec?.restorable && rec.restorable_until
        ? `restorable until ${shortDate(rec.restorable_until)}`
        : 'deleted in iii cloud',
      cloud ? <LinkButton href={cloud}>Open in iii cloud</LinkButton> : null,
    )
  } else if (offline) body = message(null, "Sign in to see what's live", openButton, place.envName ?? env?.name)
  // Only the folder and the names are known: say what exists, and how to see the rest.
  else if (!team) body = message(null, "Open it to see what's live", openButton, place.envName)
  else if (readError) body = message(null, "What is live isn't known yet", openButton, env?.name)
  else if (listed && !listed.length && cannotAdd)
    body = message(
      null,
      `No environment yet. Adding one takes an Owner or Admin of the team; you are ${roleLabel(role)}.`,
      null,
    )
  else if (listed && !listed.length)
    body = message(
      null,
      'No environment yet',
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
      </Button>,
    )
  else if (!lines) body = message(<Skeleton className="iii-cloud-skeleton-row" />, null, openButton)
  else
    body = lines.map((l) => {
      // One line, as iii cloud's compact list: the name, the state in ink, then what to know in faint. The state always
      // leads; what waits on the person comes after it.
      const need = l.need
      let meta: ReactNode = null
      let metaText = ''
      if (need) metaText = needText(need)
      else if (l.going) {
        const since = Date.parse((l.going.cloud ?? l.going.local)?.created_at ?? '')
        // What runs now (the stage going on), and for how long.
        const parts = l.going.cloud ? barPartsOfCloud(l.going.cloud, {}, now) : barParts(l.going.local!, {}, now)
        const doing = doingOfGroup(parts.find((x) => x.state === 'run')?.key ?? '')
        metaText = [doing?.toLowerCase(), `${minutesLabel(ticking - since)} so far`].filter(Boolean).join(' · ')
      } else if (l.note) metaText = l.note
      else if (l.serving && l.word.startsWith('Live'))
        meta = (
          <>
            <Mono>{sha7(l.serving.commit.sha)}</Mono>
            {` · ${when(l.serving.created_at)}`}
          </>
        )
      else metaText = l.detail ?? ''
      if (l.serving && l.word.startsWith('Live') && !need && !l.going && !l.note)
        metaText = `${sha7(l.serving.commit.sha)} · ${when(l.serving.created_at)}`
      const here = `${rid}-${l.id}`
      const dis = need ? need.off : !!switching || (!place.current && locked)
      const why = dis && lockedWhy
      // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
      return (
        <div
          key={l.id}
          role="row"
          className="iii-cloud-home-row"
          data-tone={need?.tone}
          data-more={need || l.note || l.going ? '' : undefined}
        >
          <span role="cell" className="iii-cloud-home-env">
            {l.word ? <Dot tone={l.tone} /> : null}
            {/* The whole row is this button: it goes where the row's need is, else it opens the environment. */}
            <button
              type="button"
              className="iii-cloud-home-open"
              aria-label={`Open ${name} · ${l.name}${need ? ` (${need.goes})` : ''}`}
              aria-describedby={`${here}-now ${here}-last${why ? ` ${rid}-why` : ''}`}
              title={why ? LOCKED_WHY : l.name}
              disabled={dis && !switching}
              aria-disabled={(dis && !!switching) || undefined}
              onClick={dis ? undefined : need ? need.onClick : () => openAt(l.id, l.name)}
            >
              {l.name}
            </button>
          </span>
          <span role="cell" id={`${here}-now`} className="iii-cloud-home-now">
            {l.word || <Skeleton className="iii-cloud-skeleton-row" />}
          </span>
          <span role="cell" id={`${here}-last`} className="iii-cloud-home-last" title={metaText || undefined}>
            {meta ?? metaText}
            {asOf}
          </span>
          <ChevronRight className="iii-cloud-chev" aria-hidden />
        </div>
      )
      // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
    })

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
  // The repository only when the name doesn't already say it; the team only with more than one.
  const repoName = place.repository.split('/').pop()
  const showRepo = place.repository !== name && repoName !== name
  const foot = [manyTeams && place.teamName ? `team ${place.teamName}` : null, roleLabel(role)]
    .filter(Boolean)
    .join(' · ')
  // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
  return (
    <div role="rowgroup" aria-label={name} className="iii-cloud-home-group" data-held={failedHeld || undefined}>
      {readers}
      {lockedWhy ? (
        <span id={`${rid}-why`} hidden>
          {LOCKED_WHY}
        </span>
      ) : null}
      {/* The card's head, as iii cloud's project cards: the mark, the name over its folder. */}
      <div role="row" className="iii-cloud-home-project">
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
        {removing.error ? (
          <span role="alert" className="iii-cloud-desc">
            {plainMessage(removing.error)}
          </span>
        ) : null}
      </div>
      {/* The rows share their columns (subgrid): the states and what follows line up. */}
      <div className="iii-cloud-home-rows">{body}</div>
      {/* The foot: where the code lives and whose it is, and Remove. */}
      <div className="iii-cloud-home-foot">
        {showRepo ? (
          <span className="iii-cloud-home-repo">
            <FolderGit2 aria-hidden />
            <span>{place.repository}</span>
          </span>
        ) : null}
        {foot ? <span>{foot}</span> : null}
        {place.missing && narrow ? null : remove}
      </div>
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
          <span className="iii-cloud-grow">{`Signed in as ${whoIs(status)}`}</span>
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
  const { s, values, places, snaps, go, to, offline, now, mini, opening } = c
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
          detail: `Your agent asks: ${a.question ?? 'it has a question in its chat'}`,
          age: heard ? `asked ${agoWords(heard, now)}` : null,
          goes: "your agent's chat",
          label: a.chat_unsupported ? 'Open' : 'Answer',
          onClick: press(chat),
        })
      else if (a.state === 'done' && (listed.has(a.handoff_id) || handoffPr(s)?.state === 'OPEN')) {
        const mineDone = a.handoff_id === s.agent?.handoff_id
        const pr = mineDone ? handoffPr(s) : null
        // The worker says the pull request is open (`pr_open`) only where it can read it: the selected environment's.
        // Another project's done hand-off is only known to have finished.
        if (a.pr_open || (mineDone && pr?.state === 'OPEN'))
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
        label: link ? 'Open in iii cloud' : 'Open',
        onClick: link ? inCloud(link) : () => to(pl, id, openDeploy(m.deploy)),
      })
    }
    for (const e of snaps[pl.key]?.envs ?? []) {
      const newest = e.list?.[0]
      if (!newest) continue
      const chip = chipOf(e.list, null)?.word
      const page = gone ? pageOf(pl) : null
      if (gone && !page) continue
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
          onClick: page ? inCloud(page) : () => to(pl, e.id, { at: 'env', env: e.id, deploy: newest.id }),
        })
      } else if (
        newest.status === 'needs_action' &&
        !out.some((n) => n.place === pl.key && n.env === e.id && n.kind === 'held')
      ) {
        // Only iii cloud's list knows it: the Overview never mentions it, so the row opens its page in iii cloud.
        const url = page ?? (pl.current ? envPageUrl(s, `deployments/${newest.number}`, e.name) : null)
        add(e.id, {
          kind: 'held',
          tone: e.production ? 'alert' : 'warn',
          word: 'Needs you',
          n: newest.number,
          detail: `iii cloud holds #${newest.number}: ${url ? 'open it in iii cloud' : 'open it'} to see what it needs.`,
          age: `since ${clock(newest.created_at)}`,
          at: newest.created_at,
          goes: url ? 'iii cloud' : 'the environment',
          label: url ? 'Open in iii cloud' : 'Open',
          onClick: url
            ? () => void window.open(url, '_blank', 'noopener,noreferrer')
            : () => to(pl, e.id, { at: 'env', env: e.id }),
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

/** The projects on this machine: one table, a row per environment; on a phone the rows stack. */
export function StartArea({ host, status, go, narrow, route }: AreaProps<RouteAt<'start'>>) {
  const locked = useLocked(host, status)
  const { switching, error, setError, switchTo, dialog } = useOpening(host, status, go)
  const acct = useAccount(host, status)
  const [tried, setTried] = useState('')
  const [failures, setFailures] = useState<Record<string, Failure>>({})
  const [retry, setRetry] = useState(0)
  const [poll, setPoll] = useState(0)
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
  // Cards and needs keep the order of `placesOf` until every read has answered or failed, then are ranked once.
  const settled = reading.length === 0
  const built = needsYou({
    s: status,
    values: values.data,
    places,
    snaps,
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
    .slice(0, 6)
  // What needs the person first, then what deploys; otherwise the order of `placesOf`.
  const rank = (pl: Place) => Math.min(2, ...(lines[pl.key] ?? []).map((l) => l.rank))
  const ordered = settled ? [...places].sort((a, b) => rank(a) - rank(b)) : places
  const manyTeams = status.connection.teams.length > 1
  const roleOf = (pl: Place) => status.connection.teams.find((t) => t.id === (pl.teamId ?? key?.team_id))?.role ?? null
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
    />
  ))
  const add = (size: 'sm' | 'lg', variant: 'primary' | 'secondary') => (
    <Button size={size} variant={variant} className="iii-cloud-start-add" onClick={() => go(addRoute)}>
      <Plus aria-hidden />
      Add a project
    </Button>
  )
  // Not drawn signed out: the account's notice says what is wrong, and the rows are not read.
  const refreshError = offline ? null : status.refresh_error
  // The environments are counted once every project is read, and none failed: not a number of what is still on its way.
  const count = (w: string) => all.filter((l) => l.word.startsWith(w)).length
  const live = count('Live')
  // How the environments are, from the row states; the count is left out while a read is out or failed.
  const envCount = (() => {
    if (!all.length || !settled || failed.length || refreshError) return null
    if (live === all.length) return live === 1 ? '1 environment live' : `All ${live} environments live`
    const rest = [
      ['held', count('Held')],
      ['failed', count('Failed')],
      ['deploying', count('Deploying')],
      ['not deployed', count('Not deployed')],
    ].filter(([, n]) => n)
    const of = `${live} of ${all.length} ${rest.length > 1 ? '' : 'environments '}live`
    return [of, ...rest.map(([w, n]) => `${n} ${w}`)].join(' · ')
  })()
  // What needs the person, each a button to it: beside the cards, first on a phone. Calm says so, once it is known.
  const needsPanel =
    needs.length || reading.length ? (
      <Panel className="iii-cloud-panel iii-cloud-start-needs" role="region" aria-label="Needs you">
        <PanelHeader className="iii-cloud-panel-head iii-cloud-needs-head">
          <h3 className="iii-cloud-panel-title">Needs you</h3>
          {needs.length ? <span className="iii-cloud-start-badge">{needs.length}</span> : null}
          {reading.length ? (
            <span className="iii-cloud-desc iii-cloud-needs-reading">{`Reading ${plural(reading.length, 'more project')}…`}</span>
          ) : null}
        </PanelHeader>
        {needs.length ? (
          <div className="iii-cloud-listrows">
            {needs.map((n) => (
              <ListRow
                key={`${n.place}/${n.env}/${n.label}/${n.kind}/${n.n ?? ''}`}
                lead={<Dot tone={n.tone} />}
                name={
                  <>
                    {whereOf(n)}
                    {/* The age leads: the sentence under it may be clamped. */}
                    {n.age ? <span className="iii-cloud-desc iii-cloud-needs-age">{` · ${n.age}`}</span> : null}
                  </>
                }
                sub={`${n.word === 'Needs you' ? '' : `${n.word}. `}${n.detail}`}
                subTitle={needText(n)}
                end={<span className="iii-cloud-listrow-act">{n.label}</span>}
                disabled={n.off && !switching}
                pending={n.off && !!switching}
                onClick={n.onClick}
              />
            ))}
          </div>
        ) : null}
      </Panel>
    ) : places.length && !offline && settled && !failed.length && !refreshError ? (
      <p className="iii-cloud-start-calm iii-cloud-start-needs">
        <Dot tone="ok" />
        {`Nothing needs you${live ? ` · ${plural(live, 'environment')} live` : ''}`}
      </p>
    ) : null
  // Signed in, the account sits beside the projects, as iii cloud's team column; otherwise it leads the page.
  const accountAside = status.connection.status === 'connected' && places.length > 0
  const accountProps = { host, status, acct, projects: places.length }
  const showing = refreshError && status.refreshed_at ? ` Showing what was read at ${clock(status.refreshed_at)}.` : ''
  const recentRows = (
    <ul className="iii-cloud-listrows iii-cloud-start-recent">
      {recent.map(({ d, pl, envId, at }) => {
        const st = deployState(d)
        const first = d.commit.message?.split('\n')[0]
        return (
          <li key={d.id}>
            <ListRow
              lead={<Dot tone={st.tone} />}
              name={`#${d.number} · ${at}`}
              sub={[st.label, clock(d.created_at), first].filter(Boolean).join(' · ')}
              disabled={!switching && !pl.current && (offline || locked)}
              pending={!!switching}
              onClick={() => to(pl, envId, { at: 'env', env: envId, deploy: d.id })}
            />
          </li>
        )
      })}
    </ul>
  )
  // Home's other tabs (the frame's scope tabs) show one panel each, with what the Projects tab already holds.
  const tab = route.tab ?? 'projects'
  if (tab !== 'projects') {
    const recentPanel = recent.length ? (
      <Panel className="iii-cloud-panel" role="region" aria-label="Recent deployments">
        <PanelHeader className="iii-cloud-panel-head">
          <h3 className="iii-cloud-panel-title">Recent deployments</h3>
        </PanelHeader>
        {recentRows}
      </Panel>
    ) : (
      <EmptyState
        compact
        icon={Cloud}
        title="No deployments yet"
        description="The newest deployment of every environment shows here."
      />
    )
    return (
      <PageMain className="iii-cloud-main">
        <div className="iii-cloud-body iii-cloud-place iii-cloud-scroll iii-cloud-start">
          {/* The rows read each project; their answers are what Needs you and Deployments are made of, so they stay mounted. */}
          <div hidden>{rows}</div>
          <StaleNotice host={host} status={status} home />
          <h2 className="iii-cloud-start-title" tabIndex={-1}>
            {tab === 'needs' ? 'Needs you' : tab === 'deployments' ? 'Deployments' : 'Account'}
          </h2>
          {error ? (
            <Notice
              variant="alert"
              headline={`Couldn't open ${tried || 'the project'}`}
              detail={[plainMessage(error), plainDetail(error)].filter(Boolean).join(' ')}
            />
          ) : null}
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
            recentPanel
          ) : (
            <Panel className="iii-cloud-panel" role="region" aria-label="Signed in">
              <PanelHeader className="iii-cloud-panel-head">
                <h3 className="iii-cloud-panel-title">Account</h3>
              </PanelHeader>
              <Account {...accountProps} />
            </Panel>
          )}
        </div>
        {dialog}
        {acct.dialog}
      </PageMain>
    )
  }
  // Laid out as iii cloud's Projects page: the title with its count and Add, the cards, a column beside them.
  return (
    <PageMain className="iii-cloud-main">
      <Toolbar
        aria-label="Projects"
        className="iii-cloud-envhead iii-cloud-start-head"
        end={narrow || !canAdd || !places.length ? null : add('sm', 'primary')}
      >
        <div className="iii-cloud-start-titles">
          <span className="iii-cloud-start-titlerow">
            {/* The place's heading: where focus goes when a notice it was in goes away. */}
            <h2 className="iii-cloud-start-title" tabIndex={-1}>
              Projects
            </h2>
            {places.length ? <span className="iii-cloud-start-count">{places.length}</span> : null}
          </span>
          {envCount ? <span className="iii-cloud-desc">{envCount}</span> : null}
        </div>
      </Toolbar>
      <div className="iii-cloud-body iii-cloud-place iii-cloud-scroll iii-cloud-start">
        <StaleNotice host={host} status={status} home />
        <ResetNotice host={host} status={status} />
        {accountAside ? null : <Account {...accountProps} />}
        {error ? (
          <Notice
            variant="alert"
            headline={`Couldn't open ${tried || 'the project'}`}
            detail={[plainMessage(error), plainDetail(error)].filter(Boolean).join(' ')}
            action={
              <Button size="sm" variant="secondary" onClick={() => setError(null)}>
                Dismiss
              </Button>
            }
          />
        ) : null}
        {failed.length || refreshError ? (
          <Notice
            variant="warn"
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
          <div
            className="iii-cloud-start-cols"
            data-solo={!needsPanel && !recent.length && !accountAside ? '' : undefined}
            data-needs={needsPanel ? '' : undefined}
          >
            {/* Needs you comes first in the page, then the cards; the columns place them (a phone: in this order). */}
            {needsPanel}
            <div className="iii-cloud-home">
              {/* One card per project (iii cloud's project cards), its environments as rows inside; the way to the
                  next project takes the next cell. */}
              {/* biome-ignore lint/a11y/useSemanticElements: the cards keep the table's rows and cells; native table elements would change their layout */}
              <div
                role="table"
                aria-label="Projects on this machine"
                aria-busy={!settled || undefined}
                className="iii-cloud-home-cards"
                data-opening={switching ? '' : undefined}
              >
                {rows}
                {canAdd && !narrow ? (
                  <button type="button" className="iii-cloud-home-addtile" onClick={() => go(addRoute)}>
                    <span className="iii-cloud-home-addicon">
                      <Plus aria-hidden />
                    </span>
                    <span className="iii-cloud-listrow-text">
                      <span className="iii-cloud-listrow-name">Add a project</span>
                      <span className="iii-cloud-desc">Put another folder of this machine on iii cloud.</span>
                    </span>
                  </button>
                ) : null}
              </div>
              {narrow && canAdd ? <div className="iii-cloud-start-adds">{add('lg', 'secondary')}</div> : null}
            </div>
            {recent.length || accountAside ? (
              <aside className="iii-cloud-start-aside" aria-label="This machine">
                {accountAside ? (
                  <Panel className="iii-cloud-panel" role="region" aria-label="Signed in">
                    <PanelHeader className="iii-cloud-panel-head">
                      <h3 className="iii-cloud-panel-title">Account</h3>
                    </PanelHeader>
                    <Account {...accountProps} />
                  </Panel>
                ) : null}
                {recent.length ? (
                  <Panel className="iii-cloud-panel" role="region" aria-label="Recent deployments">
                    <PanelHeader className="iii-cloud-panel-head">
                      <h3 className="iii-cloud-panel-title">Recent deployments</h3>
                      <a
                        className="iii-cloud-start-headlink"
                        href={status.connection.cloud_url}
                        target="_blank"
                        rel="noreferrer"
                      >
                        iii cloud
                        <ExternalLink aria-hidden />
                        <NewTabHint />
                      </a>
                    </PanelHeader>
                    {recentRows}
                  </Panel>
                ) : null}
              </aside>
            ) : null}
          </div>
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
