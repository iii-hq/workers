import {
  Ban,
  ChevronRight,
  CircleAlert,
  ExternalLink,
  Wrench,
} from '@iii-workers/icons'
import { type ReactNode, useId } from 'react'
import { Chip } from '@/components/ui/Chip'
import { Eyebrow } from '@/components/ui/Eyebrow'
import {
  factLabelClassName,
  factMonoValueClassName,
} from '@/components/ui/FactCard'
import { Card, CardHighlight } from '@/components/ui/Surface'
import { cn } from '@/lib/utils'

export interface ErrorCardMetadata {
  label: string
  value: ReactNode
}

export interface ErrorCardProps {
  badge: string
  title: string
  message: string
  category?: string
  retryable?: boolean
  metadata?: readonly ErrorCardMetadata[]
  guidanceTitle?: string
  guidance?: ReactNode
  technicalDetails?: string
  docsUrl?: string
  output?: ReactNode
  className?: string
}

/** Shared, user-facing error surface for failed function calls and invocations. */
export function ErrorCard({
  badge,
  title,
  message,
  category,
  retryable,
  metadata = [],
  guidanceTitle = 'Suggested fix',
  guidance,
  technicalDetails,
  docsUrl,
  output,
  className,
}: ErrorCardProps) {
  const titleId = useId()
  // Refused is not broken: the row says it in the same grey.
  const denied = badge.toLowerCase() === 'denied'
  const Mark = denied ? Ban : CircleAlert

  return (
    <Card
      className={cn('@container', className)}
      data-error-card=""
      data-error-retryable={retryable || undefined}
      role="alert"
      aria-labelledby={titleId}
    >
      <div className="flex min-w-0 items-start gap-2.5 p-3 pb-1.5">
        <Mark
          aria-hidden
          className={cn(
            'mt-0.5 size-4 shrink-0',
            denied ? 'text-ink-faint' : 'text-alert',
          )}
        />
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <div
              id={titleId}
              className="min-w-0 text-balance font-sans text-sm font-medium text-ink"
            >
              {title}
            </div>
            {category ? (
              <Eyebrow as="div" className="text-ink-faint">
                {category}
              </Eyebrow>
            ) : null}
            <div className="flex-1" />
            {/* "Error" beside "Call failed" said it twice; a badge stays
                only when it adds a fact (Timeout, Denied…). */}
            {badge && badge.toLowerCase() !== 'error' ? (
              <Chip tone={denied ? 'neutral' : 'danger'}>{badge}</Chip>
            ) : null}
            {retryable ? <Chip tone="accent">Retryable</Chip> : null}
          </div>
        </div>
      </div>

      <div>
        <div className="flex min-w-0 flex-col gap-3 pr-3 pb-3 pl-9.5">
          <p className="whitespace-pre-wrap break-words text-pretty font-sans text-sm text-ink">
            {message}
          </p>

          {metadata.length > 0 ? (
            <dl className="flex min-w-0 flex-col gap-3">
              {metadata.map((item) => (
                <div
                  key={item.label}
                  className="flex min-w-0 flex-col gap-1 @md:flex-row @md:gap-4"
                >
                  <dt className={cn(factLabelClassName, 'shrink-0 @md:w-28')}>
                    {item.label}
                  </dt>
                  <dd
                    className={cn(
                      factMonoValueClassName,
                      'min-w-0 break-words text-ink-faint',
                    )}
                  >
                    {item.value}
                  </dd>
                </div>
              ))}
            </dl>
          ) : null}
        </div>

        {guidance ? (
          <div className="border-t border-edge p-3">
            <CardHighlight className="flex items-start gap-3 p-3">
              <Wrench
                aria-hidden
                className="mt-0.5 size-4 shrink-0 text-ink-faint"
              />
              <div className="flex min-w-0 flex-1 flex-col gap-1">
                <div className="font-sans text-sm font-medium text-ink">
                  {guidanceTitle}
                </div>
                <div className="text-pretty font-sans text-sm text-ink-faint">
                  {guidance}
                </div>
              </div>
            </CardHighlight>
          </div>
        ) : null}

        {output ? (
          <section
            className="border-t border-edge"
            aria-label="Partial command output"
          >
            <div className="bg-surface px-3 py-2 iii-ui-eyebrow">
              Partial output
            </div>
            {output}
          </section>
        ) : null}

        {technicalDetails ? (
          <details className="group border-t border-edge">
            <summary className="relative flex min-w-0 cursor-pointer list-none items-center min-h-11 gap-2 px-3 font-sans text-sm font-medium text-ink-faint select-none hover:text-ink focus-visible:ring-3 focus-visible:outline-none focus-visible:-outline-offset-2 focus-visible:ring-ring/50">
              <ChevronRight
                aria-hidden
                className="size-4 shrink-0 text-ink-faint transition-transform duration-(--motion-duration-control) group-open:rotate-90 motion-reduce:transition-none"
              />
              <span>Technical details</span>
            </summary>
            <pre className="max-h-64 overflow-auto border-t border-edge bg-muted p-3 font-geist-mono text-xs leading-5 whitespace-pre-wrap break-words text-ink-faint">
              <code>{technicalDetails}</code>
            </pre>
          </details>
        ) : null}

        {docsUrl ? (
          <div className="border-t border-edge px-3 font-sans text-sm font-medium">
            <a
              href={docsUrl}
              target="_blank"
              rel="noreferrer noopener"
              className="flex min-h-11 w-fit items-center gap-2 text-accent-ink hover:underline focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-offset-2 focus-visible:ring-ring/50"
            >
              <span>Open documentation</span>
              <ExternalLink
                aria-hidden
                className="size-4 shrink-0 text-accent-ink"
              />
            </a>
          </div>
        ) : null}
      </div>
    </Card>
  )
}
