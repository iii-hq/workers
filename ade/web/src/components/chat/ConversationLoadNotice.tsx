import { Button } from '@/components/shadcn/button'

export function ConversationLoadNotice({
  loading,
  error,
  onRetry,
}: {
  loading: boolean
  error?: string | null
  onRetry: () => void
}) {
  if (!loading && !error) return null
  // A zero-height anchor with the note floating from it: the list and the
  // chat below keep their place while it comes and goes (as a band in the
  // flow it pushed both down 45px on every load, and again on a failure).
  return (
    <div className="relative z-20 h-0 shrink-0">
      <div
        role={error ? 'alert' : 'status'}
        className="absolute top-2 left-1/2 flex w-max max-w-[calc(100%-1.5rem)] -translate-x-1/2 flex-wrap items-center justify-between gap-3 rounded-lg bg-popover px-4 py-3 font-sans text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge"
      >
        <div className="min-w-0 flex-1">
          <p className="font-medium">{error || 'Loading conversations…'}</p>
          {error ? (
            <p className="text-ink-faint">
              Existing messages are still shown where available. Try loading
              again.
            </p>
          ) : null}
        </div>
        {error ? (
          <Button type="button" variant="secondary" size="lg" onClick={onRetry}>
            Try again
          </Button>
        ) : null}
      </div>
    </div>
  )
}
