/**
 * What will settle the open chat by itself: a line above the composer for each
 * observer whose target is `harness::settle`, with how far it is where the
 * harness says so, and a way to take it off.
 */
import { CircleDot } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { observerTrigger } from './ObserverDetailDialog'

const SETTLE_FN = 'harness::settle'

/** Those that still can: one that has fired, ended or was stopped won't. */
export function settlingObservers(
  observers: readonly SessionObserverInfo[],
): SessionObserverInfo[] {
  return observers.filter(
    ({ delivery, fired, stopped }) =>
      delivery.kind === 'call' &&
      delivery.functionId === SETTLE_FN &&
      !fired &&
      !stopped,
  )
}

/** In the words it was made with; without any, what sets it off. */
export function settlesWhenText(observer: SessionObserverInfo): string {
  const said =
    observer.rule?.trim() || observer.action?.trim() || observer.label?.trim()
  if (said) return `Settles by itself: ${said}`
  const when = observerTrigger(observer)
  return `Settles by itself ${when[0].toLowerCase()}${when.slice(1)}`
}

export function SettlesWhen({
  observers,
  onRemove,
}: {
  observers: readonly SessionObserverInfo[]
  /** `keyboard`: the button had the focus, and is gone with its line. */
  onRemove: (id: string, keyboard: boolean) => Promise<void>
}) {
  const [busy, setBusy] = useState<string | null>(null)
  return settlingObservers(observers).map((observer) => {
    const text = settlesWhenText(observer)
    const { id, progress } = observer
    return (
      <div
        key={id}
        data-settles-when={id}
        className="mb-1 flex min-w-0 items-center gap-1.5 px-1 font-inter text-xs text-ink-faint"
      >
        <CircleDot aria-hidden className="size-4 shrink-0" />
        <span className="min-w-0 truncate" title={text}>
          {text}
        </span>
        {progress ? (
          <span className="shrink-0 tabular-nums">
            <span aria-hidden>· </span>
            {progress.have} of {progress.of}
          </span>
        ) : null}
        <span aria-hidden>·</span>
        <Button
          variant="link"
          size="xs"
          className="-ml-2 shrink-0"
          disabled={busy === id}
          aria-label={`Don’t settle by itself: ${text}`}
          onClick={async (event) => {
            const keyboard = event.detail === 0
            setBusy(id)
            try {
              await onRemove(id, keyboard)
            } finally {
              setBusy(null)
            }
          }}
        >
          Don’t
        </Button>
      </div>
    )
  })
}
