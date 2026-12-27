import { useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import * as W from '@/lib/agent-registry-words'
import { formatMegabytes } from '@/lib/attachments/from-files'
import {
  answerUnsigned,
  type Install,
  stopInstall,
} from '@/lib/backend/acp-registry'
import { errText } from '@/lib/errors'
import { Actions, Scrolled, Waiting } from './parts'

/** An install that runs or failed. One that is done has a view of its own. */
export function InstallView({
  install,
  now,
  onChange,
  onStopped,
  onAgain,
  onClose,
}: {
  install: Install
  /** The version that stays when this one fails. */
  now: string | null
  onChange: (install: Install) => void
  /** The person ended it: that is no failure to show. */
  onStopped: () => void
  /** Back to its page, which is read anew. */
  onAgain: () => void
  onClose: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** The person said to start it: the step follows a moment later. */
  const [starts, setStarts] = useState(false)
  const { id, name, fingerprint } = install
  const step = install.step === 'unsigned' && starts ? 'starting' : install.step
  // A late answer must not close what the window shows by then.
  const shown = useRef(false)
  useEffect(() => {
    shown.current = true
    return () => {
      shown.current = false
    }
  }, [])

  const ask = async (work: Promise<Install>, stops: boolean) => {
    setBusy(true)
    setError(null)
    try {
      const install = await work
      // One that was just being written down is done instead: the next look
      // at it finds that, with the version it brought.
      if (install.step === 'done') return
      if (!stops) return onChange(install)
      onStopped()
      if (shown.current) onClose()
    } catch (failure) {
      setStarts(false)
      setError(errText(failure))
    } finally {
      setBusy(false)
    }
  }
  const problem = error ? (
    <p role="alert" className="text-sm text-alert">
      {error}
    </p>
  ) : null

  if (step === 'failed') {
    return (
      <>
        <Scrolled label={name}>
          <p role="alert" className="text-pretty text-sm text-ink">
            {install.problem ?? 'It doesn’t say why.'}
          </p>
          <p className="mt-2 text-sm text-ink-faint">
            {now
              ? W.keptOld(now, install.version)
              : install.lost
                ? null
                : W.KEPT_NOTHING}
          </p>
        </Scrolled>
        <Actions>
          <Button type="button" variant="outline" onClick={onClose}>
            Close
          </Button>
          <Button type="button" onClick={onAgain}>
            Look at it again
          </Button>
        </Actions>
      </>
    )
  }
  if (step === 'unsigned') {
    const answer = (start: boolean) => {
      setStarts(start)
      // The no waits until the install has ended, as a stop does.
      void ask(
        start
          ? answerUnsigned(id, fingerprint, true)
          : stopInstall(id, fingerprint),
        !start,
      )
    }
    return (
      <>
        <Scrolled label={name}>
          <p role="alert" className="text-sm font-medium text-ink">
            {W.UNSIGNED_TITLE}
          </p>
          <p className="mt-1 text-pretty text-sm text-ink-faint">
            {W.unsigned(name)}
          </p>
          {problem}
        </Scrolled>
        <Actions>
          <Button
            type="button"
            variant="outline"
            disabled={busy}
            data-agent-confirm={W.startsUnsigned(name)}
            onClick={() => answer(true)}
          >
            {W.START_ANYWAY}
          </Button>
          <Button type="button" disabled={busy} onClick={() => answer(false)}>
            {W.DONT_START}
          </Button>
        </Actions>
      </>
    )
  }
  const loading = step === 'downloading'
  return (
    <>
      <Scrolled label={name}>
        <Waiting
          value={
            loading && install.size
              ? Math.min(100, (install.bytes / install.size) * 100)
              : null
          }
          aside={
            loading
              ? install.size
                ? `${formatMegabytes(install.bytes)} of ${formatMegabytes(install.size)}`
                : `${formatMegabytes(install.bytes)} so far`
              : null
          }
        >
          {W.doing(step)}
        </Waiting>
        <p className="text-sm text-ink-faint">{W.CLOSE_GOES_ON}</p>
        {problem}
      </Scrolled>
      <Actions>
        <Button
          type="button"
          variant="outline"
          disabled={busy}
          onClick={() => void ask(stopInstall(id, fingerprint), true)}
        >
          Stop
        </Button>
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </Actions>
    </>
  )
}
