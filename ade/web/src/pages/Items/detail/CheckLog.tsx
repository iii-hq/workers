// From T3 Code (MIT), see ade/NOTICE.
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import {
  Check as CheckIcon,
  Copy,
  ExternalLink,
  RefreshCw,
} from '@iii-workers/icons'
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useCallback } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { cn } from '@/lib/utils'
import { problemOf, runAction } from '../api/calls'
import type { Check, CheckLog, CheckStep } from '../types'
import { findAction } from './allowed-actions'
import { CheckMark, RunAgain } from './ChecksList'
import { checkWords, nameOf } from './checks'
import { useItemActions } from './item-actions'
import { ServiceLink, webUrl } from './ServiceLink'

const placeOf = ({ job, step }: CheckStep) => (step ? `${job} / ${step}` : job)

const NO_STEPS: CheckStep[] = []

/** What a failed check printed, beside the item instead of on the service. */
export function CheckLogDialog({
  check,
  isGone,
  onClose,
  onRefresh,
}: {
  /** As it is now, or as it was last. */
  check: Check
  /** The newest reading of the item has no such check. */
  isGone: boolean
  onClose: () => void
  /** Reads the item with its checks again. */
  onRefresh: () => void
}) {
  const { worker, answer, service } = useItemActions()
  const log = isGone ? undefined : findAction(check.can, 'log')
  const query = useQuery({
    // By its input: a check that ran again has another log.
    queryKey: ['items', 'log', worker, answer.item.id, log?.input],
    queryFn: async () => {
      if (!log) return NO_STEPS
      const { steps } = await runAction<CheckLog>(log)
      if (!Array.isArray(steps))
        throw new Error('Its worker answered without the log.')
      return steps
    },
    enabled: !!log,
    // None yet: it may be there the next time somebody looks.
    staleTime: ({ state }) =>
      state.data?.length ? Number.POSITIVE_INFINITY : 0,
    retry: false,
  })
  const steps = query.data ?? NO_STEPS
  const { state, copy } = useCopyFlash(
    steps.map((step) => [placeOf(step), ...step.lines].join('\n')).join('\n\n'),
  )
  const failure = query.error ? problemOf(query.error).message : null
  const url = webUrl(check.url)
  // The end says why it failed. By the reading, so it stays where somebody
  // scrolled to until there is another one.
  const toTheEnd = useCallback((node: HTMLElement | null) => {
    if (node) node.scrollTop = node.scrollHeight
  }, [])

  const nothing = isGone
    ? 'The newest run has no such check.'
    : query.isFetching && !query.data
      ? 'Reading the log…'
      : failure
        ? null
        : !log
          ? check.state === 'running'
            ? 'It is running. Its log can be read here once it has failed.'
            : 'There is no log to read here.'
          : 'There is no log yet, or it was deleted.'

  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())}>
      <FormDialogContent className="flex h-[min(82dvh,47.5rem)] flex-col overflow-hidden [--dialog-max-width:56rem]">
        <div className="shrink-0 space-y-1 border-b border-border px-5 pt-5 pb-3">
          <div className="flex min-w-0 items-center gap-2 pr-6">
            <CheckMark check={check} />
            <FormDialogTitle dir="auto" className="min-w-0">
              <span className="block truncate">{nameOf(check)}</span>
            </FormDialogTitle>
          </div>
          <FormDialogDescription>{checkWords(check)}</FormDialogDescription>
          <div className="flex flex-wrap items-center gap-1.5 pt-1">
            <Button
              size="xs"
              variant="secondary"
              disabled={query.isFetching}
              onClick={() => {
                if (log) void query.refetch()
                onRefresh()
              }}
            >
              <RefreshCw aria-hidden />
              Refresh
            </Button>
            {steps.length > 0 ? (
              <Button size="xs" variant="secondary" onClick={copy}>
                {state === 'copied' ? (
                  <CheckIcon aria-hidden />
                ) : (
                  <Copy aria-hidden />
                )}
                {state === 'copied'
                  ? 'Copied'
                  : state === 'failed'
                    ? 'Not copied'
                    : 'Copy'}
              </Button>
            ) : null}
            {isGone ? null : (
              <RunAgain check={check} variant="secondary" onAsk={onClose} />
            )}
            {url ? (
              <ServiceLink size="xs" variant="quiet" url={url}>
                <ExternalLink aria-hidden />
                Open on {service}
              </ServiceLink>
            ) : null}
          </div>
        </div>
        {failure ? (
          <p
            role="alert"
            className="shrink-0 px-5 pt-3 text-xs text-alert wrap-anywhere"
          >
            The log could not be read: {failure}
          </p>
        ) : null}
        {steps.length > 0 ? (
          <section
            key={query.dataUpdatedAt}
            ref={toTheEnd}
            aria-label="Log"
            // biome-ignore lint/a11y/noNoninteractiveTabindex: the arrow keys scroll it
            tabIndex={0}
            className="m-5 mt-3 min-h-0 flex-1 overflow-auto rounded-lg border border-border bg-muted p-3 font-code text-xs leading-relaxed outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
          >
            {steps.map((step, index) => (
              <Step
                // biome-ignore lint/suspicious/noArrayIndexKey: two can have one name, and they come as a whole
                key={index}
                step={step}
              />
            ))}
          </section>
        ) : nothing ? (
          <Quiet>{nothing}</Quiet>
        ) : null}
      </FormDialogContent>
    </Dialog>
  )
}

const Quiet = ({ children }: { children: ReactNode }) => (
  <p role="status" className="px-5 py-6 text-xs text-ink-faint">
    {children}
  </p>
)

/** Text of others: only ever shown as text. */
function Step({ step }: { step: CheckStep }) {
  const errors = new Set(step.errors)
  return (
    <div className="mb-4 w-max min-w-full last:mb-0">
      <h3 className="sticky left-0 w-fit font-medium text-ink">
        {placeOf(step)}
      </h3>
      {step.left_out ? (
        <p className="sticky left-0 w-fit text-ink-faint italic">
          {step.left_out === 1
            ? '1 line before this isn’t shown.'
            : `${step.left_out} lines before this aren’t shown.`}
        </p>
      ) : null}
      <pre dir="ltr" className="whitespace-pre">
        {step.lines.map((line, index) => (
          <span
            // biome-ignore lint/suspicious/noArrayIndexKey: they never change places
            key={index}
            className={cn('block', errors.has(line) && 'text-alert')}
          >
            {line || ' '}
          </span>
        ))}
      </pre>
    </div>
  )
}
