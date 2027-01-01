/* The worker that reads these files is not there: offer it, and do nothing
   before the person said yes. */

import { Button, type Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { FileText } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { PaneNotice } from '../PaneNotice'
import type { DocumentError } from './read'
import { bringWorker, onSetupNote, readWorkerState, runningSetup, setupNote, type WorkerState } from './worker'

export function WorkerNotice({
  host,
  name,
  reason,
  waysOn,
  onReady,
}: {
  host: Host
  name: string
  /** The answer that showed that it is missing: a new one asks anew. */
  reason: DocumentError
  waysOn?: ReactNode
  onReady: (pressed: boolean) => void
}) {
  const note = useSyncExternalStore(onSetupNote, setupNote, setupNote)
  const [worker, setWorker] = useState<WorkerState | null | 'asking'>('asking')
  const [failure, setFailure] = useState<string | null>(null)
  const [readyFor, setReadyFor] = useState<DocumentError | null>(null)
  const pressed = useRef(false)
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])

  // biome-ignore lint/correctness/useExhaustiveDependencies: after a failure Compose is asked again
  useEffect(() => {
    let gone = false
    void readWorkerState(host).then((found) => {
      if (!gone) setWorker(found)
    })
    return () => {
      gone = true
    }
  }, [host, failure])

  // Follows whatever setup runs, also one that another document started.
  const setup = note === null ? null : runningSetup()
  // biome-ignore lint/correctness/useExhaustiveDependencies: a setup is followed once
  useEffect(() => {
    if (setup === null) return
    // Its last note goes before it ends, so this effect must not let go then:
    // only the pane going does.
    setup.then(
      () => {
        if (!alive.current) return
        setReadyFor(reason)
        onReady(pressed.current)
      },
      (error: unknown) => {
        if (alive.current) setFailure(errorMessage(error).slice(0, 300))
      },
    )
  }, [setup])

  const busy = note !== null || readyFor === reason
  const offered = worker === 'asking' ? null : worker
  const why = 'iii reads Office files with it'
  const detail = busy
    ? (note ?? 'Reading the file…')
    : failure !== null
      ? `That did not work: ${failure}`
      : worker === null
        ? `${why}, and it is not running. Compose, which runs this project’s workers, did not say whether it can be added; the Workers page can.`
        : offered?.is === 'starting'
          ? `${why}. It is starting.`
          : offered?.is === 'stopped'
            ? `${why}. This project has it, but it is stopped.`
            : `${why}, on this machine. This project does not have it yet.`
  const label = { absent: 'Add the document worker', stopped: 'Start the document worker', starting: 'Wait for it' }
  return (
    <PaneNotice
      Icon={FileText}
      title="This file needs the document worker"
      path={name}
      detail={detail}
      actions={
        <>
          {offered !== null ? (
            // Not `disabled`: that would take the keyboard away from it.
            <Button
              type="button"
              variant="secondary"
              size="sm"
              aria-disabled={busy || undefined}
              onClick={() => {
                if (busy) return
                pressed.current = true
                setFailure(null)
                // What becomes of it is told above.
                bringWorker(host, offered).catch(() => {})
              }}
            >
              {label[offered.is]}
            </Button>
          ) : null}
          {waysOn}
        </>
      }
    />
  )
}
