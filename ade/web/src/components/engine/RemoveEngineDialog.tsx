import { useEffect, useId, useState } from 'react'
import { Checkbox } from '@/components/shadcn/checkbox'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import {
  type CloudComputer,
  CloudError,
  cloud,
  computerGone,
} from '@/lib/cloud'
import type { EngineChoice } from '@/lib/engines'

/** What Remove also does to an iii Cloud engine's computer. */
export type CloudRemoval = 'none' | 'stop' | 'delete'

/** What iii Cloud lets this person do to the computer, once read. */
interface Allowed {
  stop: boolean
  delete: boolean
}

function allowedFor(c: CloudComputer): Allowed {
  return {
    stop:
      c.can?.operate !== false &&
      c.state !== 'stopped' &&
      c.state !== 'stopping',
    delete: c.can?.delete === true,
  }
}

const NOTHING: Allowed = { stop: false, delete: false }

/**
 * "Remove engine?". For an iii Cloud engine it also offers to stop or
 * delete the computer, each only when iii Cloud allows it: Remove alone
 * only forgets the address, so a teammate's shared computer is never
 * deleted by a tidy-up.
 */
export function RemoveEngineDialog({
  engine,
  current,
  onRemoved,
  onClose,
}: {
  engine: EngineChoice | null
  /** The tab is on this engine: removing it moves the tab home. */
  current: boolean
  /** Forget it here (after the cloud action, when one was ticked). */
  onRemoved: (engine: EngineChoice) => void
  onClose: () => void
}) {
  const ids = useId()
  const ref = engine?.saved?.cloud
  const [allowed, setAllowed] = useState<Allowed>(NOTHING)
  const [action, setAction] = useState<CloudRemoval>('none')

  useEffect(() => {
    setAllowed(NOTHING)
    setAction('none')
    if (!ref) return
    let live = true
    void cloud.computer(ref.team, ref.computer).then(
      (c) => {
        if (live) setAllowed(allowedFor(c))
      },
      // Gone, signed out or offline: nothing to offer.
      () => undefined,
    )
    return () => {
      live = false
    }
  }, [ref])

  const where = current ? ' and moves this tab to this ADE’s engine' : ''
  const description =
    action === 'delete'
      ? `iii Cloud deletes the computer and, 7 days later, its disk. This can’t be undone.`
      : action === 'stop'
        ? `The ADE forgets it${where}, and iii Cloud stops the computer. You can start it again from iii Cloud.`
        : ref
          ? `The ADE forgets it${where}. The computer stays in iii Cloud as it is.`
          : `The ADE forgets its address, its access token and what this browser kept for it${where}. Nothing on the engine changes.`

  const option = (value: 'stop' | 'delete', label: string) => (
    <span className="flex items-center gap-2.5 text-sm text-ink">
      <Checkbox
        id={`${ids}-${value}`}
        checked={action === value}
        // One of the two at most: deleting already stops it.
        onCheckedChange={(checked) => setAction(checked ? value : 'none')}
      />
      <label htmlFor={`${ids}-${value}`}>{label}</label>
    </span>
  )

  return (
    <ConfirmDialog
      open={engine !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      title="Remove engine?"
      description={
        <>
          {description}
          {allowed.stop || allowed.delete ? (
            <span className="mt-4 flex flex-col gap-3">
              {allowed.stop
                ? option('stop', 'Also stop it in iii Cloud')
                : null}
              {allowed.delete
                ? option('delete', 'Also delete it in iii Cloud')
                : null}
            </span>
          ) : null}
        </>
      }
      confirmLabel={
        action === 'delete'
          ? 'Remove and delete'
          : action === 'stop'
            ? 'Remove and stop'
            : 'Remove'
      }
      busyLabel={action === 'delete' ? 'Deleting' : 'Stopping'}
      tone="danger"
      onConfirm={() => {
        if (!engine) return
        if (action === 'none' || !ref) {
          onRemoved(engine)
          return
        }
        return (async () => {
          try {
            if (action === 'delete') await cloud.remove(ref.team, ref.computer)
            else await cloud.power(ref.team, ref.computer, 'stop')
          } catch (error) {
            // Already deleted there: what was asked is done.
            if (!computerGone(error)) {
              throw new Error(
                error instanceof CloudError
                  ? error.text
                  : 'iii Cloud couldn’t answer. Try again.',
              )
            }
          }
          onRemoved(engine)
        })()
      }}
    />
  )
}
