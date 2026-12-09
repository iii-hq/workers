import type { Host } from '@iii-dev/console-ui'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  List,
  ListGroup,
  ListItem,
  PageBody,
  PageHeader,
  PageSidebar,
} from '@iii-dev/console-ui'
import {
  ArrowLeft,
  ArrowLeftRight,
  ChevronsUpDown,
  CircleCheck,
  Cloud as CloudIcon,
  ExternalLink,
  House,
  KeyRound,
  LayoutGrid,
  LogOut,
  Logs,
  Menu,
  Plus,
  Rocket,
  SlidersHorizontal,
} from 'lucide-react'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useState } from 'react'
import { type Cloud, Feeds, useCloud } from './api'
import { nextAction, servingOf } from './EnvOverview'
import { blockingCount } from './findings'
import { useActions, useLocked } from './hub'
import { canOpenIde, openInIde } from './ide'
import {
  envPageUrl,
  liveOf,
  needsAction,
  plainMessage,
  projectName,
  roleOf,
  sha7,
  sourceLabel,
  type Tone,
  tilde,
  whatWaits,
  whoLine,
} from './model'
import { NewEnvDialog, newEnvironmentWhy } from './NewEnvDialog'
import { Dot, Fresh, InShell, moving, NewTabHint, Notice, useSwitch, waitingElsewhere } from './parts'
import { PLACE_LABEL, type Route } from './route'
import { chipOf, markOf, nameOf, openPayload, type Place, placesOf, usePlaceRead } from './Start'
import type { DeploymentList, Status } from './types'
import { useRestarting } from './watched'

const EnvLines = createContext<Record<string, { tone: Tone; text: string }>>({})
/** Each environment's state line ("Live · 9c04e7f"), as the sidebar's switch shows it: for the overview's list. */
export const useEnvLines = () => useContext(EnvLines)

type Env = NonNullable<Status['project']>['environments'][number]
type Feed = Cloud<DeploymentList>

/** The places of an environment, as iii cloud's console lists them: its overview, the check, its logs, its values. */
const PLACES = [
  { at: 'env', label: PLACE_LABEL.env, icon: LayoutGrid },
  { at: 'deploy', label: PLACE_LABEL.deploy, icon: CircleCheck },
  { at: 'deployments', label: PLACE_LABEL.deployments, icon: Rocket },
  { at: 'logs', label: PLACE_LABEL.logs, icon: Logs },
  { at: 'secrets', label: PLACE_LABEL.secrets, icon: KeyRound },
] as const
type PlaceItem = (typeof PLACES)[number]

const envNameOf = (p: NonNullable<Status['project']>, id: string) =>
  p.environments.find((e) => e.id === id)?.name ?? 'environment'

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

/**
 * The project around an environment page: the project's environments with a state line each (a sidebar; on a
 * narrow pane the tabs of the phone board), the folder and account at the bottom, and a link to the project in
 * iii cloud's console, where a new environment is made. It reads every environment's deployments once and
 * shares them (`Feeds`) with the page inside. Opening another environment asks first when something waits on
 * the person here (`useLeave`).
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
  route: Extract<Route, { at: 'env' | 'logs' | 'deploy' | 'secrets' | 'deployments' }>
  go: (r: Route) => void
  narrow: boolean
  /** The pane's side, for the body. */
  side?: 'left' | 'right'
  onClose?: () => void
  /** What shows between the top bar and the body: the launch note, a chat that didn't start, an action's error. */
  notes?: ReactNode
  children: ReactNode
}) {
  const [feeds, setFeeds] = useState<Record<string, Feed>>({})
  const { busy, call } = useActions(host)
  const onRead = useCallback((id: string, c: Feed) => setFeeds((f) => ({ ...f, [id]: c })), [])
  const { leave, dialog, switchTo, switching, error: openError } = useSwitch(host, status, go)
  const locked = useLocked(host, status)
  const [tried, setTried] = useState('')
  const project = status.project
  // The menus are portaled out of the shell: a phone's rows (44 to touch) need their own hook.
  const menuClass = narrow ? 'iii-cloud-selmenu iii-cloud-selmenu-narrow' : 'iii-cloud-selmenu'
  const header = (middle?: ReactNode, actions?: ReactNode) => (
    <PageHeader
      // A phone's bar is the places, the project and the environment (canvas Ov3): the worker's name gives way.
      icon={middle && narrow ? undefined : <CloudIcon />}
      title={middle && narrow ? undefined : 'iii cloud'}
      description={middle ? undefined : whoLine(status)}
      actions={actions}
      onClose={onClose}
    >
      {middle}
    </PageHeader>
  )
  const body = (inside: ReactNode) => (
    <PageBody side={side} className="iii-cloud-pagebody">
      {inside}
    </PageBody>
  )
  if (!project)
    return (
      <>
        {header()}
        {notes}
        {body(children)}
      </>
    )
  const deleted = !!status.problems?.some((p) => p.code === 'PROJECT_DELETED')
  const open = (e: Env) => {
    const to = () => go({ at: 'env', env: e.id })
    return e.id === project.environment?.id ? to() : leave(e.name, to)
  }
  const name = projectName(status)
  const team = project.team?.name
  const role = roleOf(status)
  const why = newEnvironmentWhy(status)
  const places = placesOf(status)
  const current = places.find((pl) => pl.current)
  const openPlace = (pl: Place, envId: string | null) => {
    const label = nameOf(status, pl)
    setTried(label)
    switchTo(pl.key, label, openPayload(pl, envId), pl.envName)
  }
  const selectedEnv = status.project?.environment?.id ?? ''
  const restarting = useRestarting(selectedEnv)
  const envs = project.environments.map((e) => ({
    e,
    line: stateLine(feeds[e.id], status, e, e.id === selectedEnv ? restarting : []),
  }))
  const readers = deleted
    ? null
    : project.environments.map((e) => (
        <FeedReader key={e.id} host={host} status={status} envId={e.id} onRead={onRead} />
      ))

  // The check's word beside Check, as the console's sidebar says it: passed, running, or its problems.
  const check = status.check?.environment_id === route.env ? status.check : null
  const checkWord = !check
    ? null
    : check.run?.status === 'running'
      ? 'running'
      : check.ready
        ? 'passed'
        : blockingCount(status, route.env)
          ? `${blockingCount(status, route.env)} to fix`
          : null
  const envName = envNameOf(project, route.env)
  const here = envs.find(({ e }) => e.id === route.env)
  const going = status.deploys.find((d) => d.environment_id === route.env && d.outcome === 'running')
  const held = waitingElsewhere(status, route)
  const settings = envPageUrl(status, 'config', envName)
  const c = status.connection
  // Sign out ends the session in the worker; Switch account signs out, then starts the browser sign-in again.
  const disconnect = () => call('signout', 'iii-cloud::disconnect', {})
  // Both ask first only while something is going on or waits (`useLeave`): a check, a deploy, the agent, a draft.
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
  // The record of a deployment is one of the Deployments place.
  const placeAt = route.at === 'env' && route.deploy ? 'deployments' : route.at
  // A new environment's check waits for the person to start it (canvas Ov18): an amber dot, once its deployments are read.
  const feed = feeds[route.env]?.data
  const startCheck =
    !check &&
    !!feed &&
    !!nextAction(status, route.env, { live: servingOf(status, route.env, feed.deployments), cloud: feed.deployments })
      .first
  const trailing = (at: PlaceItem['at']) =>
    at === 'deploy' && checkWord && check ? (
      <span className="iii-cloud-psmall iii-cloud-checkword">
        {checkWord === 'passed' ? `${sha7(check.commit)} passed` : checkWord}
      </span>
    ) : at === 'deploy' && startCheck ? (
      <Dot tone="warn" />
    ) : at === 'deployments' && going ? (
      <span className="iii-cloud-psmall iii-cloud-row">
        <Dot tone={needsAction(going) ? 'warn' : 'live'} />
        {`#${going.number}`}
      </span>
    ) : undefined

  // The top bar (canvas Ov1): the team and account, the project, the environment, each a menu.
  const teamMenu = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger className="iii-cloud-topsel" aria-label={`Team: ${team ?? 'none'}. Account`}>
        <span className="iii-cloud-topletter" data-round="" aria-hidden>
          {(team ?? '?').slice(0, 1).toLowerCase()}
        </span>
        <span className="iii-cloud-topname">{team ? `team ${team}` : 'Account'}</span>
        {role ? <span className="iii-cloud-toprole">{`${role.charAt(0).toUpperCase()}${role.slice(1)}`}</span> : null}
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label="Account">
        <DropdownMenuRadioGroup value={project.team?.id ?? ''}>
          {c.api_key ? (
            <DropdownMenuLabel>{`API key ${c.api_key.secret}`}</DropdownMenuLabel>
          ) : (
            <DropdownMenuLabel className="iii-cloud-selwho">
              <span>Signed in as</span>
              <span>{c.user?.name || c.user?.email || 'you'}</span>
              {c.user?.name && c.user.email ? <span>{c.user.email}</span> : null}
            </DropdownMenuLabel>
          )}
          {c.teams.map((t) => (
            <DropdownMenuRadioItem
              closeOnClick
              key={t.id}
              value={t.id}
              className="iii-cloud-selitem"
              disabled={t.id !== project.team?.id}
            >
              <span className="iii-cloud-selavatar" aria-hidden>
                {t.name.slice(0, 1).toLowerCase()}
              </span>
              <span className="iii-cloud-selitem-text iii-cloud-grow">
                <span className="iii-cloud-selitem-name">{`team ${t.name}`}</span>
              </span>
              <span className="iii-cloud-selrole">{`${t.role.charAt(0).toUpperCase()}${t.role.slice(1)}`}</span>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {/* A note, not a DropdownMenuLabel: a group label outside a group throws when the menu opens. */}
        <div className="iii-cloud-desc iii-cloud-menunote">A project stays in its team</div>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          <DropdownMenuItem onSelect={() => go({ at: 'start' })}>
            <ArrowLeft aria-hidden />
            All projects
          </DropdownMenuItem>
          {c.api_key ? null : (
            <DropdownMenuItem disabled={!!busy} onSelect={() => void switchAccount()}>
              <ArrowLeftRight aria-hidden />
              Switch account
            </DropdownMenuItem>
          )}
          <DropdownMenuItem disabled={!!busy} onSelect={() => void signOut()}>
            <LogOut aria-hidden />
            Sign out
          </DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const projectMenu = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger className="iii-cloud-topsel" aria-label={`Project: ${name}. Switch project`}>
        <span className="iii-cloud-topletter" aria-hidden>
          {markOf(name)}
        </span>
        <span className="iii-cloud-topname">{name}</span>
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label="Projects on this machine">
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
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const envMenu = (
    <DropdownMenu>
      <DropdownMenuTrigger className="iii-cloud-topsel" aria-label={`Environment: ${envName}. Switch environment`}>
        <Dot tone={here?.line.tone ?? 'ghost'} />
        <span className="iii-cloud-topname">{envName}</span>
        <ChevronsUpDown aria-hidden />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label={`${name} environments`}>
        <DropdownMenuRadioGroup value={route.env}>
          <DropdownMenuLabel>Environments</DropdownMenuLabel>
          {envs.map(({ e, line }) => (
            <DropdownMenuRadioItem
              closeOnClick
              key={e.id}
              value={e.id}
              className="iii-cloud-selitem"
              onSelect={() => (e.id === route.env ? undefined : open(e))}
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
          <DropdownMenuItem disabled={!!why} onSelect={() => go({ at: 'env', env: route.env, newEnv: true })}>
            <Plus aria-hidden />
            New environment
          </DropdownMenuItem>
          {why ? <DropdownMenuLabel>{why}</DropdownMenuLabel> : null}
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  // A phone has no sidebar: its places are a menu at the left of the bar (canvas Ov3, Ov8), and the account under them.
  const placesMenu = (
    <DropdownMenu defaultOpen={false}>
      <DropdownMenuTrigger className="iii-cloud-topsel iii-cloud-topmenu" aria-label="Places">
        <Menu aria-hidden />
        {held ? <Dot tone="warn" /> : null}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={menuClass} aria-label="Places">
        <DropdownMenuRadioGroup value={placeAt}>
          <DropdownMenuLabel>{`${name} · ${team ? `team ${team}` : envName}`}</DropdownMenuLabel>
          {PLACES.map((pl) => (
            <DropdownMenuRadioItem
              closeOnClick
              key={pl.at}
              value={pl.at}
              className="iii-cloud-selitem"
              onSelect={() => go({ at: pl.at, env: route.env })}
            >
              <pl.icon aria-hidden />
              <span className="iii-cloud-grow">{pl.label}</span>
              {trailing(pl.at)}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          {settings ? (
            <DropdownMenuItem onSelect={() => window.open(settings, '_blank', 'noopener,noreferrer')}>
              <SlidersHorizontal aria-hidden />
              Settings in iii cloud
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuItem onSelect={() => go({ at: 'start' })}>
            <House aria-hidden />
            {held ? 'All projects: a deployment needs you' : 'All projects'}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem disabled={!!busy} onSelect={() => void signOut()}>
            <LogOut aria-hidden />
            Sign out
          </DropdownMenuItem>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const sep = (
    <span className="iii-cloud-topsep" aria-hidden>
      /
    </span>
  )
  const top = (
    <nav className="iii-cloud-top" aria-label="Location">
      {narrow ? placesMenu : teamMenu}
      {narrow ? null : sep}
      {projectMenu}
      {sep}
      {envMenu}
    </nav>
  )

  return (
    <Feeds.Provider value={feeds}>
      <EnvLines.Provider value={Object.fromEntries(envs.map(({ e, line }) => [e.id, line]))}>
        <InShell.Provider value>
          {header(top, <Fresh host={host} status={status} narrow={narrow} />)}
          {notes}
          {body(
            <>
              {readers}
              {narrow ? null : (
                <PageSidebar label={name} narrowMode="inline" narrowBelow={640} defaultWidth={232}>
                  <div className="iii-cloud-side">
                    <button
                      type="button"
                      className="iii-cloud-side-back"
                      aria-label={held ? 'All projects. A deployment needs you' : undefined}
                      onClick={() => go({ at: 'start' })}
                    >
                      <ArrowLeft aria-hidden />
                      All projects
                      {held ? <Dot tone="warn" /> : null}
                    </button>
                    <div className="iii-cloud-side-project">
                      <span className="iii-cloud-selletter" data-current aria-hidden>
                        {markOf(name)}
                      </span>
                      <span className="iii-cloud-side-name">{name}</span>
                    </div>
                    {openError ? (
                      <Notice
                        variant="alert"
                        headline={`Couldn't open ${tried || 'the project'}`}
                        detail={plainMessage(openError)}
                      />
                    ) : null}
                    <List aria-label={`${name} · ${envName}`}>
                      <ListGroup>
                        {PLACES.map((pl) => (
                          <ListItem
                            key={pl.at}
                            leading={<pl.icon />}
                            label={pl.label}
                            trailing={trailing(pl.at)}
                            selected={placeAt === pl.at}
                            aria-current={placeAt === pl.at ? 'page' : undefined}
                            onClick={() => go({ at: pl.at, env: route.env })}
                          />
                        ))}
                      </ListGroup>
                    </List>
                    {settings ? (
                      <a className="iii-cloud-side-link" href={settings} target="_blank" rel="noreferrer">
                        <SlidersHorizontal aria-hidden />
                        <span className="iii-cloud-grow">Settings in iii cloud</span>
                        <ExternalLink aria-hidden />
                        <NewTabHint />
                      </a>
                    ) : null}
                    <div className="iii-cloud-side-foot">
                      <span className="iii-cloud-psmall">Folder</span>
                      {canOpenIde(host) ? (
                        <button
                          type="button"
                          className="iii-cloud-linkbtn iii-cloud-psmall iii-cloud-mono"
                          title={`Open ${project.path} in the IDE`}
                          onClick={() => openInIde(host, { type: 'source-control', cwd: project.path })}
                        >
                          {tilde(project.path)}
                        </button>
                      ) : (
                        <span className="iii-cloud-psmall iii-cloud-mono" title={project.path}>
                          {tilde(project.path)}
                        </span>
                      )}
                      {/* The branch the copy follows, named as every place names it (never the copy's own). */}
                      {project.workspace?.mode === 'worktree' ? (
                        <>
                          <span className="iii-cloud-psmall">{`${sourceLabel(status, envName)} · your agent works in a copy`}</span>
                          <span className="iii-cloud-psmall iii-cloud-mono" title={project.workspace.path}>
                            {tilde(project.workspace.path)}
                          </span>
                        </>
                      ) : null}
                    </div>
                  </div>
                </PageSidebar>
              )}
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
      </EnvLines.Provider>
    </Feeds.Provider>
  )
}
