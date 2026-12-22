import {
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
import {
  Card,
  CardBody,
  CardHeader,
  CardHighlight,
} from '@/components/ui/Surface'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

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

  return (
    <Card
      className={cn('@container', className)}
      data-error-card=""
      data-error-retryable={retryable || undefined}
      role="alert"
      aria-labelledby={titleId}
    >
      <CardHeader className="items-start border-b border-edge p-4 sm:p-3">
        <CircleAlert
          aria-hidden
          className="size-5 shrink-0 text-warn sm:size-4"
        />
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <div
              id={titleId}
              className="min-w-0 text-balance font-sans text-base font-medium text-ink sm:text-sm"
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
              <Chip tone="warning">{badge}</Chip>
            ) : null}
            {retryable ? <Chip tone="accent">Retryable</Chip> : null}
          </div>
        </div>
      </CardHeader>

      <CardBody className="p-0">
        <div className="flex min-w-0 flex-col gap-4">
          <p className="whitespace-pre-wrap break-words text-pretty font-sans text-base text-ink sm:text-sm">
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
          <div className="border-t border-edge p-4 sm:p-3">
            <CardHighlight className="flex items-start gap-3 p-3">
              <Wrench
                aria-hidden
                className="size-5 shrink-0 text-warn sm:size-4"
              />
              <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                <div className="font-sans text-base font-semibold text-ink sm:text-sm">
                  {guidanceTitle}
                </div>
                <div className="text-pretty font-sans text-base text-ink-faint sm:text-sm">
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
            <div className="bg-surface px-4 py-2 iii-ui-eyebrow sm:px-3">
              Partial output
            </div>
            {output}
          </section>
        ) : null}

        {technicalDetails ? (
          <details className="group border-t border-edge">
            <summary className="relative flex min-w-0 cursor-pointer list-none items-center gap-2 p-4 font-sans text-base font-medium text-ink-faint select-none hover:text-ink focus-visible:ring-3 focus-visible:outline-none focus-visible:-outline-offset-2 focus-visible:ring-ring/50 sm:p-3 sm:text-sm">
              <span
                className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
                aria-hidden="true"
              />
              <ChevronRight
                aria-hidden
                className="size-5 shrink-0 text-ink-faint transition-transform duration-[var(--motion-duration-control)] group-open:rotate-90 motion-reduce:transition-none sm:size-4"
              />
              <span>Technical details</span>
            </summary>
            <pre className="max-h-64 overflow-auto border-t border-edge bg-muted p-4 font-mono text-base whitespace-pre-wrap break-words text-ink-faint sm:p-3 sm:text-body">
              <code>{technicalDetails}</code>
            </pre>
          </details>
        ) : null}

        {docsUrl ? (
          <div className="border-t border-edge p-4 font-sans text-base font-medium sm:p-3 sm:text-sm">
            <a
              href={docsUrl}
              target="_blank"
              rel="noreferrer noopener"
              className="flex w-fit items-center gap-2 text-accent-ink hover:underline focus-visible:ring-3 focus-visible:outline-none focus-visible:outline-offset-2 focus-visible:ring-ring/50"
            >
              <span>Open documentation</span>
              <ExternalLink
                aria-hidden
                className="size-5 shrink-0 text-accent-ink sm:size-4"
              />
            </a>
          </div>
        ) : null}
      </CardBody>
    </Card>
  )
}
