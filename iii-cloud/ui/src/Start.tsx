// Projects: the projects on this machine, one "Open" for each, and the one way to add. Every read is a GET
// through `iii-cloud::api`. The pill is the state of the project's environment.

import type { Host } from '@iii-dev/console-ui'
import { Button, Chip, EmptyState, List, ListItem, PageMain, Skeleton } from '@iii-dev/console-ui'
import { Cloud, User } from 'lucide-react'
import { Fragment, type ReactNode, useCallback, useEffect, useMemo, useState } from 'react'
import { useCloud } from './api'
import { ConnectView } from './ConnectView'
import { barOf, typicalStages } from './homeBars'
import { useActions, useLocked } from './hub'
import {
  DOING,
  deletionsUrl,
  deployOrigin,
  deployState,
  liveOf,
  minutesLabel,
  needsAction,
  openProblems,
  plainDetail,
  plainMessage,
  plural,
  sha7,
  shortDate,
  stageRows,
  type Tone,
  tilde,
  whatWaits,
  when,
} from './model'
import {
  Dot,
  ErrorPanel,
  Fresh,
  LinkButton,
  Mono,
  moving,
  Notice,
  PathBar,
  SectionCard,
  Spinner,
  StaleNotice,
  StatePill,
  useNow,
  useSwitch,
} from './parts'
import { type AreaProps, pathOf, type Route, type RouteAt } from './route'
import { barScale, StageBar } from './StageBar'
import type { CloudDeployment, Deploy, DeploymentList, Status } from './types'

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
}

const MAX = 9

/** An older recent entry has only the team's name: it counts when exactly one of the person's teams has it. */
function teamByName(s: Status, name: string | null | undefined): string | null {
  const teams = s.connection.teams.filter((t) => t.name === name)
  return teams.length === 1 ? teams[0].id : null
}

/**
 * The rows, in order: the project in use, the recent ones (newest first), then the other cloud projects of
 * this folder's repository; one per folder and cloud project, at most nine. An API key reaches one row.
 */
/** What a canvas stage is doing, for a running row's line ("starting the workers"). */
const DOING_GROUP: Record<string, string | undefined> = {
  plan: DOING.validation,
  build: DOING.build,
  data: DOING.config_secrets,
  workers: DOING.workers,
  routes: DOING.routes_tls,
}

export function placesOf(s: Status): Place[] {
  const p = s.project
  const out: Place[] = []
  const add = (x: Omit<Place, 'key'>) => {
    const key = `${x.path}:${x.cp ?? ''}`
    if (out.length < MAX && !out.some((o) => o.key === key)) out.push({ ...x, key })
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
    })
  }
  return out
}

export type CloudEnv = { id: string; name: string; production: boolean; status?: string }
type Deletions = {
  deletions: { kind: string; project?: { id: string } | null; restorable: boolean; restorable_until: string | null }[]
}

/** What the environment serves or is doing, from its first page of deployments: "dev · serves 9c04e7f · deployment #6 · 14:34". The sha is mono. */
function liveLine(env: string, list: DeploymentList['deployments'], notServed: number): ReactNode {
  const newest = list[0]
  const current = list.find((d) => d.current)
  const fresh = newest && newest !== current ? newest : null
  const parts: ReactNode[] = [env]
  if (fresh && (fresh.status === 'queued' || fresh.status === 'in_progress'))
    parts.push(`deployment #${fresh.number} is running`)
  else if (fresh?.status === 'needs_action') parts.push(`deployment #${fresh.number} needs your action`)
  else if (fresh?.status === 'failed') {
    parts.push(`deployment #${fresh.number} failed`)
    if (current) parts.push(`still serves #${current.number}`)
  } else if (current) {
    parts.push(
      <>
        serves <Mono>{sha7(current.commit.sha)}</Mono>
      </>,
      `deployment #${current.number}`,
      when(current.finished_at ?? current.created_at),
    )
    if (notServed)
      parts.push(`${plural(notServed, 'commit')} in your folder ${notServed === 1 ? "isn't" : "aren't"} on ${env}`)
  } else parts.push('not deployed yet')
  return parts.map((x, i) => (
    <Fragment key={i}>
      {i ? ' · ' : null}
      {x}
    </Fragment>
  ))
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
    : envs.data?.environments.filter((e) => e.status !== 'deleting')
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
  envs: { id: string; name: string; production: boolean; list: CloudDeployment[] | null }[]
}

/** Reads one more environment of a row and says what it read; draws nothing. */
function EnvFeed({
  host,
  status,
  team,
  envId,
  onRead,
}: {
  host: Host
  status: Status
  team: string
  envId: string
  onRead: (id: string, list: DeploymentList | null) => void
}) {
  const c = useCloud<DeploymentList>(host, status, null, `/teams/${team}/environments/${envId}/deployments`)
  useEffect(() => onRead(envId, c.data), [envId, c.data, onRead])
  return null
}

/** The environment's state as the pill says it: the shared words, with "Needs you" and "Not deployed yet". */
function pillOf(live: ReturnType<typeof liveOf>): { label: string; tone: Tone } | null {
  if (!live) return null
  if (live.label === 'Nothing live yet') return { label: 'Not deployed yet', tone: 'ghost' }
  if (live.label === 'Last deployment failed') return { label: 'Failed', tone: 'alert' }
  if (live.label === 'Needs your action') return { label: 'Needs you', tone: 'warn' }
  return { label: live.label, tone: live.tone }
}

const VERBS: Record<string, string> = {
  plan: 'is planning',
  build: 'is building',
  data: 'is setting up the database and secrets',
  workers: 'is starting the workers',
  routes: 'is setting the address',
}
/** "is starting the workers": what a running deployment is doing, from its stage going; else "is running". */
function runningVerb(d: Deploy): string {
  return VERBS[stageRows(d).find((r) => r.tone === 'live')?.key ?? ''] ?? 'is running'
}

/** What waits on the person in the project in use, for its row: the check's values, and what the agent does meanwhile. */
function rowWaits(s: Status): string[] {
  const values = s.secrets.filter((r) => r.state === 'waiting').length
  const fixing = s.agent?.state === 'working' ? openProblems(s).length : 0
  const check = values
    ? `the check needs ${plural(values, 'value')} from you${fixing ? `, and your agent is fixing ${plural(fixing, 'problem')}` : ''}`
    : null
  return whatWaits(s)
    .map((w) => (/secrets? (is|are) waiting/.test(w) ? check : w))
    .filter((w): w is string => !!w)
}

type RowProps = {
  host: Host
  status: Status
  place: Place
  narrow: boolean
  /** Not signed in: no reads, no live state, and nothing to open that is not in use. */
  offline: boolean
  locked: boolean
  switching: string | null
  go: (r: Route) => void
  open: (key: string, name: string, payload: Record<string, unknown>, envName?: string | null) => void
  /** The row's read failed (the message) or works again (null): the list says it once. */
  report: (key: string, failure: string | null) => void
  /** Moves when the person presses "Try again" on the list. */
  retry: number
  /** The row's environments and their deployments, for the list's "Needs you" and "Latest deploys" (null: gone). */
  feed: (key: string, snapshot: Snapshot | null) => void
}

function PlaceRow({
  host,
  status,
  place,
  narrow,
  offline,
  locked,
  switching,
  go,
  open,
  report,
  retry,
  feed,
}: RowProps) {
  const key = status.connection.api_key
  const p = status.project
  const { team, envs, listed, env, deploys } = usePlaceRead(host, status, place, offline)
  const gone =
    (!place.current && envs.error?.status === 404) ||
    (place.current && !!status.problems?.some((x) => x.code === 'PROJECT_DELETED'))
  const deletions = useCloud<Deletions>(host, status, null, gone && team ? `/teams/${team}/deletions` : null)
  const list = deploys.data?.deployments
  const live = liveOf(list, deploys.data?.next_cursor)
  // A read that failed over an answer we still hold keeps the answer; the list's notice says the rest.
  const readError = deploys.data ? null : ((envs.error && !gone ? envs.error : deploys.error) ?? null)
  const failure = readError ? readError.message : null
  const rowKey = place.key
  const refetchEnvs = envs.refetch
  const refetchDeploys = deploys.refetch
  useEffect(() => {
    report(rowKey, failure)
    return () => report(rowKey, null)
  }, [report, rowKey, failure])
  // The row's other environments (an API key reaches one): each is read once, for its chip and the latest deploys.
  const [more, setMore] = useState<Record<string, DeploymentList | null>>({})
  const onMore = useCallback(
    (id: string, l: DeploymentList | null) => setMore((m) => (m[id] === l ? m : { ...m, [id]: l })),
    [],
  )
  const others = key || offline || gone || !team ? [] : (listed ?? []).filter((e) => e.id !== env?.id)
  const chipEnvs = (listed ?? []).map((e) => ({
    id: e.id,
    name: e.name,
    production: e.production,
    list: e.id === env?.id ? (list ?? null) : (more[e.id]?.deployments ?? null),
    cursor: e.id === env?.id ? deploys.data?.next_cursor : more[e.id]?.next_cursor,
  }))
  const snapshot = useMemo<Snapshot | null>(
    () =>
      gone ? null : { place, envs: chipEnvs.map(({ id, name, production, list }) => ({ id, name, production, list })) },
    // chipEnvs, `place` and `listed` are rebuilt each render (a loop through `feed`): what they hold is what is listed here.
    [place.key, gone, place.current ? p?.environments : envs.data, env?.id, list, more],
  )
  useEffect(() => {
    feed(rowKey, snapshot)
    return () => feed(rowKey, null)
  }, [feed, rowKey, snapshot])
  // Only a press of "Try again" reads again (the refetches change every render, so they are not listed).
  useEffect(() => {
    if (!retry) return
    refetchEnvs()
    refetchDeploys()
  }, [retry, refetchEnvs, refetchDeploys])
  // A deploy going on from this folder (any of its environments): the row says so.
  const ticking = useNow(15_000)
  const now = status.refreshed_at ? Date.parse(status.refreshed_at) || ticking : ticking
  const going = moving(status).find(
    (m) =>
      !needsAction(m.deploy) &&
      (place.current ? !m.other : m.path === place.path && (!place.cp || m.cloudProject === place.cp)),
  )
  const run = going?.deploy
  // A deployment iii cloud holds for approval, named in the row: the selected environment's of the project in use
  // is in `whatWaits`; any other environment's, and another project's, is named here.
  const held = moving(status).find(
    (m) =>
      needsAction(m.deploy) &&
      (place.current
        ? !m.other && m.deploy.environment_id !== p?.environment?.id
        : m.path === place.path && (!place.cp || m.cloudProject === place.cp)),
  )
  const waits = place.current
    ? [...rowWaits(status), ...(held ? ['a held deployment'] : [])]
    : held
      ? ['a held deployment']
      : []

  let line1: ReactNode
  if (gone) {
    const rec = deletions.data?.deletions.find((d) => d.kind === 'project' && d.project?.id === place.cp)
    line1 =
      rec?.restorable && rec.restorable_until
        ? `restorable until ${shortDate(rec.restorable_until)}`
        : 'deleted in iii cloud'
  } else if (held && !going) {
    line1 = `${held.env ?? env?.name ?? 'deploying'} · deployment #${held.deploy.number} needs your action`
  } else if (going && run) {
    line1 = `${going.env ?? env?.name ?? 'deploying'} · deployment #${run.number} ${runningVerb(run)} · ${minutesLabel(now - Date.parse(run.created_at))} so far${held ? ` · ${held.env ?? 'another environment'} deployment #${held.deploy.number} needs your action` : ''}${waits
      .filter((w) => w !== 'a held deployment')
      .map((w) => ` · ${w}`)
      .join('')}`
  } else if (offline) line1 = "Sign in to see what's live"
  // Only the folder and the names are known: say what exists, and how to see the rest.
  else if (!team) line1 = place.envName ? `${place.envName} · open it to see what's live` : "Open it to see what's live"
  else if (readError) line1 = <span className="iii-cloud-faint">What is live isn't known yet</span>
  else if (env && list) {
    const notServed = place.current ? (p?.checkout.not_served?.length ?? 0) : 0
    line1 = liveLine(env.name, list, notServed)
    if (waits.length)
      line1 = (
        <>
          {line1} · {waits.join(', ')}
        </>
      )
  } else if (listed && !env) line1 = 'no environment yet'
  else line1 = <Skeleton className="iii-cloud-skeleton-row" />

  const teamWord = place.teamName ? ` · team ${place.teamName}` : ''
  // One chip per environment with what it is doing; the selected environment of the project in use also says what
  // waits on the person here, and a pull request that would deploy it.
  const chips = gone
    ? null
    : chipEnvs.map((e) => {
        const here = place.current && e.id === env?.id
        const pr = here && status.pr?.state === 'OPEN' ? status.pr : null
        const c = chipOf(e.list, e.cursor, here && waits.length > 0)
        const word = pr && c?.word === 'not deployed' ? `waiting for PR #${pr.number}` : c?.word
        return (
          <Chip key={e.id} className="iii-cloud-start-chip">
            <Dot tone={c?.tone ?? 'ghost'} />
            <b>{e.name}</b>
            {word ? <span className="iii-cloud-start-chipword">{word}</span> : null}
          </Chip>
        )
      })
  const line2 = (
    <span className="iii-cloud-start-meta">
      {chips?.length ? <span className="iii-cloud-start-chips">{chips}</span> : null}
      <span className="iii-cloud-start-path">
        <Mono>{tilde(place.path)}</Mono>
        {teamWord}
      </span>
    </span>
  )
  const name = key ? place.repository : place.name
  const state = gone
    ? { label: 'Deleted', tone: 'ghost' as const }
    : waits.length
      ? { label: 'Needs you', tone: 'warn' as const }
      : run
        ? { label: 'Deploying', tone: 'live' as const }
        : offline
          ? null
          : pillOf(live)
  const pill = state ? <StatePill state={state} /> : null
  const mine = switching === place.key
  const listedEnv = listed?.some((e) => e.id === place.env) ? place.env : null
  const doOpen = () =>
    place.current
      ? go(p?.workspace ? { at: 'env', env: '' } : { at: 'setup' })
      : open(
          place.key,
          name,
          {
            path: place.path,
            ...(place.cp ? { cloud_project_id: place.cp } : {}),
            ...(listedEnv ? { environment_id: listedEnv } : {}),
            mode: place.mode,
          },
          place.envName,
        )
  const cloud = deletionsUrl(status, status.connection.teams.find((t) => t.id === team)?.slug)
  // Until iii cloud lists the row's environments, Open can't tell which one to ask for.
  const reading = !place.current && envs.loading && !envs.data && !envs.error
  const off = !!switching || (!place.current && (offline || locked || reading))

  const label = (
    <span className="iii-cloud-row iii-cloud-start-name">
      <span className="iii-cloud-start-title">{name}</span>
      {pill}
    </span>
  )
  const description = (
    <span className="iii-cloud-start-lines">
      <span className="iii-cloud-start-state">{line1}</span>
      {line2}
    </span>
  )

  const readers = others.map((e) => (
    <EnvFeed key={e.id} host={host} status={status} team={team ?? ''} envId={e.id} onRead={onMore} />
  ))
  if (narrow && !gone) {
    // On a phone the whole row opens the project; the chip on the name's line says its state.
    return (
      <>
        {readers}
        <ListItem
          className="iii-cloud-start-row"
          aria-label={`Open ${name} in ${tilde(place.path)}`}
          aria-busy={reading || mine || undefined}
          disabled={off}
          label={label}
          description={description}
          onClick={doOpen}
        />
      </>
    )
  }
  return (
    <>
      {readers}
      <ListItem
        as="div"
        className="iii-cloud-start-row"
        label={label}
        description={description}
        trailing={
          gone ? (
            cloud ? (
              <LinkButton href={cloud}>Open in iii cloud</LinkButton>
            ) : undefined
          ) : (
            <Button
              size="sm"
              variant="secondary"
              aria-label={`Open ${name} in ${tilde(place.path)}`}
              aria-busy={reading || mine || undefined}
              disabled={off}
              onClick={doOpen}
            >
              {mine || reading ? <Spinner /> : null}
              Open
            </Button>
          )
        }
      />
    </>
  )
}

/** Who is signed in, and on which teams: the path bar's words. */
function whoIs(s: Status): string {
  const c = s.connection
  const who = c.user?.email ?? c.user?.name ?? 'you'
  return `${who}${c.teams.length ? ` · ${c.teams.length === 1 ? 'team' : 'teams'} ${c.teams.map((t) => t.name).join(', ')}` : ''}`
}

/** What is not in order with the account: a sign-in under way, signed out, expired, or an API key (one environment only). */
function Account({ host, status }: { host: Host; status: Status }) {
  const { busy, error, call } = useActions(host)
  const c = status.connection
  const signIn = (label: string, variant: 'primary' | 'secondary') => (
    <Button
      size="sm"
      variant={variant}
      disabled={busy === 'connect'}
      onClick={() => void call('connect', 'iii-cloud::connect', { method: 'browser' })}
    >
      {label}
    </Button>
  )
  if (c.status === 'waiting') return <ConnectView host={host} connection={c} />
  if (c.status !== 'connected') {
    const expired = c.status === 'expired'
    return (
      <>
        <Notice
          variant="warn"
          headline={expired ? 'Your sign-in to iii cloud expired' : 'Not signed in to iii cloud'}
          detail="Sign in to see what each project serves and to open them."
          action={expired ? signIn('Sign in again', 'primary') : signIn('Sign in with your browser', 'primary')}
        />
        {error ? <ErrorPanel error={error} /> : null}
      </>
    )
  }
  if (!c.api_key) return error ? <ErrorPanel error={error} /> : null
  return (
    <>
      <div className="iii-cloud-start-account">
        <span className="iii-cloud-grow">{`API key ${c.api_key.secret} · reaches one environment`}</span>
        {signIn('Sign in with your browser', 'secondary')}
      </div>
      {error ? <ErrorPanel error={error} /> : null}
    </>
  )
}

/** 3 min 40 s: the time a deployment took, in the board's words. */
const longTime = (ms: number) => {
  const sec = Math.round(ms / 1000)
  const min = Math.floor(sec / 60)
  return [min ? `${min} min` : null, sec % 60 || !min ? `${sec % 60} s` : null].filter(Boolean).join(' ')
}
const sentenceOf = (xs: string[]) => (xs.length > 1 ? `${xs.slice(0, -1).join(', ')} and ${xs.at(-1)}` : (xs[0] ?? ''))
export const nameOf = (s: Status, p: Place) => (s.connection.api_key ? p.repository : p.name)

/** What `project::use` is asked for to open `envId` of a place. */
export const openPayload = (place: Place, envId: string | null) => ({
  path: place.path,
  ...(place.cp ? { cloud_project_id: place.cp } : {}),
  ...(envId ? { environment_id: envId } : {}),
  mode: place.mode,
})

type Need = {
  key: string
  project: string
  tone: 'warn' | 'alert'
  title: string
  detail: string
  label: string
  off: boolean
  onClick: () => void
}

/**
 * What needs the person, project by project: values the check waits for, the agent's question, a deployment iii
 * cloud holds, and a deployment that failed over what served (from the deployments each row read). The project in use
 * is answered from the status; another project's can only be a held or a failed deployment.
 */
function needsYou(
  s: Status,
  places: Place[],
  snaps: Record<string, Snapshot>,
  go: (r: Route) => void,
  openAt: (place: Place, envId: string) => void,
  busy: boolean,
): Need[] {
  const out: Need[] = []
  const p = s.project
  const held = moving(s).filter((m) => needsAction(m.deploy))
  for (const pl of places) {
    const name = nameOf(s, pl)
    const off = !pl.current && busy
    const to = (envId: string, route: Route) => (pl.current ? go(route) : openAt(pl, envId))
    const add = (n: Omit<Need, 'key' | 'project' | 'off'>) =>
      out.push({ ...n, key: `${pl.key}:${out.length}`, project: name, off })
    if (pl.current && p?.environment) {
      const envId = p.environment.id
      const waiting = s.secrets.filter((r) => r.state === 'waiting').length
      if (waiting) {
        const fixing = s.agent?.state === 'working' ? openProblems(s).length : 0
        add({
          tone: 'warn',
          title: `The check on ${name} · ${p.environment.name} needs ${plural(waiting, 'value')} only you have`,
          detail: `${fixing ? `Your agent is fixing ${plural(fixing, 'problem')} meanwhile. ` : ''}Nothing deploys until you give ${waiting === 1 ? 'it' : 'them'}.`,
          label: 'Open the check',
          onClick: () => go({ at: 'deploy', env: envId }),
        })
      }
      if (s.agent?.state === 'waiting_for_you')
        add({
          tone: 'warn',
          title: `Your agent has a question in ${name} · ${p.environment.name}`,
          detail: s.agent.question ?? 'It keeps waiting until you answer.',
          label: 'Open',
          onClick: () => go({ at: 'env', env: envId }),
        })
    }
    for (const m of held.filter((m) =>
      pl.current ? !m.other : m.path === pl.path && (!pl.cp || m.cloudProject === pl.cp),
    ))
      add({
        tone: 'warn',
        title: `Deployment #${m.deploy.number} of ${name}${m.env ? ` · ${m.env}` : ''} needs your action`,
        detail: 'iii cloud holds it until you approve it.',
        label: 'Open',
        onClick: () => to(m.deploy.environment_id, { at: 'env', env: m.deploy.environment_id, deploy: m.deploy.id }),
      })
    for (const e of snaps[pl.key]?.envs ?? []) {
      const newest = e.list?.[0]
      if (!newest || chipOf(e.list, null)?.word !== 'failed') continue
      const serves = e.list?.find((d) => d.current)
      add({
        tone: 'alert',
        title: `Deployment #${newest.number} of ${name} · ${e.name} failed`,
        detail: serves ? `It still serves #${serves.number}.` : 'Nothing serves this environment yet.',
        label: pl.current ? 'See what failed' : 'Open',
        onClick: () => to(e.id, { at: 'env', env: e.id, deploy: newest.id }),
      })
    }
  }
  return out
}

/** The newest deployments across the projects' environments, each drawn to one scale. */
function latestDeploys(s: Status, snaps: Record<string, Snapshot>, now: number) {
  const all = Object.values(snaps).flatMap((sn) =>
    sn.envs.flatMap((e) => (e.list ?? []).map((d) => ({ name: `${nameOf(s, sn.place)} · ${e.name}`, d }))),
  )
  const typical = typicalStages(
    all.map((x) => x.d),
    now,
  )
  const top = [...all].sort((a, b) => Date.parse(b.d.created_at) - Date.parse(a.d.created_at)).slice(0, 5)
  const bars = top.map((x) => barOf(x.d, typical, now))
  const scaleMs = barScale(bars.map((b) => b.totalMs))
  const rows = top.map(({ name, d }, i) => {
    const running = d.status === 'queued' || d.status === 'in_progress'
    const st = deployState(d)
    const since = Date.parse(d.started_at ?? d.created_at)
    const stage = DOING_GROUP[bars[i].parts.find((x) => x.state === 'run')?.key ?? '']
    // `status.deploys` holds the selected environment's only: another one's origin is unknown, so only who started it.
    const o = deployOrigin(s, { id: d.id, type: d.type }, d)
    const origin = o.from === 'console' && !s.deploys.some((x) => x.id === d.id) ? o.by : o.origin
    const took = d.finished_at ? Date.parse(d.finished_at) - since : null
    return {
      key: d.id,
      tone: st.tone,
      name,
      number: d.number,
      time: when(d.created_at),
      parts: bars[i].parts,
      past: !running && !d.current,
      label: `${name} #${d.number}`,
      line: running
        ? `deploying · ${stage ? `${stage.toLowerCase()}, ` : ''}${minutesLabel(now - since)} so far`
        : [st.label.toLowerCase(), origin, took != null ? longTime(took) : null].filter(Boolean).join(' · '),
    }
  })
  return { rows, scaleMs }
}

const FOOTNOTE =
  "Opening a project doesn't stop the others. A check, a deploy and your agent keep going, and the project's row says what they are doing."
const FOOTNOTE_PHONE =
  'The whole row opens the project. A check, a deploy and your agent keep going on this machine, and the row says what they are doing.'

/** The projects on this machine: desktop one column, phone one row per project. */
export function StartArea({ host, status, route, go, narrow }: AreaProps<RouteAt<'start'>>) {
  const locked = useLocked(host, status)
  const { switching, error, switchTo, dialog } = useSwitch(host, status, go)
  const [tried, setTried] = useState('')
  const [failures, setFailures] = useState<Record<string, string>>({})
  const [retry, setRetry] = useState(0)
  const report = useCallback((k: string, failure: string | null) => {
    setFailures((f) => {
      if ((f[k] ?? null) === failure) return f
      const { [k]: _gone, ...rest } = f
      return failure ? { ...rest, [k]: failure } : rest
    })
  }, [])
  const [snaps, setSnaps] = useState<Record<string, Snapshot>>({})
  const feed = useCallback((k: string, snap: Snapshot | null) => {
    setSnaps((m) => {
      if (snap) return m[k] === snap ? m : { ...m, [k]: snap }
      const { [k]: _gone, ...rest } = m
      return k in m ? rest : m
    })
  }, [])
  // What is going on is drawn as of the last read ("as of 14:40"), not as of this second.
  const ticking = useNow(15_000)
  const now = status.refreshed_at ? Date.parse(status.refreshed_at) || ticking : ticking
  const failed = Object.values(failures)
  const places = placesOf(status)
  const key = status.connection.api_key
  const offline = status.connection.status !== 'connected'
  // Adding starts clean and keeps the project in use until the confirmation's button; with no project on this
  // machine at all, it is the first time.
  const addRoute: Route =
    status.project?.workspace || places.length ? { at: 'setup', adding: true } : { at: 'setup', step: 'confirm' }
  const open: RowProps['open'] = (k, name, payload, envName) => {
    setTried(name)
    switchTo(k, name, payload, envName)
  }
  const rows = places.map((p) => (
    <PlaceRow
      key={p.key}
      host={host}
      status={status}
      place={p}
      narrow={narrow}
      offline={offline}
      locked={locked}
      switching={switching}
      go={go}
      open={open}
      report={report}
      retry={retry}
      feed={feed}
    />
  ))
  const needs = offline
    ? []
    : needsYou(
        status,
        places,
        snaps,
        go,
        (pl, envId) => open(pl.key, nameOf(status, pl), openPayload(pl, envId), null),
        !!switching || locked,
      )
  const names = [...new Set(needs.map((n) => n.project))]
  const latest = latestDeploys(status, snaps, now)
  const list = (
    <List aria-label="Projects on this machine" className={narrow ? 'iii-cloud-phonelist' : undefined}>
      {rows}
    </List>
  )
  const add = (size: 'sm' | 'lg', variant: 'primary' | 'secondary') => (
    <Button size={size} variant={variant} onClick={() => go(addRoute)}>
      Add a project
    </Button>
  )
  return (
    <PageMain className="iii-cloud-main">
      <PathBar
        path={pathOf(route, status)}
        go={go}
        narrow={narrow}
        rule
        end={
          <>
            {narrow || offline ? null : <span className="iii-cloud-desc">{whoIs(status)}</span>}
            <Fresh host={host} status={status} narrow={narrow} />
          </>
        }
      >
        {narrow ? null : <span className="iii-cloud-desc">your projects on this machine</span>}
      </PathBar>
      <div className="iii-cloud-body iii-cloud-scroll iii-cloud-start">
        <StaleNotice host={host} status={status} />
        <Account host={host} status={status} />
        {error ? (
          <Notice
            variant="alert"
            headline={`Couldn't open ${tried || 'the project'}`}
            detail={[plainMessage(error), plainDetail(error)].filter(Boolean).join(' ')}
          />
        ) : null}
        {failed.length ? (
          <Notice
            variant="warn"
            headline={`Couldn't read ${failed.length === 1 ? 'one project' : `${failed.length} projects`} from iii cloud`}
            detail={`${failed[0]} Opening a project still works; its state shows when the read does.`}
            action={
              <Button size="sm" variant="secondary" onClick={() => setRetry(retry + 1)}>
                Try again
              </Button>
            }
          />
        ) : null}
        {narrow && !offline && !key ? <p className="iii-cloud-desc">{`Signed in as ${whoIs(status)}`}</p> : null}
        {needs.length ? (
          <section aria-labelledby="iii-cloud-home-needs" className="iii-cloud-start-needs">
            <div className="iii-cloud-start-needs-head">
              <h2 id="iii-cloud-home-needs">Needs you</h2>
              <span className="iii-cloud-desc">{`${plural(needs.length, 'thing')}, in ${sentenceOf(names)}`}</span>
            </div>
            {needs.map((n) => (
              <Notice
                key={n.key}
                variant={n.tone}
                icon={n.tone === 'warn' ? <User /> : undefined}
                headline={n.title}
                detail={n.detail}
                action={
                  <Button size="md" variant="secondary" disabled={n.off} onClick={n.onClick}>
                    {n.label}
                  </Button>
                }
              />
            ))}
          </section>
        ) : null}
        {places.length ? (
          <div className="iii-cloud-start-grid">
            {narrow ? (
              <div className="iii-cloud-start-stack">
                <div className="iii-cloud-start-card">{list}</div>
                {key ? null : <div className="iii-cloud-start-adds">{add('lg', 'secondary')}</div>}
              </div>
            ) : (
              <SectionCard title={plural(places.length, 'project')} end={key ? undefined : add('sm', 'primary')} flush>
                {list}
              </SectionCard>
            )}
            <SectionCard
              title="Latest deploys"
              note={latest.rows.length ? `stages to scale, full bar ${longTime(latest.scaleMs)}` : undefined}
              flush
            >
              <div className="iii-cloud-start-latest">
                {latest.rows.map((r) => (
                  <div key={r.key} className="iii-cloud-start-late">
                    <div className="iii-cloud-start-late-head">
                      <Dot tone={r.tone} />
                      <span className="iii-cloud-start-late-name">{r.name}</span>
                      <Mono>{`#${r.number}`}</Mono>
                      <span className="iii-cloud-grow" />
                      <span className="iii-cloud-desc">{r.time}</span>
                    </div>
                    <StageBar parts={r.parts} scaleMs={latest.scaleMs} size="row" past={r.past} label={r.label} />
                    <span className="iii-cloud-desc">{r.line}</span>
                  </div>
                ))}
                {latest.rows.length ? null : (
                  <p className="iii-cloud-desc iii-cloud-start-late-none">No deployments yet.</p>
                )}
                <div className="iii-cloud-start-late-foot">
                  <a
                    className="iii-cloud-linkbtn iii-cloud-small"
                    href={status.connection.cloud_url}
                    target="_blank"
                    rel="noreferrer"
                  >
                    All deployments in iii cloud
                  </a>
                </div>
              </div>
            </SectionCard>
          </div>
        ) : (
          <EmptyState
            icon={Cloud}
            title="No projects on this machine yet"
            description="Add the folder of a project. The page reads it and checks it before the first deploy."
            action={key ? undefined : { label: 'Add a project', onClick: () => go(addRoute) }}
          />
        )}
        {places.length > 1 ? <p className="iii-cloud-desc">{narrow ? FOOTNOTE_PHONE : FOOTNOTE}</p> : null}
      </div>
      {dialog}
    </PageMain>
  )
}
