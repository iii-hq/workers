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
  IconButton,
  List,
  ListGroup,
  ListItem,
  PageSidebar,
  SegmentedControl,
} from '@iii-dev/console-ui'
import { ArrowLeft, ChevronsUpDown, CircleCheck, KeyRound, LayoutGrid, Logs, Plus } from 'lucide-react'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useState } from 'react'
import { type Cloud, Feeds, useCloud } from './api'
import { useLocked } from './hub'
import { liveOf, needsAction, plainMessage, projectName, roleOf, sha7, type Tone, tilde, whatWaits } from './model'
import { NewEnvDialog, newEnvironmentWhy } from './NewEnvDialog'
import { Dot, moving, Notice, useSwitch } from './parts'
import type { Route } from './route'
import { chipOf, nameOf, openPayload, type Place, placesOf, usePlaceRead } from './Start'
import type { DeploymentList, Status } from './types'
import { useRestarting } from './watched'

const EnvTabs = createContext<ReactNode>(null)
const EnvLines = createContext<Record<string, { tone: Tone; text: string }>>({})
/** Each environment's state line ("Live · 9c04e7f"), as the sidebar's switch shows it: for the overview's list. */
export const useEnvLines = () => useContext(EnvLines)
/** The narrow pane's environment tabs (null on a wide one): the page puts them right under its path bar. */
export const useEnvTabs = () => useContext(EnvTabs)

type Env = NonNullable<Status['project']>['environments'][number]
type Feed = Cloud<DeploymentList>

/** The places of an environment, as iii cloud's console lists them: its overview, the check, its logs, its values. */
const PLACES = [
  { at: 'env', label: 'Overview', icon: LayoutGrid },
  { at: 'deploy', label: 'Check', icon: CircleCheck },
  { at: 'logs', label: 'Logs', icon: Logs },
  { at: 'secrets', label: 'Secrets & variables', icon: KeyRound },
] as const

const envNameOf = (p: NonNullable<Status['project']>, id: string) =>
  p.environments.find((e) => e.id === id)?.name ?? 'environment'

/** Reads one environment's `/deployments` and hands it up: the shell reads each once per refresh. */
function FeedReader({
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
  const live = liveOf(feed?.data?.deployments, feed?.data?.next_cursor)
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
      value={place.key}
      className="iii-cloud-selitem"
      disabled={!place.current && (off || reading)}
      onSelect={() => (place.current ? undefined : onOpen(place, envId))}
    >
      <span className="iii-cloud-selletter" aria-hidden>
        {name.slice(0, 1).toLowerCase()}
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
  children,
}: {
  host: Host
  status: Status
  route: Extract<Route, { at: 'env' | 'logs' | 'deploy' | 'secrets' }>
  go: (r: Route) => void
  narrow: boolean
  children: ReactNode
}) {
  const [feeds, setFeeds] = useState<Record<string, Feed>>({})
  const onRead = useCallback((id: string, c: Feed) => setFeeds((f) => ({ ...f, [id]: c })), [])
  const { leave, dialog, switchTo, switching, error: openError } = useSwitch(host, status, go)
  const locked = useLocked(host, status)
  const [tried, setTried] = useState('')
  const project = status.project
  if (!project) return <>{children}</>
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

  // On a narrow pane the environments are tabs; the page inside puts them under its path bar (`useEnvTabs`).
  const tabs =
    narrow && (project.environments.length > 1 || !why) ? (
      <div className="iii-cloud-tabrow">
        {project.environments.length > 1 ? (
          <SegmentedControl
            variant="tabs"
            aria-label={`${name} environments`}
            className="iii-cloud-seg"
            itemClassName="iii-cloud-seg-item"
            value={route.env}
            onChange={(id) => {
              const e = project.environments.find((x) => x.id === id)
              if (e) open(e)
            }}
            options={envs.map(({ e, line }) => ({
              value: e.id,
              label: (
                <span className="iii-cloud-row">
                  <Dot tone={line.tone} />
                  {e.name}
                  {line.text ? (
                    <span className="iii-cloud-sr">{`, ${line.text.split(' · ')[0].toLowerCase()}`}</span>
                  ) : null}
                </span>
              ),
              icon: false as const,
            }))}
          />
        ) : null}
        {why ? null : (
          // The sidebar is not drawn on a phone: the environments' tabs carry New environment.
          <IconButton
            label="New environment"
            variant="ghost"
            onClick={() => go({ at: 'env', env: route.env, newEnv: true })}
          >
            <Plus />
          </IconButton>
        )}
      </div>
    ) : null

  // The check's word beside Check, as the console's sidebar says it: passed, running, or its problems.
  const check = status.check?.environment_id === route.env ? status.check : null
  const checkWord = !check
    ? null
    : check.run?.status === 'running'
      ? 'running'
      : check.ready
        ? 'passed'
        : check.problems.length
          ? `${check.problems.length} to fix`
          : null
  return (
    <Feeds.Provider value={feeds}>
      <EnvLines.Provider value={Object.fromEntries(envs.map(({ e, line }) => [e.id, line]))}>
        <EnvTabs.Provider value={tabs}>
          {readers}
          {narrow ? null : (
            <PageSidebar label={name} narrowMode="inline" narrowBelow={640} defaultWidth={232}>
              <div className="iii-cloud-side">
                <button type="button" className="iii-cloud-side-back" onClick={() => go({ at: 'start' })}>
                  <ArrowLeft aria-hidden />
                  All projects
                </button>
                <div className="iii-cloud-side-top">
                  <DropdownMenu defaultOpen={false}>
                    <DropdownMenuTrigger className="iii-cloud-sel">
                      <span className="iii-cloud-selletter" data-current aria-hidden>
                        {name.slice(0, 1).toLowerCase()}
                      </span>
                      <span className="iii-cloud-sel-text">
                        <span className="iii-cloud-side-name">{name}</span>
                        {team ? <span className="iii-cloud-psmall">{`team ${team}`}</span> : null}
                      </span>
                      <ChevronsUpDown aria-hidden />
                    </DropdownMenuTrigger>
                    <DropdownMenuContent
                      align="start"
                      className="iii-cloud-selmenu"
                      aria-label="Projects on this machine"
                    >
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
                        <DropdownMenuItem
                          disabled={!!status.connection.api_key}
                          onSelect={() => go({ at: 'setup', adding: true })}
                        >
                          <Plus aria-hidden />
                          Add a project
                        </DropdownMenuItem>
                        {status.connection.api_key ? (
                          <DropdownMenuLabel>Adding one needs a browser sign-in, not an API key</DropdownMenuLabel>
                        ) : null}
                      </DropdownMenuGroup>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>
                {openError ? (
                  <Notice
                    variant="alert"
                    headline={`Couldn't open ${tried || 'the project'}`}
                    detail={plainMessage(openError)}
                  />
                ) : null}
                <DropdownMenu>
                  <DropdownMenuTrigger
                    className="iii-cloud-sel iii-cloud-envsel"
                    aria-label={`Environment: ${envNameOf(project, route.env)}. Switch environment`}
                  >
                    <Dot tone={envs.find(({ e }) => e.id === route.env)?.line.tone ?? 'ghost'} />
                    <span className="iii-cloud-sel-text">
                      <span className="iii-cloud-side-name">{envNameOf(project, route.env)}</span>
                      <span className="iii-cloud-psmall">
                        {envs.find(({ e }) => e.id === route.env)?.line.text || 'environment'}
                      </span>
                    </span>
                    <ChevronsUpDown aria-hidden />
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start" className="iii-cloud-selmenu" aria-label={`${name} environments`}>
                    <DropdownMenuRadioGroup value={route.env}>
                      <DropdownMenuLabel>Environments</DropdownMenuLabel>
                      {envs.map(({ e, line }) => (
                        <DropdownMenuRadioItem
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
                      <DropdownMenuItem
                        disabled={!!why}
                        onSelect={() => go({ at: 'env', env: route.env, newEnv: true })}
                      >
                        <Plus aria-hidden />
                        New environment
                      </DropdownMenuItem>
                      {why ? <DropdownMenuLabel>{why}</DropdownMenuLabel> : null}
                    </DropdownMenuGroup>
                  </DropdownMenuContent>
                </DropdownMenu>
                <List aria-label={`${name} · ${envNameOf(project, route.env)}`}>
                  <ListGroup>
                    {PLACES.map((pl) => (
                      <ListItem
                        key={pl.at}
                        leading={<pl.icon />}
                        label={pl.label}
                        trailing={
                          pl.at === 'deploy' && checkWord ? (
                            <span className="iii-cloud-psmall">{checkWord}</span>
                          ) : undefined
                        }
                        selected={route.at === pl.at}
                        aria-current={route.at === pl.at ? 'page' : undefined}
                        onClick={() => go({ at: pl.at, env: route.env })}
                      />
                    ))}
                  </ListGroup>
                </List>
                <div className="iii-cloud-side-foot">
                  <span className="iii-cloud-psmall" title={project.path}>
                    Folder {tilde(project.path)}
                  </span>
                  <span className="iii-cloud-psmall">
                    {status.connection.api_key
                      ? `API key ${status.connection.api_key.secret}`
                      : `${status.connection.user?.email ?? 'Signed in'}${role ? ` · ${role}` : ''}`}
                  </span>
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
        </EnvTabs.Provider>
      </EnvLines.Provider>
    </Feeds.Provider>
  )
}
