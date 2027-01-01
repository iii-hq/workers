import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { useId, useMemo, useState } from 'react'
import { formatEventTime } from '@/components/chat/background/background-items'
import { CopyMessageButton } from '@/components/chat/CopyMessageButton'
import { FilterChip } from '@/components/chat/engine/shared'
import {
  CallRowChevron,
  CallRowMeta,
  CallRowText,
  FunctionCallStatusIcon,
} from '@/components/function-call/CallRow'
import {
  CallSheet,
  SheetCopyButton,
} from '@/components/function-call/CallSheet'
import type { CallOutcome } from '@/components/function-call/call-words'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { observerNoticeHeadline } from '@/lib/observer-notice'
import { timestampMilliseconds } from '@/lib/relative-time'
import type { SystemMessage, UserMessage } from '@/types/chat'
import type { ObserverActivityMessage } from '@/types/injectable-ui'
import {
  activityFromObserverRecord,
  isConditionWait,
  type ObserverRegistration,
  observerDisplayName,
  parseNotification,
} from './model'
import {
  ObserverFacts,
  ObserverJsonPane,
  ObserverStep,
  ObserverSteps,
  type ObserverStepTone,
} from './ObserverDetails'
import { ObserverSource } from './ObserverSource'
import { conditionNames, knownTrigger, whenTitle } from './observer-words'
import {
  firstRenderedObserverActivitySlot,
  observerActivityRawRedactor,
  useObserverActivityRenderers,
} from './renderer-registry'

interface ObserverActivityCardProps {
  record?: SystemMessage
  notification?: UserMessage
  registration?: ObserverRegistration
  /** Open the details on first render (showcase/detail surfaces). */
  defaultOpen?: boolean
}

/**
 * One event of an observer in the transcript, a row like a call's: what
 * happened, then how the observer took it and when. It opens to the rule that
 * ran, under the row in a pane and as a sheet on a phone. An observer that
 * stopped is the same row with a struck eye.
 */
export function ObserverActivityCard({
  record,
  notification,
  registration,
  defaultOpen,
}: ObserverActivityCardProps) {
  const parsed = notification ? parseNotification(notification.content) : null
  const fromRecord = record
    ? activityFromObserverRecord(record, registration)
    : null
  const base =
    fromRecord ?? activityFromNotification(notification, registration)
  const activity =
    base && base.payload === undefined && parsed
      ? { ...base, payload: parsed.payload }
      : base
  if (!activity) {
    return (
      <ObserverNotice
        text={notification?.content ?? record?.content ?? 'Observer activity'}
      />
    )
  }
  return (
    <ObserverActivityRow
      activity={activity}
      registration={registration}
      received={
        notification ? (parsed?.payload ?? notification.content) : undefined
      }
      fire={record?.observer}
      defaultOpen={defaultOpen}
    />
  )
}

/** The harness's own notice (expired, removed, not delivered): an iii
 *  headline over its full prose, which says what the agent does next. */
function ObserverNotice({ text }: { text: string }) {
  const headline = observerNoticeHeadline(text)
  const undelivered = !!headline && /not delivered|dropp/.test(headline)
  const stopped = !undelivered && !!headline && !/^Observing\b/.test(headline)
  return (
    <article
      className="chat-tool-row"
      data-message-role="observer-activity"
      data-observer-notice=""
    >
      <div className="chat-tool-row__note">
        <FunctionCallStatusIcon
          status={undelivered ? 'error' : 'done'}
          glyph={stopped ? 'unobserve' : 'event'}
          kind="observer-fired"
        />
        <div className="min-w-0 flex-1 wrap-break-word">
          {headline ? <div className="text-sm text-ink">{headline}</div> : null}
          <div
            className={
              headline ? 'text-body text-ink-faint' : 'text-sm text-ink'
            }
          >
            {text}
          </div>
        </div>
      </div>
    </article>
  )
}

function ObserverActivityRow({
  activity,
  registration,
  received,
  fire,
  defaultOpen,
}: {
  activity: ObserverActivityMessage
  registration?: ObserverRegistration
  /** What the agent was told, when it was. */
  received?: unknown
  fire?: unknown
  defaultOpen?: boolean
}) {
  useDateTimeFormat()
  const renderers = useObserverActivityRenderers()
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const [open, setOpen] = useState(!!defaultOpen)
  const [sheetOpen, setSheetOpen] = useState(false)
  // Turned to landscape, the sheet goes back under its row.
  if (sheetOpen && !phone) {
    setSheetOpen(false)
    setOpen(true)
  }
  const detailsId = useId()
  const fired = activity.kind === 'fired'
  const eventText = activityEventText(activity)
  const display = firstRenderedObserverActivitySlot(
    renderers,
    activity,
    (renderer) => renderer.tryRenderDisplay?.(activity) ?? null,
  )
  const stoppedTitle =
    activity.functionId === 'observer'
      ? 'Observer stopped'
      : `Stopped observing ${activity.functionId}`
  const how = fired ? fireWords(activity) : null
  const toggle = () => {
    if (phone && !open) setSheetOpen(true)
    else setOpen((value) => !value)
  }
  const details = (
    <ObserverActivityDetails
      activity={activity}
      registration={registration}
      received={received}
      fire={fire}
    />
  )
  return (
    <article
      className="chat-tool-row function-call-surface w-full"
      data-message-id={activity.id}
      data-message-role="observer-activity"
      data-observer-activity-kind={activity.kind}
      data-expanded={open}
    >
      <div className="chat-tool-row__head">
        <Pressable
          onClick={toggle}
          aria-expanded={phone && !open ? sheetOpen : open}
          aria-haspopup={phone && !open ? 'dialog' : undefined}
          aria-controls={open ? detailsId : undefined}
          aria-label={
            fired
              ? `${open ? 'Hide' : 'Show'} observer details for ${eventText}`
              : undefined
          }
          className="chat-tool-row__main"
          data-message-action="toggle-observer"
        >
          <FunctionCallStatusIcon
            status={how?.tone === 'alert' ? 'error' : 'done'}
            glyph={fired ? 'event' : 'unobserve'}
            kind="observer-fired"
          />
          <CallRowText
            title={display?.node ?? (fired ? eventText : stoppedTitle)}
            titleHint={display ? undefined : fired ? eventText : stoppedTitle}
            line={
              fired
                ? [how?.text, firedTime(activity)].filter(Boolean).join(' · ')
                : eventText !== activity.functionId && !display
                  ? eventText
                  : null
            }
            lineTone={how?.tone === 'alert' ? 'alert' : undefined}
          />
          <CallRowMeta outcome={fired ? [] : stoppedOutcome(activity)} />
          <CallRowChevron open={open} />
        </Pressable>
      </div>
      {open ? (
        <div id={detailsId} className="chat-tool-row__body">
          {details}
        </div>
      ) : null}
      {sheetOpen ? (
        <ObserverActivitySheet
          activity={activity}
          registration={registration}
          received={received}
          fire={fire}
          title={fired ? eventText : stoppedTitle}
          onClose={() => setSheetOpen(false)}
        />
      ) : null}
    </article>
  )
}

interface RawActivity {
  activity: ObserverActivityMessage
  registration?: ObserverRegistration
  received?: unknown
  fire?: unknown
}

/** The records as they were, with what their worker hides taken out. */
function useRawPanes({ activity, registration, received, fire }: RawActivity) {
  const renderers = useObserverActivityRenderers()
  return useMemo(() => {
    const redact =
      observerActivityRawRedactor(renderers, activity.functionId) ??
      ((value: unknown) => value)
    return [
      ...(registration
        ? [{ label: 'Registration', value: redact(registration.raw) }]
        : []),
      ...(received !== undefined
        ? [{ label: 'Notification', value: redact(received) }]
        : []),
      ...(fire !== undefined ? [{ label: 'Fire', value: redact(fire) }] : []),
    ]
  }, [renderers, activity.functionId, registration, received, fire])
}

function RawPanes({ panes }: { panes: ReturnType<typeof useRawPanes> }) {
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {panes.map((pane) => (
        <ObserverJsonPane key={pane.label} {...pane} />
      ))}
    </div>
  )
}

/** What the row opens to in a pane. */
function ObserverActivityDetails(props: RawActivity) {
  const panes = useRawPanes(props)
  const [showRaw, setShowRaw] = useState(false)
  const { functionId } = props.activity
  return (
    <>
      {showRaw ? (
        <div className="py-2">
          <RawPanes panes={panes} />
        </div>
      ) : (
        <ObserverActivityView activity={props.activity} />
      )}
      <div className="chat-tool-row__foot-bar">
        <span className="chat-tool-row__fn">
          <span className="font-semibold text-accent-ink italic">ƒ</span>{' '}
          <span className="text-ink">{functionId}</span>
        </span>
        <CopyMessageButton
          text={functionId}
          label="copy function id"
          className="chat-tool-row__fn-copy shrink-0"
        />
        {panes.length > 0 ? (
          <Pressable
            aria-pressed={showRaw}
            onClick={() => setShowRaw((value) => !value)}
            className="chat-tool-row__raw-toggle"
            data-message-action="toggle-raw"
          >
            {showRaw ? 'Hide raw' : 'Show raw'}
          </Pressable>
        ) : null}
      </div>
    </>
  )
}

/** The same on a phone: a sheet that scrolls by itself. */
function ObserverActivitySheet({
  title,
  onClose,
  ...props
}: RawActivity & { title: string; onClose: () => void }) {
  const { activity } = props
  const panes = useRawPanes(props)
  const [showRaw, setShowRaw] = useState(false)
  const how = activity.kind === 'fired' ? fireWords(activity) : null
  return (
    <CallSheet
      open
      onOpenChange={(next) => {
        if (!next) onClose()
      }}
      title={title}
      subject={activity.functionId}
      icon={
        <FunctionCallStatusIcon
          status={how?.tone === 'alert' ? 'error' : 'done'}
          glyph={how ? 'event' : 'unobserve'}
        />
      }
      state={how ? how.state : (stoppedOutcome(activity)[0]?.text ?? 'Ended')}
      tone={how?.tone}
      facts={firedTime(activity)}
      actions={
        <>
          {panes.length > 0 ? (
            <Button
              variant="secondary"
              size="touch"
              className="min-w-0 flex-1"
              aria-pressed={showRaw}
              data-message-action="toggle-raw"
              onClick={() => setShowRaw((value) => !value)}
            >
              {showRaw ? 'Hide raw' : 'Show raw'}
            </Button>
          ) : null}
          {activity.payload !== undefined ? (
            <SheetCopyButton
              label="Copy event data"
              text={() => JSON.stringify(activity.payload, null, 2)}
            />
          ) : null}
        </>
      }
    >
      <div className="p-4">
        {showRaw ? (
          <RawPanes panes={panes} />
        ) : (
          <ObserverActivityView activity={activity} />
        )}
      </div>
    </CallSheet>
  )
}

/** The worker's own view of the event, else the rule it ran. */
function ObserverActivityView({
  activity,
}: {
  activity: ObserverActivityMessage
}) {
  const renderers = useObserverActivityRenderers()
  const details = firstRenderedObserverActivitySlot(
    renderers,
    activity,
    (renderer) => renderer.tryRenderDetails?.(activity) ?? null,
  )
  const description = activityDescription(activity)
  return (
    details?.node ?? (
      <div className="flex min-w-0 flex-col gap-4 py-2">
        {description ? (
          <p className="text-sm text-pretty text-ink-faint">{description}</p>
        ) : null}
        <ActivityRule activity={activity} />
        <ActivityFacts activity={activity} />
        {activity.payload !== undefined ? (
          <ObserverJsonPane
            label={
              activity.delivery.kind === 'call'
                ? activity.outcome === 'delivery_failed'
                  ? 'Attempted call payload'
                  : 'Call payload'
                : 'Event data'
            }
            value={activity.payload}
          />
        ) : null}
        <ActivityLifecycle activity={activity} />
      </div>
    )
  )
}

function activityFromNotification(
  notification?: UserMessage,
  registration?: ObserverRegistration,
): ObserverActivityMessage | null {
  if (!notification) return null
  const parsed = parseNotification(notification.content)
  // Harness also uses the trusted notification origin for actionable delivery
  // failures. They are not successful fires and their prose must remain fully
  // visible instead of being forced into observer-fired chrome.
  const isFireEntry = /^(?:e_fire_|e_notify_)/.test(notification.id)
  if (!parsed && !isFireEntry) return null
  const inherited = registration?.activity
  const inheritedLifecycle = inherited?.lifecycle ?? {
    state: 'active' as const,
    once: false,
    fires: 0,
  }
  return {
    id: notification.id,
    kind: 'fired',
    functionId: inherited?.functionId ?? 'observer',
    ...(inherited?.args !== undefined ? { args: inherited.args } : {}),
    ...(inherited?.filters !== undefined ? { filters: inherited.filters } : {}),
    ...((parsed?.name ?? inherited?.label)
      ? { label: parsed?.name ?? inherited?.label }
      : {}),
    ...(inherited?.action ? { action: inherited.action } : {}),
    ...(inherited?.conditions ? { conditions: inherited.conditions } : {}),
    delivery: { kind: 'notify' },
    lifecycle: {
      ...inheritedLifecycle,
      state: inheritedLifecycle.once ? 'retired' : inheritedLifecycle.state,
      fires: Math.max(inheritedLifecycle.fires, 1),
    },
    ...(notification.observerId ? { observerId: notification.observerId } : {}),
    ...(parsed ? { payload: parsed.payload } : {}),
    firedAt: notification.createdAt,
    outcome: 'delivered',
  }
}

/** When, only if, then, each with how it went. */
function ActivityRule({ activity }: { activity: ObserverActivityMessage }) {
  const conditions = conditionNames(activity)
  const call = activity.delivery.kind === 'call' ? activity.delivery : null
  const eventType = eventTypeOf(activity.payload)
  const trigger = knownTrigger(activity)
  const waits = isConditionWait(activity)
  const how = activity.kind === 'fired' ? fireWords(activity) : null
  return (
    <ObserverSteps>
      <ObserverStep
        kind="when"
        label="When"
        title={trigger ? whenTitle(trigger) : activity.functionId}
        mono={!trigger}
      >
        {trigger ? (
          <div className="font-geist-mono text-xs break-all text-ink-faint">
            {activity.functionId}
          </div>
        ) : null}
        <ObserverSource activity={activity} presentation="compact" />
      </ObserverStep>
      {conditions.length > 0 || waits ? (
        <ObserverStep
          kind="if"
          label="Only if"
          title={
            conditions.length > 1
              ? `All ${conditions.length} conditions say go`
              : 'Its condition says go'
          }
          state={
            waits
              ? { text: 'Not yet', tone: 'waiting' }
              : conditionsMet(activity)
                ? { text: 'Conditions met', tone: 'ok' }
                : undefined
          }
        >
          {conditions.map((id) => (
            <div
              key={id}
              className="font-geist-mono text-xs break-all text-ink-faint"
            >
              {id}
            </div>
          ))}
        </ObserverStep>
      ) : null}
      <ObserverStep
        kind="then"
        label="Then"
        title={call ? 'Call a function' : 'Tell this chat'}
        state={how && !waits ? { text: how.state, tone: how.step } : undefined}
      >
        {call ? (
          <div className="font-geist-mono text-xs break-all text-ink-faint">
            {call.functionId}
          </div>
        ) : null}
        {eventType ? (
          <div className="pt-1">
            <FilterChip label="event" value={eventType} />
          </div>
        ) : null}
      </ObserverStep>
    </ObserverSteps>
  )
}

function ActivityFacts({ activity }: { activity: ObserverActivityMessage }) {
  const { once, fires, maxFires } = activity.lifecycle
  return (
    <ObserverFacts
      className="border-y border-edge"
      items={[
        { label: 'Mode', value: once ? 'Once' : 'Recurring' },
        {
          label: 'Fires',
          value:
            maxFires === undefined ? String(fires) : `${fires} / ${maxFires}`,
        },
        ...(activity.firedAt === undefined
          ? []
          : [
              {
                label: 'At',
                value: formatDateTime(timestampMilliseconds(activity.firedAt)),
              },
            ]),
      ]}
    />
  )
}

/** Whether it goes on listening, and what the harness noted about it. */
function ActivityLifecycle({
  activity,
}: {
  activity: ObserverActivityMessage
}) {
  const lifecycle = lifecycleLabel(activity)
  return (
    <div className="min-w-0 text-body text-ink-faint">
      <p className="text-ink">{lifecycle.title}</p>
      {lifecycle.detail ? (
        <p className="text-pretty">{lifecycle.detail}</p>
      ) : null}
      {activity.note ? (
        <p className="text-pretty wrap-break-word">{activity.note}</p>
      ) : null}
    </div>
  )
}

/** Human-readable event copy: the `action` the observer was created with,
 * which says what it waits for in the caller's own words (see
 * `observerDisplayName` for the fallbacks). */
export function activityEventText(activity: ObserverActivityMessage): string {
  return observerDisplayName(activity)
}

/** The checks let this one through. */
function conditionsMet(activity: ObserverActivityMessage): boolean {
  return (
    !!activity.conditions?.length &&
    activity.kind === 'fired' &&
    activity.outcome !== 'skipped'
  )
}

/** How one event went: the row's second line, and its word alone. */
function fireWords(activity: ObserverActivityMessage): {
  text: string
  state: string
  step: ObserverStepTone
  tone?: 'alert'
} {
  // A condition that answered "not yet" is the observer waiting, not a failure.
  if (isConditionWait(activity))
    return {
      text: 'Waiting · a condition still holds it',
      state: 'Waiting',
      step: 'waiting',
    }
  if (activity.outcome === 'delivery_failed')
    return {
      text: 'Delivery failed',
      state: 'Delivery failed',
      step: 'alert',
      tone: 'alert',
    }
  if (activity.outcome === 'skipped')
    return {
      text: 'Delivery skipped',
      state: 'Delivery skipped',
      step: 'alert',
      tone: 'alert',
    }
  return {
    text: conditionsMet(activity)
      ? 'Conditions met'
      : activity.delivery.kind === 'call'
        ? `Called ${activity.delivery.functionId}`
        : 'Told this chat',
    state: 'Delivered',
    step: 'ok',
  }
}

/** When it came, in the reader's clock; a waiting one has nothing to time. */
function firedTime(activity: ObserverActivityMessage): string | null {
  return activity.firedAt === undefined || isConditionWait(activity)
    ? null
    : formatEventTime(timestampMilliseconds(activity.firedAt))
}

/** Why it stopped, at the right of its row. */
function stoppedOutcome(activity: ObserverActivityMessage): CallOutcome[] {
  switch (activity.retirementReason ?? activity.outcome) {
    case 'expired':
      return [{ text: 'expired' }]
    case 'unregistered':
      return [{ text: 'removed' }]
    case 'invalidated':
      return [{ text: 'invalidated' }]
    case 'exhausted':
      return [{ text: 'exhausted', tone: 'alert' }]
    default:
      return []
  }
}

/** What the steps do not say by themselves. */
function activityDescription(activity: ObserverActivityMessage): string | null {
  if (activity.kind === 'retirement') {
    switch (activity.retirementReason ?? activity.outcome) {
      case 'expired':
        return 'This observer reached its expiration time and stopped listening.'
      case 'unregistered':
        return 'This observer was manually removed and stopped listening.'
      case 'invalidated':
        return 'This observer became invalid and was removed.'
      case 'exhausted':
        return 'This observer exhausted its delivery attempts and was removed.'
      default:
        return 'This observer is inactive.'
    }
  }
  if (activity.outcome === 'delivery_failed') {
    return 'This observer fired, but its delivery failed.'
  }
  if (isConditionWait(activity)) {
    return 'An event arrived, but a condition is still holding the delivery. The observer keeps listening.'
  }
  if (activity.outcome === 'skipped') {
    return 'This observer fired, but delivery was skipped.'
  }
  return null
}

function lifecycleLabel(activity: ObserverActivityMessage): {
  title: string
  detail?: string
} {
  switch (activity.retirementReason) {
    case 'once_consumed':
      return {
        title: 'ONCE · consumed',
        detail: 'This was a once observer and was removed automatically.',
      }
    case 'max_fires':
      return { title: 'Observer consumed', detail: 'Delivery limit reached.' }
    case 'expired':
      return { title: 'Observer expired' }
    case 'unregistered':
      return { title: 'Observer manually removed' }
    case 'invalidated':
      return { title: 'Observer invalidated' }
    case 'exhausted':
      return { title: 'Observer exhausted' }
  }
  if (
    activity.kind === 'fired' &&
    activity.lifecycle.once &&
    activity.lifecycle.state === 'retired' &&
    (!activity.outcome || activity.outcome === 'delivered')
  ) {
    return {
      title: 'ONCE · consumed',
      detail: 'This was a once observer and was removed automatically.',
    }
  }
  if (activity.lifecycle.state === 'active') {
    return { title: 'Observer remains active' }
  }
  return { title: 'Observer retired' }
}

function eventTypeOf(payload: unknown): string | null {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return null
  }
  const eventType = (payload as Record<string, unknown>).event_type
  return typeof eventType === 'string' && eventType.length > 0
    ? eventType
    : null
}
