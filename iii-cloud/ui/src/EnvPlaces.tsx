// The two places the cloud's tabs add to an environment, with the smallest bodies that hold what the worker already
// had: Activity is the activity list; Settings is the domains and the way to the settings in iii cloud (the folder
// is the Overview's, canvas b03).

import type { Host } from '@iii-dev/console-ui'
import * as cl from './cloud'
import { Domains } from './Domains'
import { envPageUrl, projectName } from './model'
import { ActivityList, CloudLink } from './OverviewPanels'
import type { Route } from './route'
import type { Status } from './types'

/** The Activity place: this machine's check and iii cloud's log of the environment. */
export function ActivityPlace({
  host,
  status,
  envId,
  go,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
}) {
  const env = status.project?.environments.find((e) => e.id === envId)?.name
  const eyebrow = [projectName(status), env].filter(Boolean).join(' · ')
  return (
    <div className="cl-ov">
      <cl.PageHead
        eyebrow={eyebrow}
        title="Activity"
        sub="Checks on this machine and iii cloud's log of the environment, newest first."
      />
      <ActivityList host={host} status={status} envId={envId} go={go} />
    </div>
  )
}

/** The Settings place: the domains and the way to the settings in iii cloud (the folder is the Overview's). */
export function SettingsPlace({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const project = status.project
  const env = project?.environments.find((e) => e.id === envId)?.name ?? ''
  const url = envPageUrl(status, 'config', env)
  if (!project) return null
  return (
    <>
      <cl.PageHead eyebrow={[projectName(status), env].filter(Boolean).join(' · ')} title="Settings" />
      <Domains host={host} status={status} envId={envId} />
      {url ? (
        <cl.Panel
          title="In iii cloud"
          end={<CloudLink href={url}>Settings in iii cloud</CloudLink>}
          aria-label="Settings in iii cloud"
          role="region"
        >
          <p className="iii-cloud-desc">{`${env}'s settings, domains and machines are changed in iii cloud.`}</p>
        </cl.Panel>
      ) : null}
    </>
  )
}
