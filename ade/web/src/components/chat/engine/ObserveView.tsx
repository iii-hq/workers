import { registrationFromCall } from '@/components/observer-activity/model'
import {
  type ObserverFact,
  ObserverFacts,
  ObserverJsonPane,
  ObserverStep,
  ObserverSteps,
} from '@/components/observer-activity/ObserverDetails'
import { ObserverSource } from '@/components/observer-activity/ObserverSource'
import {
  knownTrigger,
  whenTitle,
} from '@/components/observer-activity/observer-words'
import {
  firstRenderedObserverActivitySlot,
  useObserverActivityRenderers,
} from '@/components/observer-activity/renderer-registry'
import {
  type ObserveRequest,
  type ObserveResponse,
  observeRequestSchema,
  observeResponseSchema,
  safeParseRequest,
  safeParseResponse,
} from './parsers'
import { FilterChip } from './shared'

interface ObserveViewProps {
  messageId: string
  input: unknown
  output: unknown
  running?: boolean
}

/** "45s" / "12m" / "3h" / "2d": coarse duration for the deadline fact. */
function formatDurationMs(ms: number): string {
  const seconds = Math.max(1, Math.round(ms / 1000))
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.round(seconds / 60)
  if (minutes < 60) return `${minutes}m`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours}h`
  return `${Math.round(hours / 24)}d`
}

/**
 * An agent's `harness::observe` is a rule: WHEN the observed function is
 * called (its args and filters say which calls), ONLY IF its conditions say
 * go, THEN deliver (tell the chat, or call a plain function: an observer never
 * starts an agent). The view reads that way, top to bottom. Raw payloads stay
 * one tap away under "Show raw".
 */
export function ObserveView({
  messageId,
  input,
  output,
  running,
}: ObserveViewProps) {
  const observerRenderers = useObserverActivityRenderers()
  const req = safeParseRequest<ObserveRequest>(observeRequestSchema, input)
  // Never render blank: an unrecognized payload falls back to raw JSON rather
  // than an empty pane (the switch always mounts this component).
  if (!req) return <ObserverJsonPane label="Request" value={input} />

  const resp = running
    ? null
    : safeParseResponse<ObserveResponse>(observeResponseSchema, output)
  const observerId = resp?.observer_id
  const once = resp?.once ?? req.once ?? req.lifecycle?.once
  const { activity } = registrationFromCall({
    id: messageId,
    input: req,
    ...(observerId ? { observerId } : {}),
    ...(typeof once === 'boolean' ? { effectiveOnce: once } : {}),
    ...(resp?.note ? { note: resp.note } : {}),
  })
  const workerDetails = observerId
    ? firstRenderedObserverActivitySlot(
        observerRenderers,
        activity,
        (renderer) => renderer.tryRenderDetails?.(activity) ?? null,
      )
    : null
  if (workerDetails) return workerDetails.node

  const target = req.target
  const trigger = knownTrigger(activity)
  const facts: ObserverFact[] = [
    { label: 'Mode', value: once === true ? 'Once' : 'Recurring' },
    ...(req.lifecycle?.max_fires !== undefined
      ? [{ label: 'Fire limit', value: String(req.lifecycle.max_fires) }]
      : []),
    ...(req.lifecycle?.expires_in_ms !== undefined
      ? [
          {
            label: 'Expires',
            value: `in ${formatDurationMs(req.lifecycle.expires_in_ms)}`,
          },
        ]
      : []),
    ...(observerId ? [{ label: 'ID', value: observerId, mono: true }] : []),
  ]

  return (
    <div
      className="flex min-w-0 flex-col gap-4 py-2"
      data-observer-registration-details=""
    >
      {running || !observerId ? (
        <p className="text-sm text-pretty text-ink-faint">
          <span className="text-ink">
            {running ? 'Adding observer…' : 'Observer not added.'}
          </span>{' '}
          {running
            ? 'It is not active yet.'
            : 'The raw response says what went wrong.'}
        </p>
      ) : null}

      <ObserverSteps>
        <ObserverStep
          kind="when"
          label="When"
          title={trigger ? whenTitle(trigger) : activity.functionId}
          mono={!trigger}
        >
          {trigger ? <MachineName>{activity.functionId}</MachineName> : null}
          <ObserverSource activity={activity} presentation="compact" />
        </ObserverStep>
        {req.conditions?.length ? (
          <ObserverStep
            kind="if"
            label="Only if"
            title={
              req.conditions.length === 1
                ? 'Its condition says go'
                : `All ${req.conditions.length} conditions say go`
            }
          >
            {req.conditions.map((condition, index) => (
              <Condition
                // biome-ignore lint/suspicious/noArrayIndexKey: conditions have no id; their declared order is their identity and execution order.
                key={`${condition.function_id ?? 'condition'}-${index}`}
                condition={condition}
              />
            ))}
          </ObserverStep>
        ) : null}
        <ObserverStep
          kind="then"
          label="Then"
          title={target ? 'Call a function' : 'Tell this chat'}
        >
          {target ? <MachineName>{target.function_id}</MachineName> : null}
          {target?.event_into !== undefined ? (
            <div className="pt-1">
              <FilterChip
                label="event into"
                value={target.event_into || '(root)'}
              />
            </div>
          ) : null}
        </ObserverStep>
      </ObserverSteps>

      <ObserverFacts items={facts} className="border-t border-edge" />

      {target?.payload !== undefined ? (
        <ObserverJsonPane label="Call payload" value={target.payload} />
      ) : null}
    </div>
  )
}

/** The id under the words. */
function MachineName({ children }: { children: string }) {
  return (
    <div className="font-geist-mono text-xs break-all text-ink-faint">
      {children}
    </div>
  )
}

const isScalar = (v: unknown) =>
  v === null ||
  typeof v === 'string' ||
  typeof v === 'number' ||
  typeof v === 'boolean'

const isChippable = (v: unknown) =>
  isScalar(v) || (Array.isArray(v) && v.every(isScalar))

/**
 * One condition: its function, with its config as chips (scalars and lists of
 * them) and anything nested as JSON, so no field is silently dropped.
 */
function Condition({
  condition,
}: {
  condition: { function_id?: string; config?: unknown }
}) {
  const config =
    condition.config &&
    typeof condition.config === 'object' &&
    !Array.isArray(condition.config)
      ? (condition.config as Record<string, unknown>)
      : null
  const entries = config ? Object.entries(config) : []
  const chippable = entries.filter(([, v]) => isChippable(v))
  const rest = entries.filter(([, v]) => !isChippable(v))
  const json =
    rest.length > 0
      ? Object.fromEntries(rest)
      : config === null
        ? condition.config
        : undefined
  return (
    <div className="flex min-w-0 flex-col gap-1.5 pt-0.5">
      <MachineName>{condition.function_id ?? 'Condition'}</MachineName>
      {chippable.length > 0 ? (
        <div className="flex flex-wrap items-center gap-1.5">
          {chippable.map(([key, value]) => (
            <FilterChip
              key={key}
              label={key}
              value={
                Array.isArray(value)
                  ? value.map(String).join(', ')
                  : String(value)
              }
            />
          ))}
        </div>
      ) : null}
      {json !== undefined ? (
        <ObserverJsonPane label="Condition config" value={json} />
      ) : null}
    </div>
  )
}
