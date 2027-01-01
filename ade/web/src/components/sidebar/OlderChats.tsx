import { Button } from '@/components/shadcn/button'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'

/** The end of the archived chats read so far. */
export function ArchiveEnd({
  archive: { hasMore, loading, failed, load },
  onUse,
}: {
  archive: Pick<
    ArchivedConversations,
    'hasMore' | 'loading' | 'failed' | 'load'
  >
  onUse: () => void
}) {
  const more = hasMore || failed
  return (
    <div aria-live="polite" className="px-0.5">
      <Button
        variant="quiet"
        size="sm"
        className="max-w-full"
        aria-disabled={loading || !more}
        onClick={() => {
          onUse()
          if (more) load()
        }}
      >
        <span className="truncate">
          {loading
            ? 'Loading archived chats…'
            : failed
              ? 'Archived chats could not be read. Try again'
              : hasMore
                ? 'Show more archived chats'
                : 'No more archived chats'}
        </span>
      </Button>
    </div>
  )
}
