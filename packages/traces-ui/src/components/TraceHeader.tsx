/**
 * The trace card's top: who ran it and what it was, then the numbers that
 * describe the run at a glance — one quiet line of label·value pairs. On a
 * wide card the numbers ride the title row itself; on a narrower one they
 * drop to a single line under the title (wrapping, never truncating), so
 * the header gives the timeline below as much of the pane as it can.
 *
 * Everything shown is derived from the spans already loaded: duration,
 * span and worker counts, the span with the most self time (the same span
 * the Waterfall tags — the old "Longest span" was always the root, i.e.
 * the duration again, and disagreed with that tag), how many are running
 * (the Live badge breathes while any are) and how many failed.
 */

import { Check, Copy, LocateFixed, X } from '@iii-workers/icons'
import { useEffect, useMemo, useRef } from 'react'
import { slowestBySelfTime } from '../lib/selfTime'
import { formatSpanLabel, isEngineRoutingSpan } from '../lib/spanLabel'
import type { TraceChatLink } from '../lib/traceChatLink'
import { getWorkerColor } from '../lib/traceColors'
import type { VisualizationSpan, WaterfallData } from '../lib/traceTransform'
import {
  formatDuration,
  getWorkerName,
  useCopyToClipboard,
} from '../lib/traceUtils'
import { Button } from '../ui/shadcn/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/shadcn/tooltip'
import { cn } from '../ui/utils'
import { LiveBadge } from './LiveBadge'

interface TraceHeaderProps {
  data: WaterfallData
  traceId: string
  onClose: () => void
  onSpanClick?: (span: VisualizationSpan) => void
  /** The chat session/turn behind this trace, when its spans carry it. */
  chatLink?: TraceChatLink | null
  /** Open the linked conversation AND land on this trace's turn. */
  onOpenMessage?: (link: TraceChatLink) => void
  /** Non-null while the paged seed still sweeps — the painted detail is
   *  incomplete and the span count counts up instead of stating a total. */
  loadingSpans?: { loaded: number; total: number } | null
}

interface Stat {
  label: string
  value: string
  /** `alert` paints the value red when it is non-zero. */
  tone?: 'alert'
  title?: string
}

function StatCell({ label, value, tone, title }: Stat) {
  const hot = tone === 'alert' && value !== '0'
  return (
    <div
      className="flex items-baseline gap-1.5 whitespace-nowrap"
      title={title}
    >
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd
        className={cn(
          'font-mono text-[13px] font-medium tabular-nums',
          hot ? 'text-alert-strong' : 'text-foreground',
        )}
      >
        {value}
      </dd>
    </div>
  )
}

export function TraceHeader({
  data,
  traceId,
  onClose,
  chatLink,
  onOpenMessage,
  loadingSpans,
}: TraceHeaderProps) {
  const { copiedKey, copy } = useCopyToClipboard()
  const copied = copiedKey === 'traceId'
  const rootSpan = data.spans.find((s) => s.depth === 0)
  const rootWorker = rootSpan ? getWorkerName(rootSpan) : 'trace'
  const title = rootSpan ? formatSpanLabel(rootSpan) : 'Trace'

  const stats = useMemo(() => {
    let errors = 0
    let running = 0
    const workers = new Set<string>()
    for (const span of data.spans) {
      if (span.status === 'error') errors++
      if (span.pending) running++
      workers.add(getWorkerName(span))
    }
    const top = slowestBySelfTime(
      data.spans,
      data.total_duration_ms || 1,
      (s) => !isEngineRoutingSpan(s),
    )
    const selfTime = top
      ? {
          span: data.spans.find((s) => s.span_id === top.spanId) ?? null,
          ms: top.selfMs,
        }
      : null
    return { errors, running, selfTime, workers: workers.size }
  }, [data.spans, data.total_duration_ms])

  // Closing the detail hands focus back to its row in the list, when the
  // close took focus with it (the ✕, or Escape from inside the detail).
  // Only once the row says it collapsed: a reload swapping this header for
  // the skeleton must not pull focus away.
  const traceIdRef = useRef(traceId)
  traceIdRef.current = traceId
  useEffect(
    () => () => {
      const id = traceIdRef.current
      requestAnimationFrame(() => {
        const active = document.activeElement
        if (active && active !== document.body) return
        document
          .querySelector<HTMLElement>(
            `[data-trace-row-id="${CSS.escape(id)}"] button[aria-expanded="false"]`,
          )
          ?.focus()
      })
    },
    [],
  )

  const live = stats.running > 0 || loadingSpans !== null
  const spanCount = loadingSpans
    ? `${Math.min(loadingSpans.loaded, loadingSpans.total)}/${loadingSpans.total}`
    : String(data.span_count)

  const cells: Stat[] = [
    { label: 'Duration', value: formatDuration(data.total_duration_ms) },
    { label: 'Spans', value: spanCount },
    { label: 'Workers', value: String(stats.workers) },
    {
      label: 'Most self time',
      value: stats.selfTime ? formatDuration(stats.selfTime.ms) : '—',
      title: stats.selfTime?.span
        ? `${formatSpanLabel(stats.selfTime.span)}: time in the span itself, not counting its children`
        : undefined,
    },
    { label: 'Running', value: String(stats.running) },
    { label: 'Errors', value: String(stats.errors), tone: 'alert' },
  ]

  return (
    <div className="@container shrink-0 font-inter">
      {/* Title row: the worker's colour as the mark, the root span as the
          name, the stats, the trace id to copy, and the run's state on the
          right. Below @5xl the stats wrap onto their own line under the
          title (order-last + full basis), indented to the title's text. */}
      <div className="flex min-h-10 flex-wrap items-center gap-x-2 py-1.5 pr-2 pl-3">
        <span
          aria-hidden
          className="size-2 shrink-0 rounded-full"
          style={{ backgroundColor: getWorkerColor(rootWorker) }}
        />
        {/* The heading is the span alone; the worker beside it is its own
            text, so a screen reader doesn't run them into one word
            ("shop::checkoutiii-node"). */}
        <div
          className="min-w-0 flex-1 truncate"
          title={rootSpan?.name ?? 'Trace details'}
        >
          <h2 className="inline text-[13px] font-semibold text-foreground">
            {title}
          </h2>{' '}
          <span className="ml-1 text-xs font-normal text-muted-foreground">
            <span className="sr-only">on </span>
            {rootWorker}
          </span>
        </div>
        <dl
          aria-label="trace stats"
          className="order-last flex basis-full flex-wrap items-baseline gap-x-4 gap-y-0.5 pt-0.5 pl-4 @5xl:order-none @5xl:shrink-0 @5xl:basis-auto @5xl:flex-nowrap @5xl:pt-0 @5xl:pr-2 @5xl:pl-0"
        >
          {cells.map((cell) => (
            <StatCell key={cell.label} {...cell} />
          ))}
        </dl>
        <Tooltip>
          <TooltipTrigger
            render={
              <button
                type="button"
                onClick={() => copy('traceId', traceId)}
                aria-label="copy trace id"
                className="group hidden h-6 shrink-0 items-center gap-1 rounded-md px-1.5 font-mono text-[11px] text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50 @lg:flex"
              >
                <span className="tabular-nums">{traceId.substring(0, 12)}</span>
                {copied ? (
                  <Check className="size-4 text-ok" aria-hidden />
                ) : (
                  <Copy
                    className="size-4 opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100"
                    aria-hidden
                  />
                )}
              </button>
            }
          />
          <TooltipContent side="bottom">Copy trace id</TooltipContent>
        </Tooltip>
        <LiveBadge live={live} />
        {chatLink?.turnId && onOpenMessage ? (
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  onClick={() => onOpenMessage(chatLink)}
                  aria-label="go to message"
                >
                  <LocateFixed />
                </Button>
              }
            />
            <TooltipContent side="bottom">
              Open the chat at this trace's message
            </TooltipContent>
          </Tooltip>
        ) : null}
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                onClick={onClose}
                aria-label="close trace detail"
              >
                <X />
              </Button>
            }
          />
          <TooltipContent side="bottom">Close (Esc)</TooltipContent>
        </Tooltip>
      </div>
    </div>
  )
}
