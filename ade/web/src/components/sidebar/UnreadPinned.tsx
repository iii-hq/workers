import { Button } from '@/components/shadcn/button'

/** Pinned chats past the list's end that could not be read: the pins don't go without a word. */
export function UnreadPinned({
  count,
  reading,
  onRetry,
}: {
  count: number
  reading: boolean
  onRetry: () => void
}) {
  // Always there, or some screen readers miss what appears in it.
  return (
    <div role="status" className="px-4">
      {count > 0 ? (
        <Button
          variant="quiet"
          size="sm"
          className="my-1 h-auto max-w-full text-left whitespace-normal"
          aria-disabled={reading}
          onClick={onRetry}
        >
          {reading
            ? 'Loading pinned chats…'
            : count === 1
              ? 'Couldn’t load a pinned chat. Try again'
              : `Couldn’t load ${count} pinned chats. Try again`}
        </Button>
      ) : null}
    </div>
  )
}
