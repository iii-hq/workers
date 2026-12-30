import { type RefObject, useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import type { OlderConversations } from '@/hooks/use-older-conversations'

/** How far above the list's end the next page is asked for. */
const AHEAD_PX = 600

/**
 * The end of the chat list while the engine has older chats: scrolling down
 * to it reads the next page. Only scrolling does. A list too short to scroll
 * (folded groups, projects that show three chats each) has its end in view
 * without anybody asking for more; there the button reads on.
 */
export function OlderChats({
  older,
  shown,
  scrollRef,
}: {
  older: OlderConversations
  /** Conversations the list has to show. A page that adds none is followed
   *  by the next: side chats, sub-agents and filtered kinds fill pages too. */
  shown: number
  scrollRef: RefObject<HTMLElement | null>
}) {
  const { hasMore, loading, failed, load } = older
  // The row stays once its button was used, so the keyboard keeps its place
  // when the last page is in.
  const [used, setUsed] = useState(false)
  const askedAt = useRef<number | null>(null)
  const shownRef = useRef(shown)
  shownRef.current = shown
  const ask = useCallback(() => {
    if (!hasMore) return
    askedAt.current = shownRef.current
    load()
  }, [hasMore, load])

  useEffect(() => {
    if (loading || askedAt.current === null) return
    if (hasMore && !failed && askedAt.current === shown) load()
    else askedAt.current = null
  }, [loading, hasMore, failed, shown, load])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `shown` finds the list's content again, which an emptied list swaps.
  useEffect(() => {
    const list = scrollRef.current
    if (!list || !hasMore || loading || failed) return
    if (typeof ResizeObserver === 'undefined') return
    let top = list.scrollTop
    const onScroll = () => {
      const down = list.scrollTop > top
      top = list.scrollTop
      if (down && list.scrollHeight - top - list.clientHeight < AHEAD_PX) ask()
    }
    // A row that comes in above the view moves the top too (the browser holds
    // the view), and nobody scrolled. Chromium says that the content grew
    // before it tells of the scroll. Where it is the other way round, or a row
    // only moves up from below, the next page is read early.
    const content = new ResizeObserver(() => {
      top = list.scrollTop
    })
    for (const child of list.children) content.observe(child)
    list.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      content.disconnect()
      list.removeEventListener('scroll', onScroll)
    }
  }, [hasMore, loading, failed, shown, ask, scrollRef])

  if (!hasMore && !used) return null
  return (
    <div aria-live="polite" className="px-2 py-1">
      <Button
        variant="quiet"
        size="sm"
        className="max-w-full"
        aria-disabled={loading || !hasMore}
        onClick={() => {
          setUsed(true)
          ask()
        }}
      >
        <span className="truncate">
          {loading
            ? 'Loading older chats…'
            : failed
              ? 'Couldn’t load older chats. Try again'
              : hasMore
                ? 'Show older chats'
                : 'No older chats'}
        </span>
      </Button>
    </div>
  )
}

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
