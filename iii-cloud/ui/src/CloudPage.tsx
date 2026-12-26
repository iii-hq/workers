import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import { EmptyState, PageBody, PageMain, PageShell, Skeleton } from '@iii-dev/console-ui'
import { useContainerNarrow, useDateTimeFormat, usePaneState } from '@iii-dev/console-ui/hooks'
import { Cloud } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { ChatDidntStart, LaunchNote } from './AgentRow'
import { clearAnswered, clearRefusal } from './asked'
import { ConnectView } from './ConnectView'
import { CloudHeader, onSlash } from './cloud'
import { DeployArea } from './DeployFlow'
import { useActions, useHeld, useStatus, useWatched } from './hub'
import { LookArea } from './Look'
import { ManageArea } from './Manage'
import { WithMiniChat } from './MiniChat'
import {
  agentAsks,
  drafts,
  hasAgentContext,
  heldCall,
  needsConnect,
  needsProject,
  servingDeploy,
  whoLine,
} from './model'
import { placeOf, stayOn } from './onScreen'
import { openDeploy } from './openDeploy'
import { ErrorPanel, Guard, Notice, ResetNotice, RetryButton } from './parts'
import { type AreaProps, defaultRoute, envState, type Route, type RouteAt, routeFromContext } from './route'
import { SetupArea, setupCancel, setupSignedOut } from './Setup'
import { ProjectShell } from './Sidebar'
import { StartArea } from './Start'
import type { Status } from './types'

const NARROW_BELOW = 640

/** The connection dropped while the person has something typed and not saved, on a place of a project. */
const keptSignedOut = (r: Route, s: Status) =>
  drafts.size > 0 && needsConnect(s) && !needsProject(s) && r.at !== 'start' && r.at !== 'setup' && !!r.env

/**
 * Details of the environment in use is the environment's own page, or the record of the deployment it named. What
 * serves is the environment: how it does is on its page, not in the record of a deployment that went out well.
 */
function landed(r: RouteAt<'env'>, number: number | undefined, s: Status): Route {
  if (needsProject(s) || s.project?.environment?.id !== r.env) return r
  if (!number || number === servingDeploy(s, r.env)?.number) return { at: 'env', env: r.env }
  const d = s.deploys.find((x) => x.environment_id === r.env && x.number === number)
  return d ? openDeploy(d) : r
}

/**
 * The route the page shows: the stored one (else the default) with its '' env filled in. Start and setup
 * open always; any other place needs a sign-in and a project in use, else the default.
 */
function shown(stored: Route | null, s: Status): Route {
  const r = stored ?? defaultRoute(s)
  if (r.at === 'start' || r.at === 'setup') return r
  // Signed out while a dialog holds what the person typed: stay, and say so in place (N1).
  if (keptSignedOut(r, s)) return r
  if (r.at === 'env' && r.of) return needsConnect(s) ? defaultRoute(s) : landed(r, r.of.number, s)
  if (needsConnect(s) || needsProject(s)) return defaultRoute(s)
  if (!r.env) {
    const id = s.project?.environment?.id
    return id ? { ...r, env: id } : defaultRoute(s)
  }
  return r
}

/**
 * The one `iii-cloud` page: a router over Projects, first time, check and deploy, and an environment (with
 * its project's sidebar) or its secrets. The route comes from the pane's
 * context (each new `panels.open` re-navigates) and stays per pane; areas move with `go`.
 */
export function CloudPage({
  host,
  onRequestClose,
  panelContext,
  panelSide,
  paneId,
  tabId,
  workingDir,
  visible = true,
}: PageRenderProps & { host: Host }) {
  // Its times are written again when the person changes how the console writes them.
  useDateTimeFormat()
  const paneKey = paneId || tabId
  const [stored, setStored] = usePaneState<Route | null>(
    `iii-cloud:route:${paneKey}`,
    routeFromContext(panelContext?.context),
  )
  // The last `panels.open` this pane followed: the same one again (the page mounted anew) is not a new one. An older
  // console counts its ids from 1 at each load, so the load is part of it.
  const [seen, setSeen] = usePaneState<string | null>(`iii-cloud:context:${paneKey}`, null)
  const { ref, narrow } = useContainerNarrow({ below: NARROW_BELOW })
  const ctxId = panelContext && `${performance.timeOrigin}:${panelContext.id}`
  // A new tab comes back to the project this pane was left on, not to the one another screen opened since.
  useState(() => {
    const left = stored && 'env' in stored && !(stored.at === 'env' && stored.of) ? stored.env : ''
    if (left && (!ctxId || ctxId === seen) && !placeOf(host)) stayOn(host, left)
  })
  const { status: told, error, loaded, refresh } = useStatus(host, { refresh: true })
  const status = useHeld(host, told)
  const { error: actionError, call } = useActions(host)
  // The person sent this pane where it is (`go`, or a new `panels.open`): only then may it select an environment.
  const navigated = useRef(false)
  const go = useCallback(
    (r: Route) => {
      navigated.current = true
      setStored(r)
    },
    [setStored],
  )

  useEffect(() => {
    if (!ctxId || ctxId === seen) return
    setSeen(ctxId)
    navigated.current = true
    setStored(routeFromContext(panelContext?.context))
    // A new `panels.open` call re-navigates; the context object itself is not a dependency.
  }, [ctxId])

  const route = status ? shown(stored, status) : null
  const of = route?.at === 'env' ? route.of : undefined
  const agentHere =
    !!status && !!route && !of && route.at !== 'start' && route.at !== 'setup' && hasAgentContext(status, route.env)
  // A refused hand-off belongs to the screen it was pressed on: it does not follow the person to another one.
  const routeKey = JSON.stringify(route)
  useEffect(() => clearRefusal, [routeKey])
  // What is said of a fix that waits for the person's answer goes with the question.
  const asksPerson = !!status && (agentAsks(status) || !!heldCall(status.agent))
  useEffect(() => {
    if (!asksPerson) clearAnswered()
  }, [asksPerson])
  // No event says a commit was made in the folder, nor all that changes in iii cloud: it is read while this pane is on
  // screen, and when the person is back on it.
  useWatched(host, visible)
  const hidden = useRef(false)
  useEffect(() => {
    if (visible && hidden.current) void refresh(true, true)
    hidden.current = !visible
  }, [visible, refresh])

  // An env or deploy route for another of the project's environments: the person's own move selects it
  // (once per env); a route restored on mount, or one another pane moved the selection away from, goes home.
  // One that is only looked at (`of`) is `LookArea`'s: it opens the project when its folder is here.
  const env = route && !of && route.at !== 'start' && route.at !== 'setup' ? route.env : null
  const state = status && env ? envState(status, env) : null
  const want = state === 'switching' ? env : null
  const asked = useRef<string | null>(null)
  useEffect(() => {
    // Not of the route that a `panels.open` is about to change: in a pane that mounts with it, both are said at once.
    if (state === 'selected' && (!ctxId || ctxId === seen)) navigated.current = false
    if (!want) {
      asked.current = null
      return
    }
    if (!navigated.current) {
      // This pane was left on another environment than the one this tab is on now: the person lands on that one, told.
      const now = status?.project?.environment?.name
      const note = `${now} was opened in another tab or window.`
      setStored(now ? { at: 'env', env: '', note } : { at: 'env', env: '' })
      return
    }
    const p = status?.project
    if (asked.current === want || !p?.workspace) return
    asked.current = want
    void call('env', 'iii-cloud::project::use', {
      path: p.path,
      environment_id: want,
      mode: p.workspace.mode,
    }).then((out) => {
      if (out === null) setStored({ at: 'env', env: '' })
    })
    // `stored`: a move to the environment in use is over at once, and asks for nothing when another takes its place.
  }, [want, state, stored])

  let body: React.ReactNode
  if (!status || !route) {
    body = (
      <PageMain className="iii-cloud-main">
        <div className="iii-cloud-body">
          {error ? (
            <Notice
              variant="alert"
              headline="The iii cloud worker is not answering"
              detail="Open the console's Workers page to see if iii-cloud runs. This page keeps trying."
              action={<RetryButton label="Try again" onRetry={() => refresh(true)} />}
            />
          ) : loaded ? (
            <EmptyState icon={Cloud} title="No status yet" description="The iii-cloud worker has not reported." />
          ) : (
            <Skeleton className="iii-cloud-skeleton" />
          )}
        </div>
      </PageMain>
    )
  }
  // Add a project is a sheet over Projects once there is a Projects to go back to; the first sign-in is its own panel.
  const overStart = !!status && route?.at === 'setup' && !setupSignedOut(status) && !!setupCancel(route, status)
  const notes = (
    <>
      {agentHere ? <LaunchNote host={host} check={status.check?.id} /> : null}
      {agentHere ? <ChatDidntStart host={host} status={status} /> : null}
      {status?.reset && route?.at !== 'start' && !overStart ? (
        <div className="iii-cloud-body">
          <ResetNotice host={host} status={status} />
        </div>
      ) : null}
      {status && route && keptSignedOut(route, status) ? (
        <div className="iii-cloud-body">
          <Notice
            variant="warn"
            headline="You were signed out of iii cloud"
            detail="What you typed is still here. Sign in again, then save it."
          />
          <ConnectView host={host} connection={status.connection} />
        </div>
      ) : null}
      {actionError ? (
        <div className="iii-cloud-body">
          <ErrorPanel error={actionError} />
        </div>
      ) : null}
    </>
  )
  if (status && route && route.at === 'start') {
    const props: Omit<AreaProps, 'route'> = { host, status, go, narrow, paneKey, workingDir }
    // Home is the cloud's frame too (its header and its tabs); the mini chat belongs to a project's places.
    return (
      <PageShell ref={ref} className="iii-cloud-shell" data-narrow={narrow ? '' : undefined} onKeyDown={onSlash}>
        <ProjectShell
          host={host}
          status={status}
          route={route}
          go={go}
          narrow={narrow}
          side={panelSide}
          onClose={onRequestClose}
          notes={notes}
        >
          <Guard host={host} what="This part of the page" resetOn={JSON.stringify(route)}>
            <StartArea {...props} route={route} />
          </Guard>
        </ProjectShell>
      </PageShell>
    )
  }
  if (status && route?.at === 'env' && of) {
    // Home's frame: the header's switchers keep saying the project in use, which this is not.
    return (
      <PageShell ref={ref} className="iii-cloud-shell" data-narrow={narrow ? '' : undefined} onKeyDown={onSlash}>
        <ProjectShell
          host={host}
          status={status}
          route={{ at: 'start' }}
          go={go}
          narrow={narrow}
          side={panelSide}
          onClose={onRequestClose}
          notes={notes}
        >
          <Guard host={host} what="This part of the page" resetOn={JSON.stringify(route)}>
            <LookArea
              host={host}
              status={status}
              route={{ ...route, of }}
              go={go}
              refresh={() => refresh(true)}
              arrived={navigated}
            />
          </Guard>
        </ProjectShell>
      </PageShell>
    )
  }
  if (status && route && route.at === 'setup' && overStart) {
    const props: Omit<AreaProps, 'route'> = { host, status, go, narrow, paneKey, workingDir }
    const home: Route = { at: 'start' }
    return (
      <PageShell ref={ref} className="iii-cloud-shell" data-narrow={narrow ? '' : undefined} onKeyDown={onSlash}>
        <ProjectShell
          host={host}
          status={status}
          route={home}
          go={go}
          narrow={narrow}
          side={panelSide}
          onClose={onRequestClose}
          notes={notes}
        >
          <Guard host={host} what="This part of the page" resetOn={JSON.stringify(route)}>
            <StartArea {...props} route={home} />
            <SetupArea {...props} route={route} over />
          </Guard>
        </ProjectShell>
      </PageShell>
    )
  }
  if (status && route && route.at !== 'setup' && route.at !== 'start') {
    const props: Omit<AreaProps, 'route'> = { host, status, go, narrow, paneKey, workingDir }
    // A project's places share its frame: the header, the scope tabs, the environments' deployments.
    return (
      <PageShell ref={ref} className="iii-cloud-shell" data-narrow={narrow ? '' : undefined} onKeyDown={onSlash}>
        <WithMiniChat host={host} status={status} go={go} route={route} narrow={narrow}>
          <ProjectShell
            host={host}
            status={status}
            route={route}
            go={go}
            narrow={narrow}
            side={panelSide}
            onClose={onRequestClose}
            notes={notes}
          >
            <Guard host={host} what="This part of the page" resetOn={JSON.stringify(route)}>
              {route.at === 'deploy' ? (
                <DeployArea key={route.env} {...props} route={route} />
              ) : (
                <ManageArea {...props} route={route} />
              )}
            </Guard>
          </ProjectShell>
        </WithMiniChat>
      </PageShell>
    )
  }
  if (status && route) {
    const props: Omit<AreaProps, 'route'> = { host, status, go, narrow, paneKey, workingDir }
    body = (
      <PageBody side={panelSide} className="iii-cloud-pagebody">
        {route.at === 'setup' ? <SetupArea {...props} route={route} /> : null}
      </PageBody>
    )
  }

  return (
    <PageShell ref={ref} className="iii-cloud-shell" data-narrow={narrow ? '' : undefined} onKeyDown={onSlash}>
      {/* Signed out or on the first project: the cloud's header with the mark alone (no Home, no switchers, no tabs yet). */}
      <CloudHeader
        narrow={narrow}
        switchers={null}
        account={
          status && status.connection.status === 'connected' ? (
            <span className="cl-head-who">{whoLine(status)}</span>
          ) : null
        }
        onClose={onRequestClose}
      />
      {notes}
      <Guard host={host} what="This part of the page" resetOn={JSON.stringify(route)}>
        {body}
      </Guard>
    </PageShell>
  )
}
