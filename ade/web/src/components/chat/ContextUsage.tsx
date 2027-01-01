import {
  Check,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  LoaderCircle,
  X,
} from '@iii-workers/icons'
import { type CSSProperties, Fragment, useMemo, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  type AutocompactRule,
  meterLabel,
  meterLine,
  tickRatio,
} from '@/lib/autocompact'
import type { ContextUsageReport } from '@/lib/backend/types'
import {
  sharePercent,
  type WindowPart,
  windowParts,
} from '@/lib/context-window'
import {
  estimateConversationTokens,
  formatTokenCount,
} from '@/lib/token-estimate'
import { cn } from '@/lib/utils'
import type { Message } from '@/types/chat'
import { RingGauge } from './RingGauge'
import type { CompactNow } from './use-compact-now'

/** What the meter is read from: the same four on every surface that shows it. */
export interface ContextMeterSource {
  messages: readonly Message[]
  contextWindow?: number
  /**
   * The harness's own accounting for the last request: what it cost, the
   * input budget it was fit into, and what was left. The chars/4 estimate
   * over the loaded rows, against the model's raw window, only stands in
   * before the first generate: it grows with every live row and shrinks to
   * the elided tail page on reload.
   */
  reported?: ContextUsageReport
  /**
   * Auto-compact (chat-projects phase 3, §3.3.3): the size this
   * conversation compacts at against the reported `usable` (null: the
   * model's own limit) and the rule that set it. Absent on an engine without
   * it; shown only with a report, whose `usable` the size is measured on.
   */
  autocompact?: { effective: number | null; rule: AutocompactRule | null }
}

interface ContextUsageProps extends ContextMeterSource {
  /** Only the ring, in a square a thumb can hit: a phone's header. */
  compact?: boolean
  /** Absent where the agent cannot compact on request. */
  compactNow?: CompactNow | null
}

const WARN_THRESHOLD = 0.75
const DANGER_THRESHOLD = 0.9

type Tone = 'normal' | 'warn' | 'danger'

/** At rest the ring is the trigger's own quiet ink. */
const RING_TONE: Record<Tone, string> = {
  normal: '',
  warn: 'text-warn',
  danger: 'text-danger',
}
/** The ring takes the tone; text takes its `-strong`, which holds AA. */
const TEXT_TONE: Record<Tone, string> = {
  normal: 'text-ink',
  warn: 'text-warn-strong',
  danger: 'text-alert-strong',
}
const SHARE_TONE: Record<Tone, string> = {
  normal: 'bg-muted text-ink',
  warn: 'bg-warn-muted text-warn-strong',
  danger: 'bg-alert-muted text-alert-strong',
}
/** A window nobody broke down is one segment, in the tone. */
const TOTAL_TONE: Record<Tone, string> = {
  normal: 'bg-ink',
  warn: 'bg-warn',
  danger: 'bg-alert',
}

/**
 * One hue per kind of token, the ones the harness's own meter uses
 * (harness/ui/src/lib/legend.ts), so the two never disagree on a colour.
 */
const PART_TONE: Record<WindowPart['key'], string> = {
  system: 'bg-glyph-purple',
  summary: 'bg-glyph-purple-deep',
  skills: 'bg-glyph-teal',
  tools: 'bg-glyph-blue',
  user: 'bg-glyph-green',
  assistant: 'bg-glyph-green/70',
  results: 'bg-glyph-green/45',
  hooks: 'bg-glyph-amber',
  overhead: 'bg-ink/30',
}

function readMeter({
  estimate,
  contextWindow,
  reported,
  autocompact,
}: Omit<ContextMeterSource, 'messages'> & { estimate: number }) {
  const tokens = reported?.total ?? estimate
  // The reported budget already excludes the output allocation, so it, not
  // the model's raw window, is the capacity the last request was fit into.
  const capacity = reported?.usable ?? contextWindow
  const hasCapacity = capacity !== undefined && capacity > 0
  const ratio = hasCapacity ? Math.min(1, tokens / capacity) : 0
  const tone: Tone =
    ratio >= DANGER_THRESHOLD
      ? 'danger'
      : ratio >= WARN_THRESHOLD
        ? 'warn'
        : 'normal'
  // Auto-compact marks the meter only against the reported budget.
  const auto = reported && autocompact ? autocompact : null
  return {
    tokens,
    estimated: reported === undefined,
    capacity: hasCapacity ? capacity : null,
    ratio,
    percent: Math.round(ratio * 100),
    free: reported
      ? reported.free
      : hasCapacity
        ? Math.max(0, capacity - tokens)
        : null,
    tone,
    auto,
    tick: auto ? tickRatio(auto.effective, capacity) : null,
    autoLabel: auto?.effective != null ? meterLabel(auto.effective) : null,
    parts: windowParts(reported),
    model: reported?.model,
    provider: reported?.provider,
  }
}

type Meter = ReturnType<typeof readMeter>

function useMeter({
  messages,
  contextWindow,
  reported,
  autocompact,
}: ContextMeterSource): Meter {
  const estimate = useMemo(
    () => estimateConversationTokens(messages),
    [messages],
  )
  return readMeter({ estimate, contextWindow, reported, autocompact })
}

/**
 * The built-in context meter: a ring gauge, `used / window` counts and a
 * caret in the chat header, opening what fills the window: a popover beside
 * a pointer, a sheet on a phone. The harness worker's `context` chip
 * supersedes it with real per-step numbers; the two draw the same control.
 */
export function ContextUsage({
  compact = false,
  compactNow,
  ...source
}: ContextUsageProps) {
  const [open, setOpen] = useState(false)
  const meter = useMeter(source)
  const { tokens, capacity, percent, tone, autoLabel } = meter
  const label = `context: ${meter.estimated ? 'approximately ' : ''}${tokens.toLocaleString()} tokens${capacity !== null ? ` of ${capacity.toLocaleString()} (${percent}%)` : ''}${autoLabel ? `, ${autoLabel}` : ''} — click for details`

  // The meter is the control: the popover only hears its clicks.
  const control = (
    <Pressable
      data-context-meter={compact ? 'ring' : 'counts'}
      data-keep-mono=""
      className={cn(
        'flex items-center rounded-md text-ink-faint hover:text-ink aria-expanded:text-ink',
        compact
          ? 'size-control-touch shrink-0 justify-center'
          : 'gap-1.5 self-stretch px-0.5 font-mono text-xs',
      )}
    />
  )
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger aria-label={label} render={control}>
        <span
          role="progressbar"
          aria-label="context window usage"
          aria-valuenow={percent}
          aria-valuemin={0}
          aria-valuemax={100}
          className={cn('flex', RING_TONE[tone])}
        >
          <RingGauge
            ratio={meter.ratio}
            size={compact ? 18 : 16}
            stroke={2.5}
            tick={meter.tick}
          />
        </span>
        {compact ? null : (
          <>
            {/* Under 24rem the counts give way to the chat's title; the ring
                stays and the trigger's label still says everything. */}
            <span
              className={cn(
                'tabular-nums whitespace-nowrap @max-[24rem]:hidden pointer-coarse:@max-[30rem]:hidden',
                tone !== 'normal' && TEXT_TONE[tone],
              )}
            >
              {formatTokenCount(tokens)}
              {capacity !== null ? (
                <>
                  <span className="mx-1 text-ink-ghost">/</span>
                  {formatTokenCount(capacity)}
                </>
              ) : null}
            </span>
            {/* Wide surfaces only (§3.3.3): the pane's narrow form drops it
                with the caret. */}
            {autoLabel ? (
              <span
                data-autocompact-label=""
                className="whitespace-nowrap @max-[30rem]:hidden"
              >
                <span aria-hidden className="mr-1 text-ink-ghost">
                  ·
                </span>
                {autoLabel}
              </span>
            ) : null}
            <ChevronDown
              aria-hidden
              className={cn(
                'size-4 shrink-0 text-ink-ghost transition-transform duration-(--motion-duration-control) @max-[30rem]:hidden',
                open && 'rotate-180',
              )}
            />
          </>
        )}
      </PopoverTrigger>
      <ContextDetails
        meter={meter}
        compactNow={compactNow}
        onClose={() => setOpen(false)}
      />
    </Popover>
  )
}

/**
 * The same meter as the context pane's first row: the counts, the bar by
 * origin and when it compacts, opening the same breakdown.
 */
export function ContextUsageRow({
  compactNow,
  ...source
}: ContextMeterSource & { compactNow?: CompactNow | null }) {
  const [open, setOpen] = useState(false)
  const meter = useMeter(source)
  const { tokens, capacity, tone } = meter
  const control = (
    <Pressable
      data-context-used=""
      className="flex w-full shrink-0 flex-col gap-2 border-edge border-t px-4 py-3 text-left font-inter hover:bg-surface-hover"
    />
  )
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger render={control}>
        <span className="flex w-full items-baseline justify-between gap-3">
          <span className="text-sm font-semibold text-ink-faint">
            Context used
          </span>
          <span
            className={cn(
              'font-mono text-body tabular-nums',
              tone === 'normal' ? 'text-ink' : TEXT_TONE[tone],
            )}
          >
            {meter.estimated ? '~' : ''}
            {formatTokenCount(tokens)}
            {capacity !== null ? ` / ${formatTokenCount(capacity)}` : ''}
          </span>
        </span>
        <WindowBar meter={meter} />
        <span className="flex w-full items-center justify-between gap-3 text-body text-ink-faint">
          <span className="min-w-0 truncate">
            {compactNow?.state.phase === 'running'
              ? 'Compacting the conversation…'
              : meter.auto
                ? meter.auto.effective === null
                  ? "Compacts at the model's limit"
                  : meterLine(meter.auto.effective, meter.auto.rule)
                : 'What fills the context'}
          </span>
          <ChevronRight
            aria-hidden
            className="size-4 shrink-0 text-ink-ghost"
          />
        </span>
      </PopoverTrigger>
      <ContextDetails
        meter={meter}
        compactNow={compactNow}
        onClose={() => setOpen(false)}
      />
    </Popover>
  )
}

/** The window as one bar: a segment per origin, and where it compacts. */
function WindowBar({ meter, tall }: { meter: Meter; tall?: boolean }) {
  const { capacity, parts, tick, tokens, tone, percent } = meter
  if (capacity === null) return null
  const width = (share: number) => `${Math.min(100, share * 100)}%`
  return (
    <span
      role="progressbar"
      aria-label="share of the context window"
      aria-valuenow={percent}
      aria-valuemin={0}
      aria-valuemax={100}
      className={cn(
        'relative flex w-full gap-px rounded-full bg-surface-active',
        tall ? 'h-1.5' : 'h-1',
      )}
    >
      {parts.length > 0 ? (
        parts.map((part) => (
          <span
            key={part.key}
            data-window-part={part.key}
            className={cn(
              'h-full w-(--share) min-w-0.5 rounded-full',
              PART_TONE[part.key],
            )}
            style={
              { '--share': width(part.tokens / capacity) } as CSSProperties
            }
          />
        ))
      ) : (
        <span
          className={cn('h-full w-(--share) rounded-full', TOTAL_TONE[tone])}
          style={{ '--share': width(tokens / capacity) } as CSSProperties}
        />
      )}
      {tick !== null ? (
        <span
          aria-hidden
          data-window-tick=""
          className="absolute -inset-y-0.5 left-(--share) w-0.5 -translate-x-1/2 rounded-full bg-warn"
          style={{ '--share': width(tick) } as CSSProperties}
        />
      ) : null}
    </span>
  )
}

const ROW = 'flex min-h-7 items-center gap-2.5 text-sm'

/** The breakdown: how much, of what, when it compacts, and compacting now. */
function ContextDetails({
  meter,
  compactNow,
  onClose,
}: {
  meter: Meter
  compactNow?: CompactNow | null
  onClose: () => void
}) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const { tokens, capacity, parts, free, tone, auto } = meter
  const conversation = parts.filter((part) => part.conversation)
  const row = (part: WindowPart, nested = false) => (
    <div key={part.key} className={cn(ROW, nested && 'pl-5')}>
      <span
        aria-hidden
        className={cn('size-2.5 shrink-0 rounded-xs', PART_TONE[part.key])}
      />
      <dt className={cn('min-w-0 flex-1', nested && 'text-ink-faint')}>
        {part.label}
      </dt>
      <Amount tokens={part.tokens} capacity={capacity} quiet={nested} />
    </div>
  )
  return (
    <PopoverContent
      align="end"
      sideOffset={6}
      collisionPadding={8}
      aria-label="context details"
      className="max-h-[min(40rem,var(--available-height))] w-105 max-w-[calc(100vw-1rem)] overflow-y-auto"
    >
      <div className="flex flex-col gap-3 px-2 pt-1 pb-2">
        <div className="flex items-start gap-2">
          <div className="min-w-0 flex-1">
            <h3
              className={cn('font-semibold', phone ? 'text-lg' : 'text-base')}
            >
              Context usage
            </h3>
            <p className="truncate text-body text-ink-faint">
              {meter.estimated ? (
                'Estimated from the loaded messages'
              ) : meter.model ? (
                <>
                  <span className="font-mono">{meter.model}</span>
                  {meter.provider ? ` · ${meter.provider}` : ''} · last request
                </>
              ) : (
                'Last request'
              )}
            </p>
          </div>
          {phone ? (
            <IconButton
              label="Close"
              size="touch"
              tooltip={false}
              className="-mt-1 -mr-2.5"
              onClick={onClose}
            >
              <X aria-hidden className="size-5" />
            </IconButton>
          ) : null}
        </div>

        <div className="flex flex-col gap-2.5">
          <div className="flex items-baseline gap-2">
            <span className="text-2xl font-semibold tabular-nums">
              {meter.estimated ? '~' : ''}
              {formatTokenCount(tokens)}
            </span>
            <span className="min-w-0 flex-1 truncate text-sm text-ink-faint">
              {capacity !== null
                ? `of ${formatTokenCount(capacity)} tokens`
                : 'tokens'}
            </span>
            {capacity !== null ? (
              <span
                className={cn(
                  'rounded-md px-2 py-0.5 text-sm font-semibold tabular-nums',
                  SHARE_TONE[tone],
                )}
              >
                {sharePercent(tokens, capacity)}
              </span>
            ) : null}
          </div>
          <WindowBar meter={meter} tall />
          {auto ? (
            <p className="flex flex-wrap justify-between gap-x-3 text-body text-ink-faint">
              {/* A size names itself; the model's own limit does not. */}
              {auto.effective === null ? <span>Auto-compact</span> : null}
              <span data-autocompact-line="">
                {meterLine(auto.effective, auto.rule)}
              </span>
            </p>
          ) : null}
        </div>

        <dl className="flex flex-col">
          {parts.map((part) =>
            part.conversation ? (
              <Fragment key={part.key}>
                {part === conversation[0] ? (
                  <div className={ROW}>
                    <span
                      aria-hidden
                      className={cn(
                        'size-2.5 shrink-0 rounded-xs',
                        PART_TONE.user,
                      )}
                    />
                    <dt className="min-w-0 flex-1">Conversation</dt>
                    <Amount
                      tokens={conversation.reduce(
                        (sum, { tokens: own }) => sum + own,
                        0,
                      )}
                      capacity={capacity}
                    />
                  </div>
                ) : null}
                {row(part, true)}
              </Fragment>
            ) : (
              row(part)
            ),
          )}
          {free !== null ? (
            <div className={ROW}>
              <span
                aria-hidden
                className="size-2.5 shrink-0 rounded-xs bg-surface-active"
              />
              <dt className="min-w-0 flex-1">Free</dt>
              <Amount tokens={free} capacity={capacity} />
            </div>
          ) : null}
        </dl>

        {capacity === null ? (
          <p className="text-body text-ink-faint">
            The selected model did not report a context-window limit.
          </p>
        ) : null}

        {compactNow ? (
          <CompactNowAction
            compactNow={compactNow}
            touch={phone}
            onSent={onClose}
          />
        ) : null}
      </div>
    </PopoverContent>
  )
}

function Amount({
  tokens,
  capacity,
  quiet,
}: {
  tokens: number
  capacity: number | null
  quiet?: boolean
}) {
  return (
    <dd className="m-0 flex items-baseline font-mono text-body tabular-nums">
      <span className={cn(quiet && 'text-ink-faint')}>
        {formatTokenCount(tokens)}
      </span>
      {capacity !== null ? (
        <span className="w-11 text-right text-xs text-ink-faint">
          {sharePercent(tokens, capacity)}
        </span>
      ) : null}
    </dd>
  )
}

/** "Compact now": what it does, then that it is running, then how it went. */
function CompactNowAction({
  compactNow: { state, run, note },
  touch,
  onSent,
}: {
  compactNow: CompactNow
  touch: boolean
  /** It went out as a message: the conversation is where to look. */
  onSent: () => void
}) {
  const running = state.phase === 'running'
  const settled =
    state.phase === 'done' ||
    state.phase === 'refused' ||
    state.phase === 'failed'
      ? state
      : null
  return (
    <div
      data-compact-now={state.phase}
      className="flex flex-col gap-3 border-edge border-t pt-3"
    >
      <div role="status" className="flex min-w-0 items-start gap-2.5">
        {settled?.phase === 'done' ? (
          <Check aria-hidden className="mt-0.5 size-4 shrink-0 text-ok" />
        ) : settled?.phase === 'failed' ? (
          <CircleAlert
            aria-hidden
            className="mt-0.5 size-4 shrink-0 text-alert"
          />
        ) : null}
        <p className="min-w-0 text-body text-ink-faint [overflow-wrap:anywhere]">
          {settled ? (
            <span
              className={cn(
                'block text-sm font-medium',
                settled.phase === 'failed' ? 'text-alert-strong' : 'text-ink',
              )}
            >
              {settled.title}
            </span>
          ) : null}
          {running
            ? 'This can take a few minutes. It goes on if you close this.'
            : (settled?.detail ??
              note ??
              'Sums up the older messages for the agent. Everything stays in the conversation for you.')}
        </p>
      </div>
      <Button
        variant="secondary"
        size={touch ? 'touch' : 'default'}
        disabled={running}
        className="w-full"
        onClick={() => {
          run()
          if (note) onSent()
        }}
      >
        {running ? (
          <LoaderCircle aria-hidden className="motion-safe:animate-spin" />
        ) : null}
        {running ? 'Compacting…' : 'Compact now'}
      </Button>
    </div>
  )
}
