// The two places the cloud's tabs add to an environment, with the smallest bodies that hold what the worker already
// had: Activity is the activity list; Settings is the folder (it lived in the old sidebar) and the way to the
// settings in iii cloud. The screens restyle and grow them; the wiring stays.

import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { ExternalLink, FolderOpen } from 'lucide-react'
import * as cl from './cloud'
import { Domains } from './Domains'
import { canOpenIde, openInIde } from './ide'
import { envPageUrl, sourceLabel, tilde } from './model'
import { ActivityList } from './OverviewPanels'
import { NewTabHint } from './parts'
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
  return (
    <div className="cl-ov">
      <cl.PageHead
        eyebrow={env}
        title="Activity"
        sub="Checks on this machine and iii cloud's log of the environment, newest first."
      />
      <ActivityList host={host} status={status} envId={envId} go={go} />
    </div>
  )
}

/** The Settings place: the folder on this machine (Open in IDE, the agent's copy) and the settings in iii cloud. */
export function SettingsPlace({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const project = status.project
  const env = project?.environments.find((e) => e.id === envId)?.name ?? ''
  const url = envPageUrl(status, 'config', env)
  if (!project) return null
  return (
    <>
      <cl.PageHead eyebrow={env} title="Settings" />
      <Domains host={host} status={status} envId={envId} />
      <cl.Panel title="Folder" aria-label="Folder" role="region">
        <cl.Facts>
          <cl.Fact label="Path">
            {canOpenIde(host) ? (
              <button
                type="button"
                className="iii-cloud-linkbtn iii-cloud-mono"
                title={`Open ${project.path} in the IDE`}
                onClick={() => openInIde(host, { type: 'source-control', cwd: project.path })}
              >
                {tilde(project.path)}
              </button>
            ) : (
              <span className="iii-cloud-mono" title={project.path}>
                {tilde(project.path)}
              </span>
            )}
          </cl.Fact>
          {/* The branch the copy follows, named as every place names it (never the copy's own). */}
          {project.workspace?.mode === 'worktree' ? (
            <>
              <cl.Fact label="Branch">{sourceLabel(status, env)}</cl.Fact>
              <cl.Fact label="Your agent">
                {'works in a copy '}
                <span className="iii-cloud-mono" title={project.workspace.path}>
                  {tilde(project.workspace.path)}
                </span>
              </cl.Fact>
            </>
          ) : null}
        </cl.Facts>
        {canOpenIde(host) ? (
          <Button
            variant="secondary"
            size="sm"
            onClick={() => openInIde(host, { type: 'source-control', cwd: project.path })}
          >
            <FolderOpen aria-hidden />
            Open in IDE
          </Button>
        ) : null}
      </cl.Panel>
      {url ? (
        <cl.Panel title="In iii cloud" aria-label="Settings in iii cloud" role="region">
          <p className="iii-cloud-desc">{`${env}'s settings, domains and machines are changed in iii cloud.`}</p>
          <Button asChild variant="secondary" size="sm">
            <a href={url} target="_blank" rel="noreferrer">
              Settings in iii cloud
              <ExternalLink aria-hidden />
              <NewTabHint />
            </a>
          </Button>
        </cl.Panel>
      ) : null}
    </>
  )
}
