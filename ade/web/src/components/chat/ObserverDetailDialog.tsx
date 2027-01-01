import { formatDateTime, formatRelative } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import {
  Check,
  ChevronRight,
  CircleDashed,
  Copy,
  Eye,
  EyeOff,
} from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { observerDisplayName } from '@/components/observer-activity/model'
import {
  type ObserverFact,
  ObserverFacts,
  ObserverJsonPane,
} from '@/components/observer-activity/ObserverDetails'
import {
  conditionNames,
  eventInWords,
  lifecycleNote,
  observerSentence,
  observerTrigger,
  stopsInWords,
} from '@/components/observer-activity/observer-words'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { StatusDot } from '@/components/ui/StatusDot'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { copyTextToClipboard } from '@/lib/clipboard'
import { formatElapsed } from '@/lib/relative-time'
import { activityIdPrefix } from '@/lib/sessions/stored-records'
import { cn } from '@/lib/utils'
import type { SystemMessage } from '@/types/chat'
import {
  ChatSheetActions,
  ChatSheetBody,
  ChatSheetContent,
  ChatSheetHeader,
  useActionSize,
} from './ChatSheet'

function isEmptyObject(value: unknown): boolean {
  if (value === null || value === undefined) return true
  if (typeof value === 'object')
    return Object.keys(value as Record<string, unknown>).length === 0
  return false
}

/** Monospace value with a copy affordance for long opaque ids. */
function CopyableId({ value }: { value: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5">
      <span className="min-w-0 break-all">{value}</span>
      <IconButton
        label={copied ? 'Copied' : 'Copy observer ID'}
        tooltip={copied ? 'Copied' : 'Copy ID'}
        size="xs"
        onClick={() => {
          // Helper, not navigator.clipboard: the API is undefined over
          // `http://<LAN-IP>` (insecure context) and the raw call no-ops.
          void copyTextToClipboard(value).then((ok) => {
            if (!ok) return
            setCopied(true)
            window.setTimeout(() => setCopied(false), 1200)
          })
        }}
      >
        {copied ? (
          <Check size={16} aria-hidden />
        ) : (
          <Copy size={16} aria-hidden />
        )}
      </IconButton>
    </span>
  )
}

/** Running or ended, as a dot and a word. */
export function ObserverStatus({ ended }: { ended: boolean }) {
  return (
    <span className="inline-flex items-center gap-1.5 text-xs font-medium text-ink-faint">
      <StatusDot tone={ended ? 'ghost' : 'ok'} />
      {ended ? 'Ended' : 'Watching'}
    </span>
  )
}

/** "Watching for 12m", or how it ended. */
function StatusLine({
  observer,
  ended,
}: {
  observer: SessionObserverInfo
  ended: boolean
}) {
  const now = useRelativeClock(ended ? null : observer.createdAt)
  const age = formatElapsed(observer.createdAt, now)
  return (
    <span className="flex items-center gap-2 text-sm">
      {ended ? (
        <EyeOff aria-hidden className="size-4 shrink-0" />
      ) : (
        <Eye aria-hidden className="size-4 shrink-0 text-ok" />
      )}
      <span>
        <span className={cn('font-medium', ended ? 'text-ink' : 'text-ok')}>
          {ended ? 'Ended' : 'Watching'}
        </span>
        {ended
          ? observer.fired && ` · ${lifecycleNote(observer)}`
          : age === 'just now'
            ? ' since just now'
            : age && ` for ${age}`}
      </span>
    </span>
  )
}

function Heading({ children }: { children: ReactNode }) {
  return <h3 className="text-sm font-semibold text-ink">{children}</h3>
}

const RECENT_EVENTS = 5

const EVENT_ICON = {
  event: { icon: Check, className: 'text-ok' },
  waiting: { icon: CircleDashed, className: 'text-ink-faint' },
  stopped: { icon: EyeOff, className: 'text-ink-faint' },
} as const

/**
 * One observer, in words first: what sets it off, what it checks, what it
 * does and when it stops, then what it did in this chat. Ids and JSON wait
 * behind "Technical details". Opened from the chat's side panel and from what
 * runs above the composer. On a phone it is a sheet whose action stays at the
 * foot.
 */
export function ObserverDetailDialog({
  observer,
  ended = observer?.fired === true,
  events = [],
  busy,
  onOpenChange,
  onDispose,
}: {
  observer: SessionObserverInfo | null
  /** Ended, as the panel knows it (it may know more than the row says). */
  ended?: boolean
  /** This observer's events in this chat, oldest first. */
  events?: readonly SystemMessage[]
  busy: boolean
  onOpenChange: (open: boolean) => void
  onDispose: (id: string) => void
}) {
  return (
    <Dialog open={observer !== null} onOpenChange={onOpenChange}>
      <ChatSheetContent data-observer-dialog="">
        {observer ? (
          <ObserverDetail
            key={observer.id}
            observer={observer}
            ended={ended}
            events={events}
            busy={busy}
            onDispose={onDispose}
          />
        ) : null}
      </ChatSheetContent>
    </Dialog>
  )
}

function ObserverDetail({
  observer,
  ended,
  events,
  busy,
  onDispose,
}: {
  observer: SessionObserverInfo
  ended: boolean
  events: readonly SystemMessage[]
  busy: boolean
  onDispose: (id: string) => void
}) {
  useDateTimeFormat()
  const actionSize = useActionSize()
  const [technical, setTechnical] = useState(false)
  const conditions = conditionNames(observer)
  const recent = [...events].reverse().slice(0, RECENT_EVENTS)
  const waits = events.filter(
    (event) => activityIdPrefix(event.id, 'skip') !== null,
  ).length
  const rule: ObserverFact[] = [
    {
      label: 'Watches',
      value: observerTrigger(observer),
      detail: observer.functionId,
    },
    ...(conditions.length > 0
      ? [
          {
            label: 'Only when',
            value:
              conditions.length === 1
                ? 'Its condition says go'
                : `All ${conditions.length} conditions say go`,
            detail: conditions.join(' · '),
          },
        ]
      : []),
    observer.delivery.kind === 'call'
      ? {
          label: 'Then',
          value: 'Calls a function',
          detail: observer.delivery.functionId,
        }
      : { label: 'Then', value: 'Tells this chat' },
    { label: 'Stops', value: stopsInWords(observer, ended) },
  ]
  const ids: ObserverFact[] = [
    {
      label: 'Observer ID',
      value: <CopyableId value={observer.id} />,
      mono: true,
    },
    ...(observer.namespace
      ? [{ label: 'Namespace', value: observer.namespace, mono: true }]
      : []),
    ...(observer.createdAt !== undefined
      ? [{ label: 'Created', value: formatDateTime(observer.createdAt) }]
      : []),
  ]
  return (
    <>
      <ChatSheetHeader
        title={observerDisplayName(observer)}
        subtitle={<StatusLine observer={observer} ended={ended} />}
      />
      <ChatSheetBody className="gap-5 border-t border-edge pt-4 pb-4">
        <p className="text-base text-pretty text-ink">
          {observerSentence(observer)}
        </p>

        <section>
          <Heading>How it works</Heading>
          <ObserverFacts items={rule} />
        </section>

        {events.length > 0 ? (
          <section>
            <div className="flex items-baseline justify-between gap-3">
              <Heading>Recent activity</Heading>
              <span className="text-body text-ink-faint">
                {events.length} {events.length === 1 ? 'event' : 'events'}
                {waits > 0 ? `, ${waits} not ready yet` : ''}
              </span>
            </div>
            <ul className="mt-1 text-sm" data-observer-recent="">
              {recent.map((event) => {
                const { text, kind } = eventInWords(event)
                const mark = EVENT_ICON[kind]
                return (
                  <li
                    key={event.id}
                    className="flex min-h-9 items-center gap-2.5"
                  >
                    <mark.icon
                      aria-hidden
                      className={cn('size-4 shrink-0', mark.className)}
                    />
                    <span className="min-w-0 flex-1 truncate text-ink">
                      {text}
                    </span>
                    <span className="shrink-0 text-body text-ink-faint tabular-nums">
                      {formatRelative(
                        event.observer?.fired_at ?? event.createdAt,
                      )}
                    </span>
                  </li>
                )
              })}
            </ul>
          </section>
        ) : null}

        <section className="border-t border-edge">
          <Pressable
            aria-expanded={technical}
            onClick={() => setTechnical((open) => !open)}
            className="flex min-h-control-touch w-full items-center justify-between gap-2 rounded-md text-left text-sm font-medium text-ink"
          >
            Technical details
            <ChevronRight
              aria-hidden
              className={cn(
                'size-4 text-ink-faint transition-transform duration-(--motion-duration-control)',
                technical && 'rotate-90',
              )}
            />
          </Pressable>
          {technical ? (
            <div className="grid gap-4">
              <ObserverFacts items={ids} />
              {isEmptyObject(observer.args) ? null : (
                <ObserverJsonPane label="Args" value={observer.args} />
              )}
              {isEmptyObject(observer.filters) ? null : (
                <ObserverJsonPane label="Filters" value={observer.filters} />
              )}
              {observer.conditions && observer.conditions.length > 0 ? (
                <ObserverJsonPane
                  label="Conditions"
                  value={observer.conditions}
                />
              ) : null}
            </div>
          ) : null}
        </section>
      </ChatSheetBody>
      {ended ? null : (
        <ChatSheetActions ruled>
          <Button
            type="button"
            variant="destructive"
            size={actionSize}
            disabled={busy}
            onClick={() => onDispose(observer.id)}
          >
            {busy ? 'Removing…' : 'Remove observer'}
          </Button>
        </ChatSheetActions>
      )}
    </>
  )
}
