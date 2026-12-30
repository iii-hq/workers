// The two places the cloud's tabs add to an environment, with the smallest bodies that hold what the worker already
// had: Activity is the activity list; Settings is the domains, what agents may do here and the way to the settings in
// iii cloud (the folder is the Overview's, canvas b03).

import type { Host } from '@iii-dev/console-ui'
import { SettingsRow, Switch } from '@iii-dev/console-ui'
import { useEffect, useId, useState } from 'react'
import * as cl from './cloud'
import { Domains } from './Domains'
import { useActions } from './hub'
import { envPageUrl, projectName } from './model'
import { ActivityList } from './OverviewPanels'
import { ErrorPanel } from './parts'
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

/**
 * What agents may do here without asking: said once for the environment, on this machine, until it is switched off. Never
 * in production, where the person says it to one agent at a time.
 */
function Agents({ host, status, env }: { host: Host; status: Status; env: { id: string; name: string } }) {
  const { call, busy, error } = useActions(host)
  const id = useId()
  const kept = !!status.agents_deploy
  // What the worker answered, until the status says something else than it did: that is the newer word.
  const [said, setSaid] = useState<boolean | null>(null)
  useEffect(() => setSaid(null), [kept])
  const set = async (deploy: boolean) => {
    const out = await call<{ deploy: boolean }>('agents', 'iii-cloud::agents::allow', {
      environment_id: env.id,
      deploy,
    })
    if (out) setSaid(out.deploy)
  }
  return (
    <cl.Panel title="Agents" aria-label="Agents" role="region">
      <div className="iii-cloud-agents-row">
        <SettingsRow
          label={<label htmlFor={id}>Agents can deploy here</label>}
          description={`Any agent on this machine can deploy a commit to ${env.name} once its check is ready, without asking you. That includes creating what the compose file asks for, such as a database.`}
          control={
            <Switch
              id={id}
              checked={said ?? kept}
              disabled={busy !== null}
              onChange={(event) => void set(event.currentTarget.checked)}
            />
          }
        />
      </div>
      {error ? <ErrorPanel error={error} /> : null}
    </cl.Panel>
  )
}

/** The Settings place: the domains, what agents may do and the way to the settings in iii cloud (the folder is the Overview's). */
export function SettingsPlace({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const project = status.project
  const found = project?.environments.find((e) => e.id === envId)
  const env = found?.name ?? ''
  const url = envPageUrl(status, 'config', env)
  if (!project) return null
  return (
    <>
      <cl.PageHead eyebrow={[projectName(status), env].filter(Boolean).join(' · ')} title="Settings" />
      <Domains host={host} status={status} envId={envId} />
      {found && !found.production ? <Agents key={envId} host={host} status={status} env={found} /> : null}
      {url ? (
        <cl.Panel
          title="In iii cloud"
          end={<cl.CloudLink href={url}>Settings in iii cloud</cl.CloudLink>}
          aria-label="Settings in iii cloud"
          role="region"
        >
          <p className="iii-cloud-desc">{`${env}'s settings, domains and machines are changed in iii cloud.`}</p>
        </cl.Panel>
      ) : null}
    </>
  )
}
