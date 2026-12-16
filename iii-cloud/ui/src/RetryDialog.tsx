// Retry a failed deployment from the page (canvas Env8): the same commit as a new deployment. A retry is the person's
// action: it goes only through `cloudWrite` (the page's own write, denied to agents), like a rollback.
import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ArrowRight, Check, Info, Lock, RotateCw } from '@iii-workers/icons'
import { useState } from 'react'
import { cloudWrite, useCloud, useDeployments } from './api'
import { TypedConfirm } from './CheckStage'
import { servingOf } from './EnvOverview'
import { dialogWriteKey, hubOf, LOCKED_WHY, settleWriteKey, useLocked } from './hub'
import {
  barParts,
  barTotal,
  failedStage,
  minutesLabel,
  STAGE_GROUPS,
  sha7,
  took,
  usualOf,
  wentLiveOf,
  workerError,
} from './model'
import { Dot, ErrorPanel, Mono, uncommittedCount } from './parts'
import { barScale, StageBar } from './StageBar'
import type { ConfigVersions, Deploy, Status, WorkerError } from './types'

/** "1–3 min": what the last deploys took, shortest to longest; one number when they agree. */
const range = (totals: number[]) => {
  const m = (ms: number) => Math.max(1, Math.round(ms / 60_000))
  const [lo, hi] = [m(Math.min(...totals)), m(Math.max(...totals))]
  return lo === hi ? `${lo} min` : `${lo}–${hi} min`
}

export function RetryDialog({
  host,
  status,
  deploy,
  onClose,
  onDone,
}: {
  host: Host
  status: Status
  /** The failed deployment. */
  deploy: Deploy
  onClose: () => void
  /** After iii cloud accepted the retry: the new deployment's id, when it said. */
  onDone: (newId: string | null) => void
}) {
  const envId = deploy.environment_id
  const locked = useLocked(host, status)
  const env = status.project?.environments.find((e) => e.id === envId)
  const name = env?.name ?? 'this environment'
  const manifest = status.project?.environment?.id === envId ? status.project.environment.manifest : null
  const feed = useDeployments(host, status, envId)
  const serving = servingOf(status, envId, feed.data?.deployments)
  const versions = useCloud<ConfigVersions>(host, status, envId, '/config/versions')
  const [busy, setBusy] = useState(false)
  const [typing, setTyping] = useState(false)
  const [error, setError] = useState<WorkerError | null>(null)
  const mine = status.deploys.filter((d) => d.environment_id === envId)
  const past = wentLiveOf(mine, 5)
  const usual = usualOf(past)
  const now = Date.now()
  const ran = deploy.finished_at ? Date.parse(deploy.finished_at) - Date.parse(deploy.created_at) : 0
  const failedParts = barParts(deploy, usual, now, true)
  const lastFive = STAGE_GROUPS.filter(([k]) => usual[k] != null).map(([k]) => ({
    key: k,
    ms: usual[k],
    state: 'done' as const,
  }))
  const scaleMs = barScale([barTotal(failedParts), barTotal(lastFive)])
  const sha = sha7(deploy.commit.sha)
  const message = deploy.commit.message?.split('\n')[0] ?? ''
  const config = versions.data?.versions.find((v) => v.deployment_id === deploy.id)?.number
  const changed = uncommittedCount(status.project?.checkout.changed_files ?? [])
  const stage = failedStage(deploy)

  /** false: it was refused; the typed-name dialog stays open with the refusal and the name. */
  const confirm = async (): Promise<boolean> => {
    setBusy(true)
    setError(null)
    try {
      const out = await cloudWrite<{ id?: string }>(
        host,
        status,
        envId,
        'POST',
        `/deployments/${deploy.id}/retry`,
        undefined,
        dialogWriteKey('retry', deploy.id),
      )
      const id = typeof out?.id === 'string' ? out.id : null
      // The answer is the new deployment: the worker records it and follows it, then the page does.
      if (id) {
        await host.iii.call('iii-cloud::watch', { deployment_id: id }).catch(() => undefined)
        await hubOf(host).refresh(false)
      }
      settleWriteKey('retry', deploy.id)
      onDone(id)
      return true
    } catch (err) {
      settleWriteKey('retry', deploy.id, err)
      setError(workerError(err, errorCode(err), errorMessage(err)))
      return false
    } finally {
      setBusy(false)
    }
  }

  const row = (key: string, icon: 'same' | 'not', children: React.ReactNode) => (
    <li key={key} className="iii-cloud-rb-item" data-kind={icon === 'same' ? 'back' : 'stay'}>
      {icon === 'same' ? <Check size={16} aria-hidden /> : <Lock size={16} aria-hidden />}
      <span>{children}</span>
    </li>
  )

  return (
    <Dialog open onOpenChange={(o) => (o || busy ? undefined : onClose())}>
      <DialogContent className="iii-cloud-rb" showCloseButton={false}>
        <div className="iii-cloud-rb-head">
          <DialogTitle>{`Retry #${deploy.number} on ${name}?`}</DialogTitle>
          <DialogDescription>
            {`iii cloud deploys the same commit again as a new deployment. ${serving ? `${name} keeps serving #${serving.number} until it is live.` : `Nothing is live on ${name} yet.`}`}
          </DialogDescription>
        </div>

        <div className="iii-cloud-rb-well">
          <div className="iii-cloud-rb-pair">
            <div className="iii-cloud-rb-card">
              <span className="iii-cloud-desc">Failed</span>
              <span className="iii-cloud-rb-id">
                <span className="iii-cloud-mono iii-cloud-rb-num">#{deploy.number}</span>
                <span className="iii-cloud-mono iii-cloud-rb-sha">{sha}</span>
              </span>
              <span className="iii-cloud-rb-msg">{message}</span>
              <span className="iii-cloud-rb-state">
                <Dot tone="alert" />
                {`stopped at ${stage}${ran > 0 ? ` after ${minutesLabel(ran)}` : ''}`}
              </span>
            </div>
            <span className="iii-cloud-rb-arrow">
              <ArrowRight size={20} aria-hidden />
            </span>
            <div className="iii-cloud-rb-card">
              <span className="iii-cloud-desc">Runs again as</span>
              <span className="iii-cloud-rb-id">
                <span className="iii-cloud-rb-num">a new deployment</span>
                <span className="iii-cloud-mono iii-cloud-rb-sha">{sha}</span>
              </span>
              <span className="iii-cloud-rb-msg">{message}</span>
              <span className="iii-cloud-rb-state">
                <Dot tone="ghost" />
                builds from the start
              </span>
            </div>
          </div>
          <div className="iii-cloud-rb-bars">
            <span className="iii-cloud-rb-this">{`#${deploy.number}`}</span>
            <StageBar
              parts={failedParts}
              scaleMs={scaleMs}
              size="card"
              label={`Stages of deployment #${deploy.number}`}
            />
            <span className="iii-cloud-mono iii-cloud-rb-time">{ran > 0 ? took(ran) : ''}</span>
            {lastFive.length ? (
              <>
                <span className="iii-cloud-desc">{`${name}'s last ${past.length === 1 ? 'one' : past.length === 5 ? 'five' : past.length}`}</span>
                <StageBar
                  parts={lastFive}
                  scaleMs={scaleMs}
                  size="card"
                  past
                  label={`The last ${past.length} deploys of ${name}`}
                />
                <span className="iii-cloud-mono iii-cloud-desc iii-cloud-rb-time">
                  {range(past.map((p) => p.total))}
                </span>
              </>
            ) : null}
          </div>
        </div>

        <div className="iii-cloud-rb-lists">
          <div className="iii-cloud-rb-col">
            <span className="iii-cloud-rb-label">{`The same as #${deploy.number}`}</span>
            <ul>
              {row(
                'commit',
                'same',
                <>
                  Commit <Mono>{sha}</Mono>
                </>,
              )}
              {manifest
                ? row(
                    'file',
                    'same',
                    <>
                      Compose file <Mono>{manifest}</Mono>
                    </>,
                  )
                : null}
              {config != null ? row('config', 'same', `Config version ${config}`) : null}
              {row('vars', 'same', 'Secrets & variables, as they are now')}
            </ul>
          </div>
          <div className="iii-cloud-rb-col">
            <span className="iii-cloud-rb-label">Not in it</span>
            <ul>
              {row('after', 'not', `Commits pushed after ${sha}`)}
              {changed
                ? row(
                    'folder',
                    'not',
                    `The ${changed === 1 ? '1 uncommitted change' : `${changed} uncommitted changes`} in your folder`,
                  )
                : null}
            </ul>
          </div>
        </div>

        <div className="iii-cloud-rb-pad iii-cloud-rb-note" role="note">
          <Info size={16} aria-hidden />
          <span className="iii-cloud-desc">
            {`A retry runs the code again as it is. If #${deploy.number} failed because of the code, it fails the same way: ask your agent to fix it instead.`}
          </span>
        </div>
        {error ? (
          <div className="iii-cloud-rb-pad">
            <ErrorPanel error={error} />
          </div>
        ) : null}

        <div className="iii-cloud-rb-foot">
          <span className="iii-cloud-desc iii-cloud-rb-only">Only you can confirm this. Your agent can't.</span>
          {locked ? (
            <span className="iii-cloud-desc" role="status">
              {LOCKED_WHY}
            </span>
          ) : null}
          <Button variant="secondary" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            disabled={busy || locked}
            onClick={() => (env?.production ? setTyping(true) : void confirm())}
          >
            <RotateCw size={16} aria-hidden />
            Retry as a new deployment
          </Button>
        </div>
        {env?.production ? (
          <TypedConfirm
            open={typing}
            onOpenChange={setTyping}
            name={name}
            title={`Retry #${deploy.number} on ${name}?`}
            description={`${name} is production. iii cloud deploys the same commit again as a new deployment.`}
            confirmLabel="Retry as a new deployment"
            busyLabel="Retrying…"
            onConfirm={confirm}
            error={error ? <ErrorPanel error={error} /> : null}
            locked={locked ? LOCKED_WHY : null}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  )
}
