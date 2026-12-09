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

/** First time, from the route: sign in until the person is signed in, then add the project. */
export function SetupArea(props: AreaProps<RouteAt<'setup'>>) {
  const { host, status, route, go, narrow } = props
  const signedOut = needsConnect(status) || (status.connection.status !== 'connected' && signInRequired(status))
  // Leaving the sign-in goes back to Projects once there is a project to go back to.
  const cancel: Route | null =
    route.adding || status.project?.workspace || status.recent_projects?.length ? { at: 'start' } : null
  return (
    <PageMain className="iii-cloud-main">
      {signedOut ? (
        <>
          <PathBar path={pathOf(route, status)} status={status} route={route} go={go} narrow={narrow} rule />
          <div className="iii-cloud-setup" data-step="signin">
            <SignIn host={host} status={status} cancel={cancel} go={go} />
          </div>
        </>
      ) : (
        <AddFlow
          {...props}
          route={route.newProject && status.project?.workspace ? { ...route, adding: true } : route}
          cancel={cancel}
        />
      )}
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
