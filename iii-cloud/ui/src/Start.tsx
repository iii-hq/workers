// Home (canvas Home4, Home5): the projects on this machine as one table, a row per environment grouped by project.
// What needs the person comes first, with its one action, then what deploys; each row says what is live, what it
// serves and its last deploy, the bars to one scale. Every read is a GET through `iii-cloud::api`.

import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog, EmptyState, PageMain, Panel, PanelHeader, Skeleton, Toolbar } from '@iii-dev/console-ui'
import { ChevronRight, Cloud } from 'lucide-react'
import { type ReactNode, useCallback, useEffect, useMemo, useState } from 'react'
import { useCloud } from './api'
import { ConnectView } from './ConnectView'
import { useActions, useLocked } from './hub'
import {
  barParts,
  barPartsOfCloud,
  barTotal,
  chatDidntStart,
  dealtIn,
  deletionsUrl,
  deployOrigin,
  deployState,
  doingOfGroup,
  lastWentLive,
  liveOf,
  minutesLabel,
  needsAction,
  openProblems,
  plainDetail,
  plainMessage,
  plural,
  sha7,
  shortDate,
  type Tone,
  tilde,
  took,
  type Usual,
  usualOf,
  when,
} from './model'
import {
  Dot,
  ErrorPanel,
  Fresh,
  LinkButton,
  Mono,
  moving,
  NewTabHint,
  Notice,
  Spinner,
  StaleNotice,
  useNow,
  useSwitch,
} from './parts'
import type { AreaProps, Route, RouteAt } from './route'
import { type BarPart, barScale, StageBar } from './StageBar'
import type { CloudDeployment, Deploy, DeploymentList, ProjectForgotten, Status } from './types'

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
      recent: true,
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
  envs: {
    id: string
    name: string
    production: boolean
    branch?: string | null
    list: CloudDeployment[] | null
    cursor?: string | null
  }[]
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

/** Something only the person can do in one environment: what its row says, and the one action. */
type Need = {
  place: string
  env: string
  tone: 'warn' | 'alert'
  word: string
  detail: string
  label: string
  off: boolean
  onClick: () => void
}

/** One environment's row: its state, what it serves, its newest deployment, and what waits on the person there. */
export type EnvLine = {
  id: string
  name: string
  tone: Tone
  /** '' while its deployments are read. */
  word: string
  detail: string | null
  need: Need | null
  serving: CloudDeployment | null
  last: CloudDeployment | null
  /** The deployment going on: the worker's own when it follows one (fresher between reads), else iii cloud's newest. */
  going: { cloud: CloudDeployment | null; local: Deploy | null } | null
  /** The order of the rows: needs the person 0, deploying 1, the rest 2. */
  rank: number
}

function envLine(s: Status, place: Place, e: Snapshot['envs'][number], needs: Need[], local: Deploy | null): EnvLine {
  const list = e.list
  const need = needs.find((n) => n.place === place.key && n.env === e.id) ?? null
  const newest = list?.[0] ?? null
  const cloudGoing = newest && (newest.status === 'queued' || newest.status === 'in_progress') ? newest : null
  const going = local ? { cloud: null, local } : cloudGoing ? { cloud: cloudGoing, local: null } : null
  const serving = list?.find((d) => d.current) ?? null
  const base = { id: e.id, name: e.name, need, serving, last: newest, going }
  if (need) return { ...base, tone: need.tone, word: need.word, detail: need.detail, rank: 0 }
  if (going)
    return { ...base, tone: 'live', word: `Deploying #${local?.number ?? cloudGoing?.number}`, detail: null, rank: 1 }
  const chip = chipOf(list, e.cursor)
  if (!chip) return { ...base, tone: 'ghost', word: '', detail: null, rank: 2 }
  // A deployment iii cloud holds that the worker doesn't follow (started elsewhere).
  if (chip.word === 'needs you')
    return {
      ...base,
      tone: 'warn',
      word: 'Needs you',
      detail: `iii cloud holds #${chip.n} until you approve it.`,
      rank: 0,
    }
  const p = s.project
  const here = place.current && e.id === p?.environment?.id
  if (chip.word === 'live') {
    const n = here ? (p?.checkout.not_served?.length ?? 0) : 0
    const detail = n ? `${plural(n, 'commit')} in your folder ${n === 1 ? "isn't" : "aren't"} on it` : null
    return { ...base, tone: 'ok', word: 'Live', detail, rank: 2 }
  }
  const pr = here && s.pr?.state === 'OPEN' ? s.pr : null
  const branch = place.current ? p?.environments.find((x) => x.id === e.id)?.branch : e.branch
  const detail = pr
    ? `waiting for PR #${pr.number}`
    : e.production && branch
      ? `deploys when a pull request into ${branch} is merged`
      : null
  return { ...base, tone: 'ghost', word: 'Not deployed yet', detail, rank: 2 }
}

/** The stages a row's bar draws: the deployment going on, else the newest. */
function barOf(l: EnvLine, usual: Usual, now: number): BarPart[] {
  if (l.going?.cloud) return barPartsOfCloud(l.going.cloud, usual, now)
  if (l.going?.local) return barParts(l.going.local, usual, now)
  return l.last ? barPartsOfCloud(l.last, usual, now) : []
}

/** What every row's bar is drawn against: the stages' usual times and the one scale. */
type Bars = { usual: Usual; scaleMs: number; now: number }

type RowProps = {
  host: Host
  status: Status
  place: Place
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
  /** The project's environments and their deployments, for the list to order, count and draw (null: gone). */
  feed: (key: string, snapshot: Snapshot | null) => void
  /** Its environments' rows, made by the list from what `feed` gave; null until then. */
  lines: EnvLine[] | null
  bars: Bars
}

/** One project: its name, folder and team, then a row per environment (or one line saying why there are none). */
const count = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

/** What Remove deletes, and the work it loses, in the person's words. */
export function forgetText(a: ProjectForgotten, folder: string): string {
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
    `Your folder ${tilde(folder)} stays, and so does everything in iii cloud. What this machine keeps for it is deleted: iii cloud's copies of your code, their branches, your choices and its checks.`,
    a.agent_working ? 'Your agent working on it stops.' : '',
    lost.length ? `Saved nowhere else, and lost for good: ${lost.join('; ')}.` : '',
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
  feed,
  lines,
  bars,
}: RowProps) {
  const key = status.connection.api_key
  const p = status.project
  const { team, envs, listed, env, deploys } = usePlaceRead(host, status, place, offline)
  const gone =
    (!place.current && envs.error?.status === 404) ||
    (place.current && !!status.problems?.some((x) => x.code === 'PROJECT_DELETED'))
  const deletions = useCloud<Deletions>(host, status, null, gone && team ? `/teams/${team}/deletions` : null)
  const list = deploys.data?.deployments
  // A read that failed over an answer we still hold keeps the answer; the list's notice says the rest.
  const readError = deploys.data ? null : ((envs.error && !gone ? envs.error : deploys.error) ?? null)
  const failure = readError ? plainMessage(readError) : null
  const rowKey = place.key
  const refetchEnvs = envs.refetch
  const refetchDeploys = deploys.refetch
  useEffect(() => {
    report(rowKey, failure)
    return () => report(rowKey, null)
  }, [report, rowKey, failure])
  // The project's other environments (an API key reaches one): each is read once, for its row.
  const [more, setMore] = useState<Record<string, DeploymentList | null>>({})
  const onMore = useCallback(
    (id: string, l: DeploymentList | null) => setMore((m) => (m[id] === l ? m : { ...m, [id]: l })),
    [],
  )
  const others = key || offline || gone || !team ? [] : (listed ?? []).filter((e) => e.id !== env?.id)
  const shown = (listed ?? []).filter((e) => !key || e.id === env?.id)
  const snapshot = useMemo<Snapshot | null>(
    () =>
      gone || offline || !team || !listed
        ? null
        : {
            place,
            envs: shown.map((e) => ({
              id: e.id,
              name: e.name,
              production: e.production,
              branch: 'branch' in e ? e.branch : null,
              list: e.id === env?.id ? (list ?? null) : (more[e.id]?.deployments ?? null),
              cursor: e.id === env?.id ? deploys.data?.next_cursor : more[e.id]?.next_cursor,
            })),
          },
    // `place`, `listed` and `shown` are rebuilt each render (a loop through `feed`): what they hold is listed here.
    [place.key, gone, offline, team, place.current ? p?.environments : envs.data, env?.id, list, more],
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

  const name = key ? place.repository : place.name
  const mine = switching === place.key
  // Only what is in iii cloud stays: the worker first says what goes (nothing is deleted), the person confirms.
  const removing = useActions(host)
  const [asked, setAsked] = useState<ProjectForgotten | null>(null)
  const target = { path: place.path, cloud_project_id: place.cp }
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
          description={asked ? forgetText(asked, place.path) : ''}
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
  const openButton = (
    <Button
      size="sm"
      variant="secondary"
      aria-label={`Open ${name} in ${tilde(place.path)}`}
      aria-busy={reading || mine || undefined}
      disabled={off}
      onClick={() => openAt(listedEnv)}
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
  if (gone) {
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
      const parts = barOf(l, bars.usual, bars.now)
      const total = barTotal(parts)
      const doing = l.going ? doingOfGroup(parts.find((x) => x.state === 'run')?.key ?? '') : undefined
      const detail = doing ? doing.toLowerCase() : l.detail
      let last: ReactNode = null
      if (l.need)
        last = (
          <Button
            size="sm"
            variant="secondary"
            className="iii-cloud-home-act"
            disabled={l.need.off}
            onClick={l.need.onClick}
          >
            {l.need.label}
          </Button>
        )
      else if (l.going) {
        const since = Date.parse((l.going.cloud ?? l.going.local)?.created_at ?? '')
        last = (
          <>
            <StageBar parts={parts} scaleMs={bars.scaleMs} size="row" label={`${name} · ${l.name}, deploying`} />
            <span className="iii-cloud-desc">{`${minutesLabel(bars.now - since)} so far`}</span>
          </>
        )
      } else if (l.last) {
        const d = l.last
        // `status.deploys` holds the selected environment's only: another one's origin is unknown, so only who started it.
        const o = deployOrigin(status, { id: d.id, type: d.type }, d)
        const origin = o.from === 'console' && !status.deploys.some((x) => x.id === d.id) ? o.by : o.origin
        const what = d === l.serving ? null : `#${d.number} ${deployState(d).label.toLowerCase()}`
        last = (
          <>
            {total ? (
              <StageBar
                parts={parts}
                scaleMs={bars.scaleMs}
                size="row"
                past={!d.current}
                label={`${name} · ${l.name} #${d.number}`}
              />
            ) : null}
            <span className="iii-cloud-desc">
              {[what, total ? dealtIn(d) : null, origin, when(d.created_at)].filter(Boolean).join(' · ')}
            </span>
          </>
        )
      }
      // Nothing is live there: the row says how to start it, as a row that needs the person does.
      if (!l.need && !l.going && l.word === 'Not deployed yet')
        last = (
          <>
            {last}
            <Button
              size="sm"
              variant="secondary"
              className="iii-cloud-home-act"
              aria-label={`Open ${name} · ${l.name} to start it`}
              disabled={!!switching || (!place.current && locked)}
              onClick={() => openAt(l.id, l.name)}
            >
              Open
            </Button>
          </>
        )
      // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
      return (
        <div key={l.id} role="row" className="iii-cloud-home-row" data-tone={l.need?.tone}>
          <span role="cell" className="iii-cloud-home-env">
            <button
              type="button"
              className="iii-cloud-home-open"
              aria-label={`Open ${name} · ${l.name}`}
              disabled={!!switching || (!place.current && locked)}
              onClick={() => openAt(l.id, l.name)}
            >
              {l.name}
            </button>
          </span>
          <span role="cell" className="iii-cloud-home-now">
            {l.word ? (
              <span className="iii-cloud-home-word">
                <Dot tone={l.tone} />
                {l.word}
              </span>
            ) : (
              <Skeleton className="iii-cloud-skeleton-row" />
            )}
            {detail ? <span className="iii-cloud-desc">{detail}</span> : null}
          </span>
          <span role="cell" className="iii-cloud-home-serving">
            {l.serving ? (
              <Mono>{`${sha7(l.serving.commit.sha)} · #${l.serving.number}`}</Mono>
            ) : (
              <span className="iii-cloud-faint">—</span>
            )}
          </span>
          <span role="cell" className="iii-cloud-home-last">
            {last}
          </span>
          <ChevronRight className="iii-cloud-home-chev" aria-hidden />
        </div>
      )
      // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
    })

  const readers = others.map((e) => (
    <EnvFeed key={e.id} host={host} status={status} team={team ?? ''} envId={e.id} onRead={onMore} />
  ))
  // biome-ignore-start lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
  return (
    <div role="rowgroup" aria-label={name} className="iii-cloud-home-group">
      {readers}
      {/* The card's head, as iii cloud's project cards: the mark, the name over its folder and team. */}
      <div role="row" className="iii-cloud-home-project">
        <span className="iii-cloud-home-mark" data-mark={name.slice(0, 1).toLowerCase()} aria-hidden />
        <span className="iii-cloud-home-id">
          <span role="rowheader" className="iii-cloud-home-name">
            {name}
          </span>
          <span className="iii-cloud-desc">
            <Mono>{tilde(place.path)}</Mono>
            {place.teamName ? ` · team ${place.teamName}` : null}
          </span>
        </span>
        {removing.error ? (
          <span role="alert" className="iii-cloud-desc">
            {plainMessage(removing.error)}
          </span>
        ) : null}
        {remove}
      </div>
      {body}
    </div>
  )
  // biome-ignore-end lint/a11y/useSemanticElements lint/a11y/useFocusableInteractive: the home list is a CSS-grid table; native table elements would change its layout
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
  // Sign out ends the session in the worker; Switch account signs out, then starts the browser sign-in again.
  const signOut = () => call('signout', 'iii-cloud::disconnect', {})
  const switchAccount = async () => {
    if ((await signOut()) !== null) await call('connect', 'iii-cloud::connect', { method: 'browser' })
  }
  const leave = (
    <Button size="sm" variant="secondary" disabled={!!busy} onClick={() => void signOut()}>
      Sign out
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
  if (!c.api_key)
    return (
      <>
        <div className="iii-cloud-start-account">
          <span className="iii-cloud-grow">{`Signed in as ${whoIs(status)}`}</span>
          {leave}
          <Button size="sm" variant="secondary" disabled={!!busy} onClick={() => void switchAccount()}>
            Switch account
          </Button>
        </div>
        {error ? <ErrorPanel error={error} /> : null}
      </>
    )
  return (
    <>
      <div className="iii-cloud-start-account">
        <span className="iii-cloud-grow">{`API key ${c.api_key.secret} · reaches one environment`}</span>
        {signIn('Sign in with your browser', 'secondary')}
        {leave}
      </div>
      {error ? <ErrorPanel error={error} /> : null}
    </>
  )
}

export const nameOf = (s: Status, p: Place) => (s.connection.api_key ? p.repository : p.name)

/** What `project::use` is asked for to open `envId` of a place. */
export const openPayload = (place: Place, envId: string | null) => ({
  path: place.path,
  ...(place.cp ? { cloud_project_id: place.cp } : {}),
  ...(envId ? { environment_id: envId } : {}),
  mode: place.mode,
})

/**
 * What needs the person, environment by environment: values the check waits for, the agent's question, a deployment
 * iii cloud holds, and a deployment that failed (from the deployments each project read). The project in use is
 * answered from the status; another project's can only be a held or a failed deployment.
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
    const off = !pl.current && busy
    const to = (envId: string, route: Route) => (pl.current ? go(route) : openAt(pl, envId))
    const add = (env: string, n: Omit<Need, 'place' | 'env' | 'off'>) => out.push({ ...n, place: pl.key, env, off })
    if (pl.current && p?.environment) {
      const envId = p.environment.id
      const waiting = s.secrets.filter((r) => r.state === 'waiting').length
      if (waiting) {
        const fixing = s.agent?.state === 'working' ? openProblems(s).length : 0
        add(envId, {
          tone: 'warn',
          word: 'Needs you',
          detail: `The check needs ${plural(waiting, 'value')} only you have.${fixing ? ` Your agent is fixing ${plural(fixing, 'problem')}.` : ''}`,
          label: 'Open the check',
          onClick: () => go({ at: 'deploy', env: envId }),
        })
      }
      if (s.agent?.state === 'waiting_for_you' && !chatDidntStart(s))
        add(envId, {
          tone: 'warn',
          word: 'Needs you',
          detail: s.agent.question ?? 'Your agent has a question in its chat.',
          label: 'Open',
          onClick: () => go({ at: 'env', env: envId }),
        })
    }
    for (const m of held.filter((m) =>
      pl.current ? !m.other : m.path === pl.path && (!pl.cp || m.cloudProject === pl.cp),
    ))
      add(m.deploy.environment_id, {
        tone: 'warn',
        word: 'Needs you',
        detail: `iii cloud holds #${m.deploy.number} until you approve it.`,
        label: 'Open',
        onClick: () => to(m.deploy.environment_id, { at: 'env', env: m.deploy.environment_id, deploy: m.deploy.id }),
      })
    for (const e of snaps[pl.key]?.envs ?? []) {
      const newest = e.list?.[0]
      if (!newest || chipOf(e.list, null)?.word !== 'failed') continue
      const serves = e.list?.find((d) => d.current)
      add(e.id, {
        tone: 'alert',
        word: `Failed #${newest.number}`,
        detail: serves ? `It still serves #${serves.number}.` : 'Nothing serves it yet.',
        label: pl.current ? 'See what failed' : 'Open',
        onClick: () => to(e.id, { at: 'env', env: e.id, deploy: newest.id }),
      })
    }
  }
  return out
}

/** The count line above the table: how many environments need the person, deploy, failed, are live, not deployed. */
function countsOf(lines: EnvLine[]) {
  const n = (f: (l: EnvLine) => boolean) => lines.filter(f).length
  return [
    { tone: 'warn' as const, n: n((l) => l.tone === 'warn'), word: 'needs you', words: 'need you' },
    { tone: 'live' as const, n: n((l) => !!l.going && !l.need), word: 'deploying', words: 'deploying' },
    { tone: 'alert' as const, n: n((l) => l.tone === 'alert'), word: 'failed', words: 'failed' },
    { tone: 'ok' as const, n: n((l) => l.tone === 'ok'), word: 'live', words: 'live' },
    {
      tone: 'ghost' as const,
      n: n((l) => l.word === 'Not deployed yet'),
      word: 'not deployed yet',
      words: 'not deployed yet',
    },
  ].filter((c) => c.n)
}

/** The projects on this machine: one table, a row per environment; on a phone the rows stack. */
export function StartArea({ host, status, go, narrow }: AreaProps<RouteAt<'start'>>) {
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
  // Adding starts clean and keeps the project in use until the confirmation's button. The first project too: its
  // first choice is a project already in iii cloud or a new one.
  const addRoute: Route = { at: 'setup', adding: true }
  // Adding needs iii cloud: an API key reaches one environment, and signed out the sign-in comes first.
  const canAdd = !key && !offline
  const open: RowProps['open'] = (k, name, payload, envName) => {
    setTried(name)
    switchTo(k, name, payload, envName)
  }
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
  // The worker's own deploys going on, by environment: fresher than iii cloud's list between reads.
  const going = moving(status).filter((m) => !needsAction(m.deploy))
  const lines: Record<string, EnvLine[]> = {}
  for (const [k, sn] of Object.entries(snaps))
    lines[k] = sn.envs
      .map((e) =>
        envLine(status, sn.place, e, needs, going.find((m) => m.deploy.environment_id === e.id)?.deploy ?? null),
      )
      .sort((a, b) => a.rank - b.rank)
  const all = Object.values(lines).flat()
  const usual = usualOf(
    lastWentLive(
      Object.values(snaps).flatMap((sn) => sn.envs.flatMap((e) => e.list ?? [])),
      null,
    ),
  )
  const totals = all.map((l) => barTotal(barOf(l, usual, now)))
  const bars: Bars = { usual, scaleMs: barScale(totals), now }
  // What needs the person first, then what deploys; otherwise the order of `placesOf`.
  const rank = (pl: Place) => Math.min(2, ...(lines[pl.key] ?? []).map((l) => l.rank))
  const ordered = [...places].sort((a, b) => rank(a) - rank(b))
  const counts = countsOf(all)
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
      feed={feed}
      lines={lines[pl.key] ?? null}
      bars={bars}
    />
  ))
  const add = (size: 'sm' | 'lg', variant: 'primary' | 'secondary') => (
    <Button size={size} variant={variant} onClick={() => go(addRoute)}>
      Add a project
    </Button>
  )
  const where = `${plural(places.length, 'project')}${all.length ? ` · ${plural(all.length, 'environment')}` : ''} on this machine`
  // Signed in, the account sits beside the projects, as iii cloud's team column; otherwise it leads the page.
  const accountAside = status.connection.status === 'connected' && places.length > 0
  // Laid out as iii cloud's Projects page: the title with its count and Add, the cards, a column beside them.
  return (
    <PageMain className="iii-cloud-main">
      <Toolbar
        aria-label="Projects"
        className="iii-cloud-envhead iii-cloud-start-head"
        end={
          <>
            <Fresh host={host} status={status} />
            {narrow || !canAdd || !places.length ? null : add('sm', 'primary')}
          </>
        }
      >
        <h2 className="iii-cloud-start-title">Projects</h2>
        {places.length ? <span className="iii-cloud-start-count">{places.length}</span> : null}
        {narrow || !places.length ? null : <span className="iii-cloud-desc">{where}</span>}
      </Toolbar>
      <div className="iii-cloud-body iii-cloud-scroll iii-cloud-start">
        <StaleNotice host={host} status={status} />
        {accountAside ? null : <Account host={host} status={status} />}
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
        {places.length ? (
          <div className="iii-cloud-start-cols">
            <div className="iii-cloud-home">
              {narrow && canAdd ? <div className="iii-cloud-start-adds">{add('lg', 'secondary')}</div> : null}
              {/* One card per project (iii cloud's project cards), its environments as rows inside. */}
              {/* biome-ignore lint/a11y/useSemanticElements: the cards keep the table's rows and cells; native table elements would change their layout */}
              <div role="table" aria-label="Projects on this machine" className="iii-cloud-home-cards">
                {rows}
              </div>
              <div className="iii-cloud-home-foot">
                <span className="iii-cloud-grow">
                  {totals.some(Boolean)
                    ? `Bars: each deploy's stages, to one scale (the longest, ${took(bars.scaleMs)}). A row opens its environment.`
                    : 'A row opens its environment.'}
                </span>
                <a
                  className="iii-cloud-linkbtn iii-cloud-small"
                  href={status.connection.cloud_url}
                  target="_blank"
                  rel="noreferrer"
                >
                  All deployments in iii cloud
                  <NewTabHint />
                </a>
              </div>
            </div>
            <aside className="iii-cloud-start-aside" aria-label="This machine">
              {counts.length ? (
                <Panel className="iii-cloud-panel" role="region" aria-label="On this machine">
                  <PanelHeader className="iii-cloud-panel-head">
                    <span>On this machine</span>
                  </PanelHeader>
                  <div role="status" aria-label="Environments" className="iii-cloud-home-counts">
                    {counts.map((c) => (
                      <span key={c.word} className="iii-cloud-home-count">
                        <Dot tone={c.tone} />
                        <b>{c.n}</b>
                        {c.n === 1 ? c.word : c.words}
                      </span>
                    ))}
                    {needs.length ? null : <span className="iii-cloud-desc">Nothing needs you.</span>}
                  </div>
                </Panel>
              ) : null}
              {accountAside ? (
                <Panel className="iii-cloud-panel" role="region" aria-label="Signed in">
                  <PanelHeader className="iii-cloud-panel-head">
                    <span>Account</span>
                  </PanelHeader>
                  <Account host={host} status={status} />
                </Panel>
              ) : null}
            </aside>
          </div>
        ) : (
          <EmptyState
            icon={Cloud}
            title="No projects on this machine yet"
            description="Add the folder of a project. The page reads it and checks it before the first deploy."
            action={canAdd ? { label: 'Add a project', onClick: () => go(addRoute) } : undefined}
          />
        )}
      </div>
      {dialog}
    </PageMain>
  )
}
