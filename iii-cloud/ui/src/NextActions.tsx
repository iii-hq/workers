// What the Next card's buttons do beyond one click: a failed deployment's three ways on, and promoting one
// environment's branch into another's.

import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { GitPullRequest, RotateCw } from 'lucide-react'
import { useState } from 'react'
import { useCloud, useDeployments } from './api'
import { between } from './commits'
import { type Promote, servingOf } from './EnvOverview'
import { FixButton, fixCheck } from './FailureCard'
import { hubOf, useActions, useLocked } from './hub'
import { ErrorPanel, Mono } from './parts'
import type { Route } from './route'
import type { CloudCommit, CommitFeed, Deploy, Health, LogHistogram, Promoted, Status } from './types'

type Serving = { number: number; sha: string }

/**
 * The commits of a failed deployment's branch that what serves doesn't have, from iii cloud's `/commits`: null until
 * they are read, and while the list doesn't reach both commits (it holds the latest only): then there is no count.
 */
export function useMissing(
  host: Host,
  status: Status,
  envId: string,
  failed: Deploy | null,
  serving: Serving | null,
): { read: boolean; commits: CloudCommit[] | null } {
  const list = useCloud<CommitFeed>(host, status, envId, failed && serving ? '/commits' : null)
  return {
    read: !!list.data,
    commits: list.data && failed && serving ? between(list.data.commits, failed.commit.sha, serving.sha) : null,
  }
}

/**
 * What production would take from dev: the other environment's serving deployment, its commits above production's,
 * and whether it ran clean (restarts, errors) since it went live. All pushed or read on a change, never polled.
 * ponytail: the first environment that isn't production; with several, pick one.
 */
export function usePromote(host: Host, status: Status, envId: string, serving: Serving | null): Promote | null {
  const envs = status.project?.environments ?? []
  const to = envs.find((e) => e.id === envId)
  const from = to?.production ? envs.find((e) => !e.production) : undefined
  const feed = useDeployments(host, status, from?.id ?? null)
  const dev = from ? servingOf(status, from.id, feed.data?.deployments) : null
  const on = !!from && !!to && !!dev
  const fromId = from?.id ?? null
  // Nothing serves production yet: what dev has over it is what its branch has over `main`'s head.
  const head = useCloud<CommitFeed>(host, status, envId, on && !serving ? '/commits' : null)
  const commits = useCloud<CommitFeed>(host, status, fromId, on ? '/commits' : null)
  const health = useCloud<Health>(host, status, fromId, on ? '/health' : null)
  const histogram = useCloud<LogHistogram>(host, status, fromId, on ? '/logs/histogram' : null)
  const target = serving ?? (head.data?.commits[0] ? { number: null, sha: head.data.commits[0].sha } : null)
  if (!from || !to || !target || !dev || !commits.data) return null
  const ahead = between(commits.data.commits, dev.sha, target.sha)
  if (!ahead?.length) return null
  const since = Date.parse(dev.since)
  const step = (histogram.data?.step_seconds ?? 0) * 1000
  return {
    from: { id: from.id, name: from.name, branch: from.branch },
    to: { id: to.id, name: to.name, branch: to.branch },
    serving: { number: dev.number, sha: dev.sha, since: dev.since },
    target,
    commits: ahead,
    restarts: health.data ? (health.data.workers ?? []).reduce((n, w) => n + (w.restarts ?? 0), 0) : null,
    errors: histogram.data
      ? histogram.data.buckets.filter((b) => Date.parse(b.start) + step > since).reduce((n, b) => n + b.error, 0)
      : null,
  }
}

/** Read its logs, retry it (the person's write), or hand it to the agent, which comes first: a retry doesn't fix a systemic failure. */
export function FailedActions({
  host,
  status,
  deploy,
  go,
  onRetry,
}: {
  host: Host
  status: Status
  deploy: Deploy
  go: (r: Route) => void
  onRetry: (d: Deploy) => void
}) {
  const locked = useLocked(host, status)
  const fix = fixCheck(status, deploy)
  return (
    <>
      {fix ? (
        <Button variant="secondary" onClick={() => go({ at: 'deploy', env: deploy.environment_id })}>
          Open the check
        </Button>
      ) : null}
      <Button variant="secondary" onClick={() => go({ at: 'logs', env: deploy.environment_id, deploy: deploy.id })}>
        {`Read #${deploy.number}'s logs`}
      </Button>
      <FixButton host={host} status={status} deploy={deploy} go={go} />
      <Button variant="ghost" disabled={locked} onClick={() => onRetry(deploy)}>
        <RotateCw size={16} aria-hidden />
        {`Retry #${deploy.number}`}
      </Button>
    </>
  )
}

/**
 * "Open a pull request with dev's #21": the worker runs the person's `gh` (iii-cloud::promote, denied to agents).
 * What comes back stays here as a link; the merge and the deploy are the pull-request flow's, after it.
 */
export function PromoteAction({ host, status, promote }: { host: Host; status: Status; promote: Promote }) {
  const { call, busy, error } = useActions(host)
  const locked = useLocked(host, status)
  const [made, setMade] = useState<Promoted | null>(null)
  const open = async () => {
    const out = await call<Promoted>('promote', 'iii-cloud::promote', {
      from_environment_id: promote.from.id,
      to_environment_id: promote.to.id,
    })
    if (out) {
      setMade(out)
      void hubOf(host).refresh(false)
    }
  }
  return (
    <div className="iii-cloud-promote">
      {made ? (
        <Button variant="primary" asChild>
          <a href={made.url} target="_blank" rel="noreferrer">
            <GitPullRequest size={16} aria-hidden />
            {`Open pull request #${made.number}`}
            <span className="iii-cloud-cs-sr"> (opens in a new tab)</span>
          </a>
        </Button>
      ) : (
        <Button variant="primary" disabled={locked || busy === 'promote'} onClick={() => void open()}>
          <GitPullRequest size={16} aria-hidden />
          {`Open a pull request with ${promote.from.name}'s #${promote.serving.number}`}
        </Button>
      )}
      <span className="iii-cloud-desc">
        {made ? (made.created ? 'Opened from ' : 'Already open, from ') : 'From '}
        <Mono>{promote.from.branch}</Mono>
        {` into ${promote.to.branch}`}
        {made ? '.' : ', with your GitHub CLI login.'}
        <br />
        Merging it and the deploy stay yours.
      </span>
      {error ? <ErrorPanel error={error} /> : null}
    </div>
  )
}
