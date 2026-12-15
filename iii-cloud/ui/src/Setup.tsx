// First time and Add a project: sign in once, then the Add a project flow (AddFlow). The check, the values, the
// review and "live" are Deploy's.

import type { Host } from '@iii-dev/console-ui'
import { Button, PageMain } from '@iii-dev/console-ui'
import { AddFlow } from './AddFlow'
import { ConnectView } from './ConnectView'
import { useActions } from './hub'
import { needsConnect, signInRequired } from './model'
import { Notice, PathBar } from './parts'
import { type AreaProps, pathOf, type Route, type RouteAt } from './route'
import type { Status } from './types'

/** Signed out, or signed in on an expired sign-in: the sign-in comes first. */
export const setupSignedOut = (status: Status) =>
  needsConnect(status) || (status.connection.status !== 'connected' && signInRequired(status))

/** Leaving Add a project goes back to Projects once there is a project to go back to. */
export const setupCancel = (route: RouteAt<'setup'>, status: Status): Route | null =>
  route.adding || status.project?.workspace || status.recent_projects?.length ? { at: 'start' } : null

/**
 * First time, from the route: sign in until the person is signed in, then add the project, as a sheet. `over`: the
 * page is drawn under it (Projects), so the sheet needs no main of its own.
 */
export function SetupArea(props: AreaProps<RouteAt<'setup'>> & { over?: boolean }) {
  const { host, status, route, go, narrow, over, ...rest } = props
  const signedOut = setupSignedOut(status)
  const cancel = setupCancel(route, status)
  if (!signedOut) {
    const add = (
      <AddFlow
        {...rest}
        host={host}
        status={status}
        go={go}
        narrow={narrow}
        route={route.newProject && status.project?.workspace ? { ...route, adding: true } : route}
        cancel={cancel}
      />
    )
    return over ? add : <PageMain className="iii-cloud-main">{add}</PageMain>
  }
  return (
    <PageMain className="iii-cloud-main">
      <PathBar path={pathOf(route, status)} status={status} route={route} go={go} narrow={narrow} rule />
      <div className="iii-cloud-setup" data-step="signin">
        <SignIn host={host} status={status} cancel={cancel} go={go} />
      </div>
    </PageMain>
  )
}

function SignIn({
  host,
  status,
  cancel,
  go,
}: {
  host: Host
  status: Status
  cancel: Route | null
  go: (r: Route) => void
}) {
  const actions = useActions(host)
  if (needsConnect(status))
    return <ConnectView host={host} connection={status.connection} onCancel={cancel ? () => go(cancel) : undefined} />
  return (
    <>
      <h2 className="iii-cloud-setup-title">Sign in to iii cloud</h2>
      <Notice
        variant="warn"
        headline="Your sign-in expired"
        detail="iii cloud no longer accepts it. Sign in again, then this page goes on by itself."
        action={
          <Button
            size="sm"
            variant="primary"
            disabled={actions.busy === 'connect'}
            onClick={() => actions.call('connect', 'iii-cloud::connect', { method: 'browser' })}
          >
            Sign in again
          </Button>
        }
      />
    </>
  )
}
