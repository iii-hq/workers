import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useActions } from './hub'
import { Notice } from './parts'
import type { Route } from './route'
import type { RecentProject, Status } from './types'

export type CloudSetupContext = {
  type: 'iii-cloud:project'
  userId: string
  teamId: string
  projectId: string
  environmentId: string
  repository?: string
  starter?: boolean
}

export type CloudSetupStage = 'worker' | 'connected' | 'project' | 'checked' | 'deployed'

const text = (value: unknown) => (typeof value === 'string' && value.length > 0 ? value : null)

/** Public for a focused contract test. Unknown fields are ignored; all three ids are required. */
export function parseCloudSetupContext(value: unknown): CloudSetupContext | null {
  if (!value || typeof value !== 'object') return null
  const data = value as Record<string, unknown>
  const userId = text(data.userId)
  const teamId = text(data.teamId)
  const projectId = text(data.projectId)
  const environmentId = text(data.environmentId)
  if (data.type !== 'iii-cloud:project' || !userId || !teamId || !projectId || !environmentId) return null
  const repository = text(data.repository)
  return {
    type: 'iii-cloud:project',
    userId,
    teamId,
    projectId,
    environmentId,
    ...(repository ? { repository } : {}),
    ...(data.starter === true ? { starter: true } : {}),
  }
}

export function cloudOrigin(url: string): string | null {
  try {
    return new URL(url).origin
  } catch {
    return null
  }
}

export function cloudSetupContextFromEvent(
  event: Pick<MessageEvent, 'source' | 'origin' | 'data'>,
  opener: WindowProxy,
  origin: string,
): CloudSetupContext | null {
  if (event.source !== opener || event.origin !== origin) return null
  return parseCloudSetupContext(event.data)
}

function selectedMatches(status: Status, context: CloudSetupContext): boolean {
  const project = status.project
  return (
    project?.cloud_project?.id === context.projectId &&
    project.team?.id === context.teamId &&
    (!context.repository || project.repository === context.repository)
  )
}

function recentMatch(status: Status, context: CloudSetupContext): RecentProject | null {
  return (
    status.recent_projects?.find(
      (project) =>
        project.cloud_project_id === context.projectId &&
        (!project.team_id || project.team_id === context.teamId) &&
        (!context.repository || project.repository === context.repository),
    ) ?? null
  )
}

export function cloudSetupAccountMatches(status: Status, context: CloudSetupContext): boolean {
  return (
    status.connection.user?.id === context.userId && status.connection.teams.some((team) => team.id === context.teamId)
  )
}

export function useCloudSetupBridge(status: Status | null) {
  const [context, setContext] = useState<CloudSetupContext | null>(null)
  const sent = useRef(new Set<string>())
  const baseline = useRef<{ check: string | null; readyDeploys: Set<string> }>({
    check: null,
    readyDeploys: new Set(),
  })
  const accepted = useRef<string | null>(null)
  const origin = status ? cloudOrigin(status.connection.cloud_url) : null
  const opener = typeof window === 'undefined' ? null : window.opener

  const report = useCallback(
    (stage: CloudSetupStage, extra: Record<string, unknown> = {}) => {
      if (!opener || !origin) return false
      const key = `${stage}:${JSON.stringify(extra)}`
      if (sent.current.has(key)) return true
      opener.postMessage({ type: 'iii-cloud:setup', stage, ...extra }, origin)
      sent.current.add(key)
      return true
    },
    [opener, origin],
  )

  useEffect(() => {
    if (!status || !opener || !origin) return
    const receive = (event: MessageEvent) => {
      const next = cloudSetupContextFromEvent(event, opener, origin)
      if (next && cloudSetupAccountMatches(status, next)) {
        const key = JSON.stringify(next)
        if (accepted.current === key) return
        accepted.current = key
        baseline.current = {
          check: status.check?.id ?? null,
          readyDeploys: new Set(
            status.deploys.filter((deploy) => deploy.outcome === 'ready').map((deploy) => deploy.id),
          ),
        }
        setContext(next)
      }
    }
    window.addEventListener('message', receive)
    report('worker')
    return () => window.removeEventListener('message', receive)
  }, [status, opener, origin, report])

  useEffect(() => {
    if (status?.connection.status === 'connected') report('connected')
    if (!status || !context) return
    if (context.starter) {
      if (
        status.connection.status === 'connected' &&
        status.connection.teams.some((team) => team.id === context.teamId)
      )
        report('project')
      return
    }
    if (!selectedMatches(status, context)) return
    const sameEnvironment = status.project?.environment?.id === context.environmentId
    if (sameEnvironment) {
      report('project')
      if (status.check?.environment_id === context.environmentId && status.check.id !== baseline.current.check)
        report('checked')
      if (
        status.deploys.some(
          (deploy) =>
            deploy.environment_id === context.environmentId &&
            deploy.outcome === 'ready' &&
            !baseline.current.readyDeploys.has(deploy.id),
        )
      )
        report('deployed')
    }
  }, [status, context, report])

  const review = useCallback(
    (uploadId: string) => {
      const delivered = report('checked', { uploadId })
      if (delivered) window.opener?.focus()
      return delivered
    },
    [report],
  )

  return useMemo(() => ({ context, origin, report, review }), [context, origin, report, review])
}

/** A cloud message names the target. The person still chooses the local folder or confirms a project switch. */
export function CloudSetupNotice({
  host,
  status,
  context,
  go,
}: {
  host: Host
  status: Status
  context: CloudSetupContext
  go: (route: Route) => void
}) {
  const actions = useActions(host)
  if (context.starter || status.connection.status !== 'connected') return null
  if (!cloudSetupAccountMatches(status, context))
    return (
      <Notice
        variant="warn"
        headline="This iii cloud account cannot open the requested project"
        detail="Switch to the account that owns the project, then continue from iii cloud again."
      />
    )

  const current = selectedMatches(status, context)
  const sameEnvironment = status.project?.environment?.id === context.environmentId
  if (current && sameEnvironment) return null
  const recent = recentMatch(status, context)

  return (
    <Notice
      variant="info"
      headline="Continue the project you chose in iii cloud"
      detail={
        recent || current
          ? 'Confirm before this machine changes its selected project or environment.'
          : 'Choose the local folder for this cloud project. The worker verifies its repository before linking it.'
      }
      action={
        recent || current ? (
          <Button
            size="sm"
            variant="secondary"
            disabled={!!actions.busy}
            onClick={() => {
              const path = recent?.path ?? status.project!.path
              const mode = recent?.mode ?? status.project!.workspace?.mode ?? 'worktree'
              void actions
                .call('cloud-setup', 'iii-cloud::project::use', {
                  path,
                  cloud_project_id: context.projectId,
                  environment_id: context.environmentId,
                  mode,
                })
                .then((used) => used !== null && go({ at: 'env', env: context.environmentId }))
            }}
          >
            Open this project
          </Button>
        ) : (
          <Button
            size="sm"
            variant="secondary"
            onClick={() => go({ at: 'setup', adding: true, cp: context.projectId })}
          >
            Choose local folder
          </Button>
        )
      }
    />
  )
}
