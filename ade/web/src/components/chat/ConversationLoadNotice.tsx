import { Button } from '@/components/shadcn/button'
import { FloatingNotice } from '@/components/ui/FloatingNotice'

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
      <FloatingNotice
        inPane
        urgent={!!error}
        actions={
          error ? (
            <Button
              type="button"
              variant="secondary"
              size="lg"
              onClick={onRetry}
            >
              Try again
            </Button>
          ) : null
        }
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
      </FloatingNotice>
    </div>
  )
}
