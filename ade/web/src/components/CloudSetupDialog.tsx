import { Cloud } from '@iii-workers/icons'
import { useCallback, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { useWorkerPresence } from '@/hooks/use-worker-presence'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { awaitFunctions } from '@/lib/onboarding/functions'
import { normalizeErrorMessage } from '@/lib/providers'

const WORKER = 'iii-cloud'

type CloudSetupStage = 'ade' | 'installing'

function report(stage: CloudSetupStage) {
  window.opener?.postMessage({ type: 'iii-cloud:setup', stage }, '*')
}

type ComposeProjectList = {
  projects?: {
    file?: string
    containers?: { container?: string; state?: string }[]
  }[]
}

/** A declared worker can be stopped, where compose::add is intentionally a no-op. */
export function cloudDeclaration(
  list: unknown,
): { file?: string; state: string } | null {
  const projects = (list as ComposeProjectList | null)?.projects
  if (!Array.isArray(projects)) return null
  for (const project of projects) {
    const worker = project.containers?.find(
      (container) => container.container === WORKER,
    )
    if (worker) return { file: project.file, state: worker.state ?? '' }
  }
  return null
}

/** The only mutation in this entry point. It is called by the confirmation button. */
export async function installCloudWorker(
  client: Pick<IiiClient, 'call'>,
): Promise<void> {
  await awaitFunctions(['compose::add'])
  await client.call(
    'compose::add',
    { workers: [WORKER] },
    { timeoutMs: 60_000 },
  )

  const declared = cloudDeclaration(
    await client
      .call('compose::list', {}, { timeoutMs: 10_000 })
      .catch(() => null),
  )
  if (
    declared &&
    !['starting', 'restarting', 'ready'].includes(declared.state)
  ) {
    const result = await client.call<{
      status?: string
      error?: { message?: string } | null
    }>(
      'compose::up',
      { ...(declared.file ? { file: declared.file } : {}), container: WORKER },
      { timeoutMs: 600_000 },
    )
    if (result?.status === 'failed')
      throw new Error(result.error?.message || 'Could not start iii-cloud')
  }
}

export function CloudSetupDialog({
  open,
  onOpenChange,
  onReady,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  onReady: () => void
}) {
  const worker = useWorkerPresence({
    workerName: WORKER,
    watchFnId: 'ade::iii-cloud-setup-watch',
    enabled: true,
  })
  const [installing, setInstalling] = useState(false)
  const [waiting, setWaiting] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (open) report('ade')
  }, [open])

  useEffect(() => {
    if (!open || !worker.present) return
    onReady()
  }, [open, worker.present, onReady])

  const install = useCallback(() => {
    setInstalling(true)
    setWaiting(false)
    setError(null)
    report('installing')
    void getIiiClient()
      .then(installCloudWorker)
      .then(() => {
        setInstalling(false)
        setWaiting(true)
      })
      .catch((reason) => {
        setInstalling(false)
        setError(normalizeErrorMessage(reason))
      })
  }, [])

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <div className="flex items-center gap-2 pr-8">
          <Cloud className="size-5 text-primary" aria-hidden />
          <DialogTitle>Connect this computer to iii cloud</DialogTitle>
        </div>
        <DialogDescription>
          The iii-cloud worker runs with your local Harness. It checks this
          computer's project before anything is deployed and keeps your cloud
          sign-in on this machine.
        </DialogDescription>
        {waiting ? (
          <p className="text-sm text-muted-foreground" role="status">
            The Compose project accepted iii-cloud. Waiting for the worker to
            connect.
          </p>
        ) : null}
        {error ? (
          <p className="text-sm text-destructive" role="alert">
            {error}
          </p>
        ) : null}
        <DialogFooter>
          <Button
            variant="secondary"
            onClick={() => onOpenChange(false)}
            disabled={installing}
          >
            Cancel
          </Button>
          <Button
            onClick={install}
            disabled={worker.loading || installing}
            aria-busy={installing || undefined}
          >
            {installing
              ? 'Installing iii-cloud…'
              : error
                ? 'Try again'
                : waiting
                  ? 'Retry installation'
                  : 'Install and continue'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
