// The dialog an agent's proposal (`iii-cloud::propose`, drawn as a card in the chat) opens on arrival: the page's own
// rollback or retry dialog, once iii cloud's record of the deployment still agrees. The proposal is a few minutes old
// by then, so the deployment is read again: when it moved, this says so and writes nothing.
import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Skeleton } from '@iii-dev/console-ui'
import { useEffect } from 'react'
import { useCloud } from './api'
import { RetryDialog } from './RetryDialog'
import { RollbackDialog } from './RollbackDialog'
import type { Proposed } from './route'
import type { CloudDeployment, DeploymentList, Status } from './types'

/** Why a proposal no longer holds, from the deployment as iii cloud has it now; null while it does. */
export function whyNot(action: Proposed['action'], d: CloudDeployment, env: string): string | null {
  const n = `#${d.number}`
  if (action === 'rollback') {
    if (d.current) return `${n} is what ${env} serves now, so there is nothing to roll back.`
    if (d.status !== 'ready' && d.status !== 'replaced')
      return `${n} never went live on ${env} (it is ${d.status}), so it can't be rolled back to.`
    return null
  }
  return d.status === 'failed' || d.status === 'canceled'
    ? null
    : `${n} is not failed or canceled any more (it is ${d.status}), so there is nothing to retry.`
}

function Stale({ title, text, onClose }: { title: string; text: string; onClose: () => void }) {
  return (
    <Dialog open onOpenChange={(o) => (o ? undefined : onClose())}>
      <DialogContent className="iii-cloud-rb" showCloseButton={false}>
        <div className="iii-cloud-rb-head">
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{`${text} Nothing was changed.`}</DialogDescription>
        </div>
        <div className="iii-cloud-rb-foot">
          <Button variant="primary" onClick={onClose}>
            Close
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

export function ProposedDialog({
  host,
  status,
  envId,
  propose,
  cloud,
  restarting,
  onClose,
}: {
  host: Host
  status: Status
  envId: string
  propose: Proposed
  cloud: DeploymentList | null
  restarting: string[]
  /** The dialog is done, however it ended: the route drops the proposal. */
  onClose: () => void
}) {
  const read = useCloud<CloudDeployment>(host, status, envId, `/deployments/${propose.deploy}`)
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  const d = read.data
  // A retry works on the worker's own record of the deployment: ask it to record one it has not seen.
  const known = status.deploys.find((x) => x.id === propose.deploy)
  const record = propose.action === 'retry' && !!d && !known
  useEffect(() => {
    if (record) void host.iii.call('iii-cloud::watch', { deployment_id: propose.deploy }).catch(() => undefined)
  }, [record, host, propose.deploy])

  const title =
    propose.action === 'rollback'
      ? 'This rollback is no longer valid: check again.'
      : 'This retry is no longer valid: check again.'
  if (read.error)
    return (
      <Stale title={title} text={`iii cloud could not read the deployment: ${read.error.message}`} onClose={onClose} />
    )
  if (!d)
    return (
      <Dialog open onOpenChange={(o) => (o ? undefined : onClose())}>
        <DialogContent className="iii-cloud-rb" showCloseButton={false}>
          <DialogTitle>Checking the proposal</DialogTitle>
          <Skeleton className="iii-cloud-skeleton-row" />
        </DialogContent>
      </Dialog>
    )
  const why = whyNot(propose.action, d, env)
  if (why) return <Stale title={title} text={why} onClose={onClose} />
  if (propose.action === 'rollback')
    return (
      <RollbackDialog
        host={host}
        status={status}
        envId={envId}
        target={d}
        cloud={cloud}
        restarting={restarting}
        onClose={onClose}
        onDone={onClose}
      />
    )
  if (!known) return null
  return <RetryDialog host={host} status={status} deploy={known} onClose={onClose} onDone={onClose} />
}
