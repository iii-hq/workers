import { ChevronRight, ExternalLink, TriangleAlert } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { LiveRegion } from '@/components/ui/LiveRegion'
import { useLiveAnnouncer } from '@/hooks/use-live-announcer'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { DiscoveryOutcome, DiscoveryStatus } from '@/lib/models-catalog'
import { cn } from '@/lib/utils'

const COPY: Record<Exclude<DiscoveryOutcome, 'success'>, [string, string]> = {
  billing: [
    'Credits or spending limit',
    'xAI could not list models because the team has run out of credits or reached its monthly spending limit. Add credits or adjust the limit in xAI, then try again.',
  ],
  authentication: [
    'Authentication failed',
    'xAI rejected the credential. Check the API key in settings and try again.',
  ],
  permission: [
    'Access denied',
    'xAI did not allow the model lookup. Check the team and API key permissions.',
  ],
  rate_limit: [
    'Rate limit reached',
    'xAI has rate-limited model lookups. Wait a moment and try again.',
  ],
  unavailable: [
    'xAI unavailable',
    'Models could not be retrieved right now. Try again shortly.',
  ],
  invalid_response: [
    'Invalid response from xAI',
    'The lookup did not return a valid model list. Try again.',
  ],
  empty: [
    'No chat models available',
    'The lookup finished but returned no chat models.',
  ],
  not_configured: [
    'Configure xAI',
    'Add a credential in settings to look up models.',
  ],
}

/** One body shared by the desktop popover and the existing phone sheet. */
export function XaiDiscoveryStatus({
  status,
  onRetry,
  unavailable,
  flat = false,
}: {
  status: DiscoveryStatus
  onRetry?: () => Promise<void>
  unavailable?: boolean
  /** In a flat search list: no provider section holds xAI's rows, so a
   *  successful re-check focuses the first xAI model in the whole list. */
  flat?: boolean
}) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const [pending, setPending] = useState(false)
  const [retryFailed, setRetryFailed] = useState(false)
  const { announcement, announce } = useLiveAnnouncer()
  const container = useRef<HTMLDivElement>(null)
  const previousOutcome = useRef(status.outcome)
  const retryOrigin = useRef(false)
  useEffect(() => {
    if (
      previousOutcome.current !== status.outcome &&
      (status.outcome === 'success' || status.outcome === 'empty')
    ) {
      announce(
        status.outcome === 'success'
          ? 'xAI models updated.'
          : 'xAI lookup complete: no chat models available.',
      )
      if (retryOrigin.current && status.outcome === 'success') {
        const scope = flat
          ? container.current?.closest('[role="menu"], [role="dialog"]')
          : container.current?.closest('section')
        scope
          ?.querySelector<HTMLButtonElement>(
            flat
              ? '[data-model-option^="xai::"]:not(:disabled)'
              : '[data-model-option]:not(:disabled)',
          )
          ?.focus()
      }
    }
    previousOutcome.current = status.outcome
  }, [status.outcome, announce, flat])

  async function retry() {
    if (pending || !onRetry) return
    retryOrigin.current = true
    setPending(true)
    setRetryFailed(false)
    announce('Checking xAI models.')
    try {
      await onRetry()
    } catch {
      setRetryFailed(true)
      announce(
        'The check could not be completed. The last diagnostic has been kept.',
      )
    } finally {
      setPending(false)
    }
  }

  const copy = status.outcome === 'success' ? null : COPY[status.outcome]
  // An empty catalog or no key yet is a fact, not something that went wrong.
  const plain =
    status.outcome === 'empty' || status.outcome === 'not_configured'
  return (
    <div ref={container}>
      <LiveRegion announcement={announcement} />
      {copy ? (
        <div
          data-xai-discovery={status.outcome}
          className={cn(
            'my-1 flex min-w-0 flex-col gap-2 rounded-xl border p-3.5 text-body',
            plain
              ? 'border-edge bg-card'
              : 'border-attention-edge bg-attention-surface',
          )}
        >
          <p
            className={cn(
              'flex items-center gap-2 text-sm font-semibold',
              plain ? 'text-ink' : 'text-attention',
            )}
          >
            {plain ? null : (
              <TriangleAlert className="size-4 shrink-0" aria-hidden />
            )}
            {copy[0]}
          </p>
          <p className="text-pretty text-ink">{copy[1]}</p>
          {retryFailed ? (
            <p className="text-pretty text-ink-faint">
              The check could not be completed. The last diagnostic has been
              kept.
            </p>
          ) : null}
          <div className="flex min-w-0 gap-2 pt-1">
            {onRetry ? (
              <Button
                type="button"
                variant="secondary"
                size={phone ? 'touch' : 'lg'}
                disabled={pending || unavailable}
                aria-busy={pending}
                onClick={() => void retry()}
                className="flex-1"
              >
                {pending ? 'Checking…' : 'Check again'}
              </Button>
            ) : null}
            <Button
              variant="secondary"
              size={phone ? 'touch' : 'lg'}
              nativeButton={false}
              render={
                <a
                  href="https://console.x.ai"
                  target="_blank"
                  rel="noopener noreferrer"
                />
              }
              className="flex-1"
            >
              xAI console
              <ExternalLink
                aria-hidden
                data-icon="inline-end"
                className="text-ink-faint"
              />
            </Button>
          </div>
          <details className="group/details">
            <summary className="flex cursor-pointer list-none items-center gap-1.5 rounded-sm py-1 text-ink-faint hover:text-ink focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
              <ChevronRight
                aria-hidden
                className="size-4 shrink-0 group-open/details:rotate-90"
              />
              Technical details
            </summary>
            <p className="pt-1 pl-5.5 text-ink-faint">
              Source: xAI · Operation: model lookup
              {status.http_status ? ` · HTTP ${status.http_status}` : ''}
              {status.code ? ` / ${status.code}` : ''}
            </p>
          </details>
        </div>
      ) : null}
      {copy && status.stale ? (
        <p className="px-2 py-1.5 text-body text-ink-faint">
          Previous catalog, may be out of date
        </p>
      ) : null}
    </div>
  )
}
