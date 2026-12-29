/**
 * What will settle the open chat by itself: a line above the composer for each
 * observer whose target is `harness::settle`, with who set it up and how far it
 * is where the harness says so, and a way to take it off.
 */
import { CircleDot } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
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

/**
 * In the words it was made with, quoted, as they are the agent's; without any,
 * what sets it off.
 */
export function settlesWhenText(observer: SessionObserverInfo): string {
  const { rule, action, label } = observer
  if (rule?.trim()) return `Settles by itself: “${rule.trim()}”`
  if (action?.trim()) return `Settles by itself after “${action.trim()}”`
  if (label?.trim()) return `Settles by itself: “${label.trim()}”`
  // Its expression is in UTC: an hour out of it would be the wrong one here.
  if (observer.functionId === 'cron::on-tick')
    return 'Settles by itself at a set time'
  const when = observerTrigger(observer)
  return `Settles by itself ${when[0].toLowerCase()}${when.slice(1)}`
}

/** `client` is whoever called the harness from outside a turn of iii's agent:
 *  another harness's agent, this chat's own too, or an app. */
const SET_BY = {
  agent: 'set by the agent',
  client: 'set by an agent or an app',
} as const

function Line({
  observer,
  onRemove,
  onRemoved,
}: {
  observer: SessionObserverInfo
  onRemove: (id: string) => Promise<void>
  onRemoved: (keyboard: boolean) => void
}) {
  const textId = useId()
  /** Whether the keyboard asked; `null`: nobody did. */
  const [asked, setAsked] = useState<boolean | null>(null)
  const text = settlesWhenText(observer)
  const { progress, madeBy } = observer
  return (
    <div
      data-settles-when={observer.id}
      className="mb-1 flex min-w-0 items-center gap-1.5 px-1 font-inter text-xs text-ink-faint"
    >
      <CircleDot aria-hidden className="size-4 shrink-0" />
      <span id={textId} className="line-clamp-2 min-w-0 wrap-anywhere">
        {text}
      </span>
      {madeBy ? (
        /* viewport: a phone's line is the rule's; the question names the setter */
        <span className="hidden shrink-0 sm:inline">
          <span aria-hidden>· </span>
          {SET_BY[madeBy]}
        </span>
      ) : null}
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
        aria-label="Don’t settle by itself"
        aria-describedby={textId}
        onClick={(event) => setAsked(event.detail === 0)}
      >
        Don’t
      </Button>
      <ConfirmDialog
        open={asked !== null}
        onOpenChange={(open) => {
          if (!open) setAsked(null)
        }}
        title="Take this off?"
        description={
          <>
            {text}
            {madeBy ? `, ${SET_BY[madeBy]}.` : null}
            <br />
            This won’t settle the chat any more.
          </>
        }
        confirmLabel="Don’t settle"
        returnFocus="cancel"
        onConfirm={async () => {
          await onRemove(observer.id)
          onRemoved(asked === true)
        }}
      />
    </div>
  )
}

export function SettlesWhen({
  observers,
  onRemove,
  onRemoved,
}: {
  observers: readonly SessionObserverInfo[]
  /** Rejects when it is still there: the question then says why. */
  onRemove: (id: string) => Promise<void>
  /** `keyboard`: the button had the focus, and is gone with its line. */
  onRemoved: (keyboard: boolean) => void
}) {
  return settlingObservers(observers).map((observer) => (
    <Line
      key={observer.id}
      observer={observer}
      onRemove={onRemove}
      onRemoved={onRemoved}
    />
  ))
}
