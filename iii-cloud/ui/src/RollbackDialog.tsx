// Roll back from the page (canvas "Next", board 3): what comes back, what stays, how long it takes, and the person's
// confirmation. A rollback is the person's action: it goes only through `cloudWrite` (the page's own write, denied to
// agents), and the agent has no function that reaches it.
import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Skeleton } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ArrowRight, Lock, RotateCcw } from '@iii-workers/icons'
import { useState } from 'react'
import { cloudWrite, useCloud } from './api'
import { TypedConfirm } from './CheckStage'
import { servingOf } from './EnvOverview'
import { dialogWriteKey, isTransportError, LOCKED_WHY, settleWriteKey, useLocked } from './hub'
import {
  barParts,
  barTotal,
  cap,
  dealtIn,
  STAGE_GROUPS,
  sha7,
  took,
  usualOf,
  wentLiveOf,
  when,
  workerError,
} from './model'
import { Dot, ErrorPanel, Notice, Spinner } from './parts'
import { barScale, StageBar } from './StageBar'
import type { CloudDeployment, DeploymentList, RollbackPreview, Status, WorkerError } from './types'

/** "12 h", "40 min": how long, coarsely. */
const span = (ms: number) =>
  ms >= 3_600_000 ? `${Math.round(ms / 3_600_000)} h` : ms >= 60_000 ? `${Math.round(ms / 60_000)} min` : took(ms)

export function RollbackDialog({
  host,
  status,
  envId,
  target,
  cloud,
  restarting,
  onClose,
  onDone,
  onSeeDeployments,
}: {
  host: Host
  status: Status
  envId: string
  /** The deployment that comes back. */
  target: CloudDeployment
  cloud: DeploymentList | null
  /** The workers restarting now, for the Live now card. */
  restarting: string[]
  onClose: () => void
  /** After iii cloud accepted the rollback. */
  onDone: () => void
  /** Opens the environment's Deployments, where a rollback that timed out shows whether it started. */
  onSeeDeployments?: () => void
}) {
  const locked = useLocked(host, status)
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  const serving = servingOf(status, envId, cloud?.deployments)
  const preview = useCloud<RollbackPreview>(host, status, envId, `/deployments/${target.id}/rollback`)
  const [busy, setBusy] = useState(false)
  const [typing, setTyping] = useState(false)
  const [error, setError] = useState<WorkerError | null>(null)
  const production = !!status.project?.environments.find((e) => e.id === envId)?.production
  const mine = status.deploys.filter((d) => d.environment_id === envId)
  const usual = usualOf(wentLiveOf(mine))
  const now = Date.now()

  const servingLocal = serving ? mine.find((d) => d.id === serving.id) : undefined
  const targetLocal = mine.find((d) => d.id === target.id)
  const like = servingLocal ? barParts(servingLocal, usual, now) : []
  // A rollback builds nothing: the stages a deploy usually takes, but the build.
  const back = STAGE_GROUPS.filter(([k]) => k !== 'build' && usual[k] != null).map(([k]) => ({
    key: k,
    ms: usual[k],
    state: 'done' as const,
  }))
  const scaleMs = barScale([barTotal(like), barTotal(back)])
  const message = (m: string | null | undefined) => m?.split('\n')[0] ?? ''
  const wentLive = target.finished_at && serving ? Date.parse(serving.since) - Date.parse(target.finished_at) : 0

  /** false: it was refused; the typed-name dialog stays open with the refusal and the name. */
  const confirm = async (): Promise<boolean> => {
    setBusy(true)
    setError(null)
    try {
      await cloudWrite(
        host,
        status,
        envId,
        'POST',
        `/deployments/${target.id}/rollback`,
        undefined,
        dialogWriteKey('rollback', target.id),
      )
      settleWriteKey('rollback', target.id)
      onDone()
      return true
    } catch (err) {
      settleWriteKey('rollback', target.id, err)
      setError(workerError(err, errorCode(err), errorMessage(err)))
      return false
    } finally {
      setBusy(false)
    }
  }

  const list = (items: string[], icon: 'back' | 'stay') =>
    items.map((i) => (
      <li key={i} className="iii-cloud-rb-item" data-kind={icon}>
        {icon === 'back' ? <RotateCcw size={16} aria-hidden /> : <Lock size={16} aria-hidden />}
        {cap(i)}
      </li>
    ))

  return (
    <Dialog open onOpenChange={(o) => (o || busy ? undefined : onClose())}>
      <DialogContent className="iii-cloud-rb" showCloseButton={false}>
        <div className="iii-cloud-rb-head">
          <DialogTitle>{`Roll back ${env} to #${target.number}?`}</DialogTitle>
          <DialogDescription>
            {`#${target.number} comes back as a new deployment.${serving ? ` ${env} keeps serving #${serving.number} until it is live.` : ''}`}
          </DialogDescription>
        </div>

        <div className="iii-cloud-rb-well">
          <div className="iii-cloud-rb-pair">
            {serving ? (
              <div className="iii-cloud-rb-card">
                <span className="iii-cloud-desc">Live now</span>
                <span className="iii-cloud-rb-id">
                  <span className="iii-cloud-mono iii-cloud-rb-num">#{serving.number}</span>
                  <span className="iii-cloud-mono iii-cloud-rb-sha">{sha7(serving.sha)}</span>
                </span>
                <span className="iii-cloud-rb-msg">{message(serving.message)}</span>
                <span className="iii-cloud-rb-state">
                  <Dot tone={restarting.length ? 'warn' : 'ok'} />
                  {restarting.length ? `${restarting.join(', ')} restarting` : `live since ${when(serving.since)}`}
                </span>
              </div>
            ) : (
              <div className="iii-cloud-rb-card">
                <span className="iii-cloud-desc">Live now</span>
                <span className="iii-cloud-rb-msg">Nothing is live yet</span>
              </div>
            )}
            <span className="iii-cloud-rb-arrow">
              <ArrowRight size={20} aria-hidden />
            </span>
            <div className="iii-cloud-rb-card">
              <span className="iii-cloud-desc">Comes back</span>
              <span className="iii-cloud-rb-id">
                <span className="iii-cloud-mono iii-cloud-rb-num">#{target.number}</span>
                <span className="iii-cloud-mono iii-cloud-rb-sha">{sha7(target.commit?.sha)}</span>
              </span>
              <span className="iii-cloud-rb-msg">{message(target.commit?.message ?? targetLocal?.commit.message)}</span>
              <span className="iii-cloud-rb-state">
                <Dot tone="ok" />
                {wentLive > 0
                  ? `live ${span(wentLive)} before #${serving?.number}`
                  : `went live ${when(target.finished_at ?? target.created_at)}`}
              </span>
            </div>
          </div>

          {like.length || back.length ? (
            <div className="iii-cloud-rb-bars">
              {like.length ? (
                <>
                  <span className="iii-cloud-desc">{`A deploy, like #${serving?.number}`}</span>
                  <StageBar
                    parts={like}
                    scaleMs={scaleMs}
                    size="card"
                    past
                    label={`Stages of deployment #${serving?.number}`}
                  />
                  <span className="iii-cloud-mono iii-cloud-desc iii-cloud-rb-time">
                    {servingLocal ? dealtIn(servingLocal, now) : took(barTotal(like))}
                  </span>
                </>
              ) : null}
              {back.length ? (
                <>
                  <span className="iii-cloud-rb-this">This rollback</span>
                  <StageBar parts={back} scaleMs={scaleMs} size="card" label="Stages of this rollback" />
                  <span className="iii-cloud-mono iii-cloud-rb-time iii-cloud-rb-this">{`about ${took(Math.round(barTotal(back) / 30_000) * 30_000 || barTotal(back))}`}</span>
                </>
              ) : null}
              <span className="iii-cloud-desc iii-cloud-rb-barnote">{`Nothing to build: iii cloud starts #${target.number}'s images again.`}</span>
            </div>
          ) : (
            <span className="iii-cloud-desc">{`Nothing to build: iii cloud starts #${target.number}'s images again.`}</span>
          )}
        </div>

        {preview.error ? (
          <div className="iii-cloud-rb-pad">
            <ErrorPanel
              error={preview.error}
              action={
                <Button variant="secondary" size="sm" onClick={preview.refetch}>
                  Try again
                </Button>
              }
            />
          </div>
        ) : preview.data ? (
          <>
            <div className="iii-cloud-rb-lists">
              <div className="iii-cloud-rb-col">
                <span className="iii-cloud-rb-label">{`Comes back from #${target.number}`}</span>
                <ul>{list(preview.data.returns, 'back')}</ul>
              </div>
              <div className="iii-cloud-rb-col">
                <span className="iii-cloud-rb-label">Stays as it is now</span>
                <ul>{list(preview.data.stays, 'stay')}</ul>
              </div>
            </div>
            {preview.data.side_effects.map((e) => (
              <div key={e} className="iii-cloud-rb-pad">
                <Notice variant="warn" headline={e} />
              </div>
            ))}
            {preview.data.queue ? <p className="iii-cloud-desc iii-cloud-rb-pad">{preview.data.queue}</p> : null}
          </>
        ) : (
          <div className="iii-cloud-rb-pad">
            <Skeleton className="iii-cloud-skeleton-row" />
          </div>
        )}
        {error ? (
          <div className="iii-cloud-rb-pad">
            <ErrorPanel error={error} />
            {isTransportError(error) ? (
              <p className="iii-cloud-desc" role="status">
                {`It may have started anyway. See Deployments to check whether the rollback to #${target.number} started. `}
                {onSeeDeployments ? (
                  <button
                    type="button"
                    className="iii-cloud-linkbtn"
                    onClick={() => {
                      onClose()
                      onSeeDeployments()
                    }}
                  >
                    See Deployments
                  </button>
                ) : null}
              </p>
            ) : null}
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
            disabled={busy || locked || !preview.data}
            onClick={() => (production ? setTyping(true) : void confirm())}
          >
            {busy ? <Spinner /> : <RotateCcw size={16} aria-hidden />}
            {busy ? 'Rolling back…' : `Roll back to #${target.number}`}
          </Button>
        </div>
        {production ? (
          <TypedConfirm
            open={typing}
            onOpenChange={setTyping}
            name={env}
            title={`Roll back ${env} to #${target.number}?`}
            description={`${env} is production. #${target.number} comes back as a new deployment.`}
            confirmLabel={`Roll back to #${target.number}`}
            busyLabel="Rolling back…"
            onConfirm={confirm}
            error={error ? <ErrorPanel error={error} /> : null}
            locked={locked ? LOCKED_WHY : null}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  )
}
