import { Check, CircleAlert, CircleDashed, Copy } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { copyTextToClipboard } from '@/lib/clipboard'
import { JsonHighlight } from '@/lib/syntax'
import { cn } from '@/lib/utils'

// viewport: phone chrome — on a phone these details are a sheet, which scrolls
// as one: a payload there has no second scroll of its own. See
// viewport-breakpoint-conformance.test.ts.

/*
 * What an observer's details are made of, wherever they show (the receipt of
 * `harness::observe`, an event in the transcript, the observer's own sheet):
 * its rule as steps on a line (when, only if, then), facts as rows with a
 * hairline between them, and payloads under a plain heading.
 */

export type ObserverStepTone = 'ok' | 'alert' | 'waiting'

const STEP_TONE: Record<
  ObserverStepTone,
  { icon: typeof Check; className: string }
> = {
  ok: { icon: Check, className: 'text-ok' },
  alert: { icon: CircleAlert, className: 'text-alert' },
  waiting: { icon: CircleDashed, className: 'text-ink-faint' },
}

/** The rule, step by step. */
export function ObserverSteps({ children }: { children: ReactNode }) {
  return (
    <ol className="min-w-0" data-observer-execution-trace="true">
      {children}
    </ol>
  )
}

export function ObserverStep({
  kind,
  label,
  title,
  mono = false,
  state,
  children,
}: {
  kind: 'when' | 'if' | 'then'
  label: string
  title: string
  /** The title is a machine identifier (a function id). */
  mono?: boolean
  /** How this step went, for an event. */
  state?: { text: string; tone: ObserverStepTone }
  children?: ReactNode
}) {
  const tone = state ? STEP_TONE[state.tone] : null
  return (
    <li
      className="group/step relative flex min-w-0 flex-col gap-0.5 pb-4 pl-7 last:pb-0"
      data-observer-flow-card={kind}
    >
      <span
        aria-hidden
        className="absolute top-1.5 left-1 size-2 rounded-full bg-ink-ghost group-last/step:bg-ink"
      />
      <span
        aria-hidden
        className="absolute top-5 -bottom-0.5 left-2 w-px -translate-x-1/2 bg-edge group-last/step:hidden"
      />
      <div className="text-body text-ink-faint">{label}</div>
      <div className="flex min-w-0 flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
        <span
          className={cn(
            'min-w-0 wrap-anywhere text-ink',
            mono ? 'font-geist-mono text-body' : 'text-sm',
          )}
        >
          {title}
        </span>
        {state && tone ? (
          <span
            className={cn(
              'inline-flex shrink-0 items-center gap-1.5 text-body',
              tone.className,
            )}
            data-observer-step-state={state.tone}
          >
            <tone.icon aria-hidden className="size-4 self-center" />
            {state.text}
          </span>
        ) : null}
      </div>
      {children}
    </li>
  )
}

export interface ObserverFact {
  label: string
  value: ReactNode
  /** Machine-produced value (an id, a path). */
  mono?: boolean
  /** The machine name under the words (a function id). */
  detail?: string
}

/** Facts, one row each, with a hairline between them. */
export function ObserverFacts({
  items,
  className,
}: {
  items: readonly ObserverFact[]
  className?: string
}) {
  return (
    <dl className={cn('min-w-0 divide-y divide-edge text-sm', className)}>
      {items.map((item) => (
        <div
          key={item.label}
          className="grid grid-cols-[6rem_minmax(0,1fr)] gap-3 py-2"
          data-observer-activity-stat={item.label.toLowerCase()}
        >
          <dt className="text-ink-faint">{item.label}</dt>
          <dd
            className={cn(
              'min-w-0 text-ink tabular-nums',
              item.mono
                ? 'self-center font-geist-mono text-body break-all'
                : 'wrap-anywhere',
            )}
          >
            {item.value}
            {item.detail ? (
              <div className="mt-0.5 font-geist-mono text-xs break-all text-ink-faint">
                {item.detail}
              </div>
            ) : null}
          </dd>
        </div>
      ))}
    </dl>
  )
}

/** A payload under its name, with a way to copy it. */
export function ObserverJsonPane({
  label,
  value,
}: {
  label: string
  value: unknown
}) {
  const json = safeJson(value)
  const [copied, setCopied] = useState(false)
  return (
    <section
      className="min-w-0"
      data-function-pane={label.toLowerCase().replaceAll(' ', '-')}
    >
      <div className="flex min-w-0 items-center gap-2 pb-1">
        <h4 className="min-w-0 flex-1 truncate text-sm font-medium text-ink">
          {label}
        </h4>
        <IconButton
          label={copied ? 'copied' : `copy ${label}`}
          tooltip={copied ? 'Copied' : 'Copy'}
          className="pointer-coarse:size-control-touch"
          onClick={() => {
            void copyTextToClipboard(json).then((ok) => {
              if (!ok) return
              setCopied(true)
              window.setTimeout(() => setCopied(false), 1200)
            })
          }}
        >
          {copied ? (
            <Check aria-hidden className="size-4" />
          ) : (
            <Copy aria-hidden className="size-4" />
          )}
        </IconButton>
      </div>
      <div className="max-h-64 overflow-auto rounded-lg border border-edge max-sm:max-h-none">
        <JsonHighlight code={json} wrap />
      </div>
    </section>
  )
}

const safeJson = (value: unknown): string => {
  try {
    return JSON.stringify(value, null, 2) ?? String(value)
  } catch {
    return '[unserializable value]'
  }
}
