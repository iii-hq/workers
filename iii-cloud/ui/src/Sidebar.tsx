import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  PageBody,
} from '@iii-dev/console-ui'
import { useContainerNarrow } from '@iii-dev/console-ui/hooks'
import { PrivateEmails, splitEmails, withoutEmails } from '@iii-dev/console-ui/private-text'
import { ArrowLeftRight, Bell, ChevronsUpDown, ExternalLink, LogOut, Plus } from '@iii-workers/icons'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useRef, useState } from 'react'
import { AlertRows, useAlerts } from './AlertOverlay'
import { type Cloud, Feeds, useCloud } from './api'
import * as cl from './cloud'
import { nextAction, servingOf } from './EnvOverview'
import { blockingCount } from './findings'
import { useActions, useLocked } from './hub'
import {
  envPageUrl,
  liveOf,
  needsAction,
  plainMessage,
  projectName,
  roleLabel,
  roleOf,
  sha7,
  type Tone,
  whatWaits,
  whoLine,
  whoName,
} from './model'
import { NewEnvDialog, newEnvironmentWhy } from './NewEnvDialog'
import { Dot, Fresh, InShell, moving, NewTabHint, Notice, useSwitch, waitingElsewhere } from './parts'
import { HOME_TABS, type HomeTab, PLACE_LABEL, type Route } from './route'
import { chipOf, markOf, nameOf, openPayload, type Place, placesOf, usePlaceRead } from './Start'
import type { DeploymentList, Status } from './types'
import { useRestarting } from './watched'

const EnvLines = createContext<Record<string, { tone: Tone; text: string }>>({})
/** Each environment's state line ("Live · 9c04e7f"), as the sidebar's switch shows it: for the overview's list. */
export const useEnvLines = () => useContext(EnvLines)

type Env = NonNullable<Status['project']>['environments'][number]
type Feed = Cloud<DeploymentList>

const envNameOf = (p: NonNullable<Status['project']>, id: string) =>
  p.environments.find((e) => e.id === id)?.name ?? 'environment'

/** Who is signed in. An entry of the menu, so that the keys, a finger and a screen reader reach it: it shows the email
 *  and hides it again. A label of a group is hidden from all three. */
function WhoItem({ lines }: { lines: string[] }) {
  const [shown, setShown] = useState(false)
  const isCovered = lines.some((line) => splitEmails(line).some(({ hidden }) => hidden))
  if (!isCovered)
    return (
      <div className="iii-cloud-selwho">
        <span>Signed in as</span>
        {lines.map((line) => (
          <span key={line}>{line}</span>
        ))}
      </div>
    )
  return (
    <DropdownMenuItem closeOnClick={false} className="iii-cloud-selwho" onSelect={() => setShown(!shown)}>
      <span>Signed in as</span>
      {lines.map((line) => (
        <span key={line}>
          <PrivateEmails nested shown={shown} text={line} />
        </span>
      ))}
    </DropdownMenuItem>
  )
}

/** Reads one environment's `/deployments` and hands it up: the shell reads each once per refresh. */
export function FeedReader({
  host,
  status,
  envId,
  onRead,
}: {
  host: Host
  status: Status
  envId: string
  onRead: (id: string, c: Feed) => void
}) {
  const c = useCloud<DeploymentList>(host, status, envId, '/deployments')
  // `c` is a new object every render; what it says is data, error and loading.
  useEffect(() => onRead(envId, c), [envId, c.data, c.error, c.loading, onRead])
  return null
}

/** "Live · 9c04e7f", "Not deployed yet · PR #170", "deploying #7": the state line under an environment's name. */
function stateLine(
  feed: Feed | undefined,
  s: Status,
  env: Env,
  restarting: string[] = [],
): { tone: Tone; text: string } {
  const run = s.deploys.find((d) => d.environment_id === env.id && d.outcome === 'running' && !needsAction(d))
  // A push to the environment's branch deploys without this page: the line says so (board Next4).
  if (run)
    return { tone: 'live', text: `Deploying #${run.number}${run.type === 'push' && !run.check_id ? ', a push' : ''}` }
  // No answer yet, or one that failed, is not "Not deployed yet".
  if (!feed?.data) return { tone: 'ghost', text: feed?.error ? "Couldn't read · try again" : 'Reading…' }
  const live = liveOf(feed.data.deployments, feed.data.next_cursor)
  const pr = s.project?.environment?.id === env.id && s.pr?.state === 'OPEN' ? s.pr : null
  const label = live?.label === 'Nothing live yet' ? 'Not deployed yet' : live?.label
  // Its first 10 minutes, a worker that keeps restarting (board Next2): "Live, search restarting".
  if (restarting.length && live?.tone === 'ok')
    return {
      tone: 'warn',
      text: `${label}, ${restarting.length > 2 ? `${restarting.length} workers` : restarting.join(' and ')} restarting`,
    }
  const text = [label, live?.sha ? sha7(live.sha) : null, pr ? `PR #${pr.number}` : null].filter(Boolean).join(' · ')
  return { tone: live?.tone ?? 'ghost', text }
}

/** One project of the menu: its letter, its name, and what it is doing ("dev live · team iii"). Choosing it opens it. */
function ProjectItem({
  host,
  status,
  place,
  off,
  onOpen,
}: {
  host: Host
  status: Status
  place: Place
  off: boolean
  onOpen: (place: Place, envId: string | null) => void
}) {
  const { envs, listed, env, deploys } = usePlaceRead(host, status, place)
  const name = nameOf(status, place)
  const c = chipOf(
    deploys.data?.deployments,
    deploys.data?.next_cursor,
    place.current
      ? whatWaits(status).length > 0
      : moving(status).some(
          (m) => needsAction(m.deploy) && m.path === place.path && (!place.cp || m.cloudProject === place.cp),
        ),
    'not deployed yet',
  )
  const state = env ? [env.name, c ? (c.word === 'deploying' && c.n ? `deploying #${c.n}` : c.word) : null] : []
  const line = [state.filter(Boolean).join(' '), place.teamName ? `team ${place.teamName}` : null]
    .filter(Boolean)
    .join(' · ')
  const reading = !place.current && envs.loading && !envs.data && !envs.error
  const envId = listed?.some((e) => e.id === place.env) ? place.env : null
  return (
    <DropdownMenuRadioItem
      closeOnClick
      value={place.key}
      className="iii-cloud-selitem"
      disabled={!place.current && (off || reading)}
      onSelect={() => (place.current ? undefined : onOpen(place, envId))}
    >
      <span className="iii-cloud-selletter" aria-hidden>
        {markOf(name)}
      </span>
      <span className="iii-cloud-selitem-text">
        <span className="iii-cloud-selitem-name">{name}</span>
        <span className="iii-cloud-selitem-line">
          <Dot tone={c?.tone ?? 'ghost'} />
          {line}
        </span>
      </span>
    </DropdownMenuRadioItem>
  )
}

/** The tabs of an environment, in the cloud's order: each is a route of the worker (`at`), Overview first. */
const ENV_TABS = [
  'env',
  'deploy',
  'deployments',
  'logs',
  'machines',
  'resources',
  'secrets',
  'activity',
  'settings',
] as const
type EnvTab = (typeof ENV_TABS)[number]
const HOME_LABEL: Record<HomeTab, string> = {
  projects: 'Projects',
  needs: 'Needs you',
  deployments: 'Deployments',
  account: 'Account',
}

/**
 * The cloud's frame around every place but Add a project: its 56 px header (the mark, the team / project /
 * environment switchers, Find, Open in iii cloud, the bell, the account) and the scope tabs under it (an
 * environment's Overview .. Settings, or Home's Projects .. Account), then the notes and the page. It reads every
 * environment's deployments once and shares them (`Feeds`) with the page inside. Opening another environment
 * asks first when something waits on the person here (`useLeave`).
 */
export function ProjectShell({
  host,
  status,
  route,
  go,
  narrow,
  side,
  onClose,
  notes,
  children,
}: {
  host: Host
  status: Status
  route: Exclude<Route, { at: 'setup' }>
  go: (r: Route) => void
  narrow: boolean
  /** The pane's side, for the body. */
  side?: 'left' | 'right'
  onClose?: () => void
  /** What shows between the tabs and the body: the launch note, a chat that didn't start, an action's error. */
  notes?: ReactNode
  children: ReactNode
}) {
  const { ref: measureHeader, narrow: compact } = useContainerNarrow({ below: 1160 })
  const [feeds, setFeeds] = useState<Record<string, Feed>>({})
  const { busy, call } = useActions(host)
  const onRead = useCallback((id: string, c: Feed) => setFeeds((f) => ({ ...f, [id]: c })), [])
  const { leave, dialog, switchTo, switching, error: openError } = useSwitch(host, status, go)
  const locked = useLocked(host, status)
  const [tried, setTried] = useState('')
  const [counts, setCounts] = useState<Record<string, cl.TabCounts>>({})
  // The Secrets tab's own page reports what is typed and not saved in the slot the Overview fills with the names:
  // the frame keeps the two apart (`unsaved`, `secrets`), so the names stay when nothing is unsaved.
  const at = useRef(route.at)
  at.current = route.at
  const report = useCallback((scope: string, c: cl.TabCounts) => {
    const { secrets, ...rest } = c
    const next: cl.TabCounts = 'secrets' in c ? (at.current === 'secrets' ? { ...rest, unsaved: secrets } : c) : rest
    setCounts((m) =>
      Object.entries(next).every(([k, v]) => m[scope]?.[k as keyof cl.TabCounts] === v)
        ? m
        : { ...m, [scope]: { ...m[scope], ...next } },
    )
  }, [])
  // The bell counts the worker's own alerts: a second reader of the book the overlay draws.
  const alerts = useAlerts(host, 'bell')
  const project = status.project
  const selectedEnv = project?.environment?.id ?? ''
  const restarting = useRestarting(selectedEnv)
  const home = route.at === 'start'
  const envId = route.at === 'start' ? '' : route.env
  // The menus are portaled out of the shell: a phone's rows (44 to touch) need their own hook.
  const menuClass = narrow ? 'iii-cloud-selmenu iii-cloud-selmenu-narrow' : 'iii-cloud-selmenu'
  const body = (inside: ReactNode) => (
    <PageBody side={side} className="iii-cloud-pagebody">
      {inside}
    </PageBody>
  )
  const c = status.connection
  const places = placesOf(status)
  const current = places.find((pl) => pl.current)
  const team = project?.team?.name ?? c.teams[0]?.name
  const teamId = project?.team?.id ?? c.teams[0]?.id ?? ''
  const role = project ? roleOf(status) : (c.teams.find((t) => t.id === teamId)?.role ?? null)
  const name = projectName(status)
  // Home says what waits itself (Needs you): the mark's dot is for the places that do not.
  const held = !home && waitingElsewhere(status, route)
  const deleted = !!status.problems?.some((p) => p.code === 'PROJECT_DELETED')
  const envs = (project?.environments ?? []).map((e) => ({
    e,
    line: stateLine(feeds[e.id], status, e, e.id === selectedEnv ? restarting : []),
  }))
  const readers =
    // Home reads each project's deployments itself: the frame's own read is for a project's places.
    deleted || !project || home
      ? null
      : project.environments.map((e) => (
          <FeedReader key={e.id} host={host} status={status} envId={e.id} onRead={onRead} />
        ))
  const envName = project ? envNameOf(project, envId) : ''
  const here = envs.find(({ e }) => e.id === envId)
  const why = newEnvironmentWhy(status)
  const open = (e: Env) => {
    const to = () => go({ at: 'env', env: e.id })
    return e.id === project?.environment?.id ? to() : leave(e.name, to)
  }
  const openPlace = (pl: Place, envId: string | null) => {
    const label = nameOf(status, pl)
    setTried(label)
    switchTo(pl.key, label, openPayload(pl, envId), pl.envName)
  }
  // Sign out ends the session in the worker; Switch account signs out, then starts the browser sign-in again.
  const disconnect = () => call('signout', 'iii-cloud::disconnect', {})
  // Both always ask (`useLeave`), and the question says what is going on: a check, a deploy, the agent, a draft.
  const signOut = () => leave('Sign out', () => void disconnect(), true)
  const switchAccount = () =>
    leave(
      'Switch account',
      () =>
        void (async () => {
          if ((await disconnect()) !== null) await call('connect', 'iii-cloud::connect', { method: 'browser' })
        })(),
      true,
    )

  // ── the header's switchers ──
  const teamMenu = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger className="iii-cloud-topsel" aria-label={`Team: ${team ?? 'none'}. Account`}>
        <span className="iii-cloud-topletter" data-round="" aria-hidden>
          {(team ?? '?').slice(0, 1).toLowerCase()}
        </span>
        <span className="iii-cloud-topname">{team ? `team ${team}` : 'Account'}</span>
        {role ? <span className="iii-cloud-toprole">{roleLabel(role)}</span> : null}
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label="Account">
        <DropdownMenuRadioGroup value={teamId}>
          {c.api_key ? (
            <DropdownMenuLabel>{`API key ${c.api_key.secret}`}</DropdownMenuLabel>
          ) : (
            <WhoItem
              lines={[
                whoName(c, 'you'),
                ...(c.user?.name && c.user.email && c.user.name !== c.user.email ? [c.user.email] : []),
              ]}
            />
          )}
          {c.teams.map((t) => (
            <DropdownMenuRadioItem
              closeOnClick
              key={t.id}
              value={t.id}
              className="iii-cloud-selitem"
              disabled={t.id !== teamId}
            >
              <span className="iii-cloud-selavatar" aria-hidden>
                {t.name.slice(0, 1).toLowerCase()}
              </span>
              <span className="iii-cloud-selitem-text iii-cloud-grow">
                <span className="iii-cloud-selitem-name">{`team ${t.name}`}</span>
              </span>
              <span className="iii-cloud-selrole">{roleLabel(t.role)}</span>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {/* A note, not a DropdownMenuLabel: a group label outside a group throws when the menu opens. */}
        <div className="iii-cloud-desc iii-cloud-menunote">A project stays in its team</div>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          <DropdownMenuItem onSelect={() => go({ at: 'start' })}>
            <ArrowLeftRight aria-hidden />
            All projects
          </DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const projectItems = (
    <>
      <DropdownMenuRadioGroup value={current?.key ?? ''}>
        <DropdownMenuLabel>Projects on this machine</DropdownMenuLabel>
        {places.map((pl) => (
          <ProjectItem
            key={pl.key}
            host={host}
            status={status}
            place={pl}
            off={!!switching || locked}
            onOpen={openPlace}
          />
        ))}
      </DropdownMenuRadioGroup>
      <DropdownMenuSeparator />
      {/* An API key reaches one environment: it can't create a project, as Home's button says. */}
      <DropdownMenuGroup>
        <DropdownMenuItem disabled={!!c.api_key} onSelect={() => go({ at: 'setup', adding: true })}>
          <Plus aria-hidden />
          Add a project
        </DropdownMenuItem>
        {c.api_key ? <DropdownMenuLabel>Adding one needs a browser sign-in, not an API key</DropdownMenuLabel> : null}
      </DropdownMenuGroup>
    </>
  )
  const envItems = (
    <>
      <DropdownMenuRadioGroup value={envId}>
        <DropdownMenuLabel>Environments</DropdownMenuLabel>
        {envs.map(({ e, line }) => (
          <DropdownMenuRadioItem
            closeOnClick
            key={e.id}
            value={e.id}
            className="iii-cloud-selitem"
            onSelect={() => (e.id === envId ? undefined : open(e))}
          >
            <span className="iii-cloud-selitem-text">
              <span className="iii-cloud-selitem-name">{e.name}</span>
              <span className="iii-cloud-selitem-line">
                <Dot tone={line.tone} />
                {line.text || 'no deployment yet'}
              </span>
            </span>
          </DropdownMenuRadioItem>
        ))}
      </DropdownMenuRadioGroup>
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DropdownMenuItem disabled={!!why} onSelect={() => go({ at: 'env', env: envId, newEnv: true })}>
          <Plus aria-hidden />
          New environment
        </DropdownMenuItem>
        {why ? <DropdownMenuLabel>{why}</DropdownMenuLabel> : null}
      </DropdownMenuGroup>
    </>
  )
  const projectMenu = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger className="iii-cloud-topsel" title={name} aria-label={`Project: ${name}. Switch project`}>
        <span className="iii-cloud-topletter" aria-hidden>
          {markOf(name)}
        </span>
        <span className="iii-cloud-topname">{name}</span>
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label="Projects on this machine">
        {projectItems}
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const envMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger
        className="iii-cloud-topsel"
        title={envName}
        aria-label={`Environment: ${envName}. Switch environment`}
      >
        <Dot tone={here?.line.tone ?? 'ghost'} />
        <span className="iii-cloud-topname">{envName}</span>
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label={`${name} environments`}>
        {envItems}
      </DropdownMenuContent>
    </DropdownMenu>
  )
  // A phone has room for one switcher, the scope's: "registry · dev" opens the projects, then the environments.
  const phoneMenu = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger
        className="iii-cloud-topsel"
        title={`${name} · ${envName}`}
        aria-label={`Project: ${name}. Environment: ${envName}. Switch`}
      >
        <Dot tone={here?.line.tone ?? 'ghost'} />
        <span className="iii-cloud-topname">{`${name} · ${envName}`}</span>
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label={`${name} environments`}>
        {envItems}
        <DropdownMenuSeparator />
        {projectItems}
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const envScope = !home && !!project
  const sep = (
    <span className="iii-cloud-topsep" aria-hidden>
      /
    </span>
  )
  const switchers = !envScope ? (
    teamMenu
  ) : narrow || compact ? (
    phoneMenu
  ) : (
    <>
      {teamMenu}
      {sep}
      {projectMenu}
      {sep}
      {envMenu}
    </>
  )

  // ── Find, Open in iii cloud, the bell, the account ──
  const findItems: cl.FindItem[] = [
    ...places.map((pl) => ({
      key: `p:${pl.key}`,
      label: nameOf(status, pl),
      sub: pl.path,
      group: 'Project',
      run: () =>
        pl.current ? go(home ? { at: 'env', env: selectedEnv } : { at: 'env', env: envId }) : openPlace(pl, null),
    })),
    ...envs.map(({ e }) => ({
      key: `e:${e.id}`,
      label: e.name,
      sub: name,
      group: 'Environment',
      run: () => open(e),
    })),
    ...status.deploys.map((d) => ({
      key: `d:${d.id}`,
      label: `Deployment #${d.number}`,
      sub: [project ? envNameOf(project, d.environment_id) : null, d.commit.message?.split('\n')[0]]
        .filter(Boolean)
        .join(' · '),
      group: 'Deployment',
      run: () => go({ at: 'env', env: d.environment_id, deploy: d.id }),
    })),
  ]
  const consoleUrl = envScope ? envPageUrl(status, '', envName) : c.cloud_url
  const openLink = consoleUrl ? (
    <Button asChild variant="ghost" size="sm" className="cl-open">
      <a href={consoleUrl} target="_blank" rel="noreferrer">
        Open in iii cloud
        <ExternalLink aria-hidden />
        <NewTabHint />
      </a>
    </Button>
  ) : null
  const bell = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger
        className="cl-iconbtn"
        aria-label={alerts.length ? `Alerts: ${alerts.length} from iii cloud` : 'Alerts: none'}
      >
        <Bell aria-hidden />
        {alerts.length ? <span className="cl-bell-n">{alerts.length}</span> : null}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className={`${menuClass} cl-bellmenu`} aria-label="Alerts">
        {alerts.length ? (
          <AlertRows host={host} alerts={alerts} />
        ) : (
          <div className="iii-cloud-desc iii-cloud-menunote">Nothing from iii cloud right now</div>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const who = (c.user?.name || c.user?.email || (c.api_key ? 'K' : '?')).slice(0, 1).toUpperCase()
  const connected = c.status === 'connected'
  const account = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger className="cl-avatar" aria-label={`Account: ${withoutEmails(whoLine(status))}`}>
        {who}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className={menuClass} aria-label="Account menu">
        <DropdownMenuGroup>
          {c.api_key ? (
            <DropdownMenuLabel className="iii-cloud-selwho">
              <span>Using</span>
              <span>{`API key ${c.api_key.secret}`}</span>
            </DropdownMenuLabel>
          ) : (
            <WhoItem lines={[whoLine(status)]} />
          )}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          {(narrow || compact) && consoleUrl ? (
            <DropdownMenuItem onSelect={() => window.open(consoleUrl, '_blank', 'noopener,noreferrer')}>
              <ExternalLink aria-hidden />
              Open in iii cloud
            </DropdownMenuItem>
          ) : null}
          {!connected ? (
            <DropdownMenuItem
              disabled={busy === 'connect'}
              onSelect={() => void call('connect', 'iii-cloud::connect', { method: 'browser' })}
            >
              <ArrowLeftRight aria-hidden />
              Sign in with your browser
            </DropdownMenuItem>
          ) : null}
          {connected && !c.api_key ? (
            <DropdownMenuItem disabled={!!busy} onSelect={() => void switchAccount()}>
              <ArrowLeftRight aria-hidden />
              Switch account
            </DropdownMenuItem>
          ) : null}
          {connected ? <DropdownMenuSeparator /> : null}
          {connected ? (
            <DropdownMenuItem disabled={!!busy} onSelect={() => void signOut()}>
              <LogOut aria-hidden />
              Sign out
            </DropdownMenuItem>
          ) : null}
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )

  // ── the scope tabs and their counts ──
  // The check's word beside Check, as the console says it: passed, running, or its problems.
  const check = status.check?.environment_id === envId ? status.check : null
  const checkWord = !check
    ? null
    : check.run?.status === 'running'
      ? 'running'
      : check.ready
        ? 'passed'
        : blockingCount(status, envId)
          ? `${blockingCount(status, envId)} to fix`
          : null
  const going = status.deploys.find((d) => d.environment_id === envId && d.outcome === 'running')
  // A new environment's check waits for the person to start it (canvas Ov18), once its deployments are read.
  const feed = feeds[envId]?.data
  const startCheck =
    !check &&
    !!feed &&
    !!nextAction(status, envId, { live: servingOf(status, envId, feed.deployments), cloud: feed.deployments }).first
  const waiting = status.secrets.filter((r) => r.state === 'waiting').length
  const own = counts[envId]?.unsaved
  const names = counts[envId]?.secrets
  const unapplied = counts[envId]?.unapplied
  const envCount: Partial<Record<EnvTab, { count: string; tone?: 'warn' }>> = {
    ...(check && checkWord
      ? { deploy: { count: checkWord, tone: checkWord.endsWith('to fix') ? ('warn' as const) : undefined } }
      : startCheck
        ? { deploy: { count: 'to run', tone: 'warn' as const } }
        : {}),
    ...(going
      ? { deployments: { count: `#${going.number}`, tone: needsAction(going) ? ('warn' as const) : undefined } }
      : {}),
    ...(waiting
      ? { secrets: { count: `${waiting} to set`, tone: 'warn' as const } }
      : unapplied && route.at === 'secrets'
        ? // Worker config changes typed and not applied (`WorkerConfig`), beside names typed and not saved.
          {
            secrets: {
              count: `${own ? `${own} unsaved · ` : ''}${unapplied} unapplied`,
              tone: 'warn' as const,
            },
          }
        : // On the Secrets tab the count is what is typed and not saved (`EnvSettings` says it), else the names.
          route.at === 'secrets' && own
          ? { secrets: { count: `${own} unsaved`, tone: 'warn' as const } }
          : names
            ? { secrets: { count: String(names) } }
            : {}),
  }
  // The record of a deployment is one of the Deployments place.
  const placeAt: EnvTab = route.at === 'env' && route.deploy ? 'deployments' : (route.at as EnvTab)
  const refresh = <Fresh host={host} status={status} narrow={narrow} />
  const tabs = envScope ? (
    <cl.ScopeTabs
      label={`${name} · ${envName}`}
      value={placeAt}
      onChange={(at) => go({ at, env: envId })}
      tabs={ENV_TABS.map((at) => ({
        value: at,
        label: PLACE_LABEL[at],
        count: envCount[at]?.count,
        tone: envCount[at]?.tone,
      }))}
      end={refresh}
    />
  ) : home ? (
    <cl.ScopeTabs
      label="Home"
      value={route.at === 'start' ? (route.tab ?? 'projects') : 'projects'}
      onChange={(tab) => go({ at: 'start', tab })}
      tabs={HOME_TABS.map((tab) => ({
        value: tab,
        label: HOME_LABEL[tab],
        count:
          tab === 'projects'
            ? places.length || undefined
            : tab === 'needs'
              ? counts['']?.needs || undefined
              : undefined,
        tone: tab === 'needs' ? ('warn' as const) : undefined,
      }))}
      end={refresh}
    />
  ) : null

  return (
    <Feeds.Provider value={feeds}>
      <EnvLines.Provider value={Object.fromEntries(envs.map(({ e, line }) => [e.id, line]))}>
        <cl.ReportCounts.Provider value={report}>
          <InShell.Provider value>
            <cl.CloudHeader
              measure={measureHeader}
              narrow={narrow}
              held={held}
              onHome={() => go({ at: 'start' })}
              switchers={switchers}
              find={<cl.Find items={findItems} />}
              open={compact ? null : openLink}
              bell={bell}
              account={account}
              onClose={onClose}
            />
            {tabs}
            {notes}
            {openError ? (
              <div className="iii-cloud-body">
                <Notice
                  variant="alert"
                  headline={`Couldn't open ${tried || 'the project'}`}
                  detail={plainMessage(openError)}
                />
              </div>
            ) : null}
            {body(
              <>
                {readers}
                {children}
                {route.at === 'env' && route.newEnv && !why ? (
                  <NewEnvDialog
                    host={host}
                    status={status}
                    go={go}
                    name={typeof route.newEnv === 'string' ? route.newEnv : ''}
                    onClose={() => go({ ...route, newEnv: undefined })}
                  />
                ) : null}
                {dialog}
              </>,
            )}
          </InShell.Provider>
        </cl.ReportCounts.Provider>
      </EnvLines.Provider>
    </Feeds.Provider>
  )
}
