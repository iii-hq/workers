import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { cn } from '@/lib/utils'

export interface MemoryListItem {
  key: string
  text: string
  /** When the fact was last stated, `YYYY-MM-DD`. */
  date: string | null
  pinned?: boolean
}

/**
 * Recalled memories as a reader takes them in: the fact in sans, the day it
 * was last stated in mono at the right edge, pinned ones marked there too.
 * The one list behind the reply's memory chip and the timeline's memory
 * note, so both read the same.
 */
export function MemoryList({
  items,
  className,
}: {
  items: MemoryListItem[]
  className?: string
}) {
  const format = useDateTimeFormat()
  // Below 24rem the date drops under its fact instead of squeezing it.
  return (
    <div className={cn('@container', className)}>
      <ul data-memory-list className="flex flex-col divide-y divide-edge">
        {items.map((item) => (
          <li
            key={item.key}
            className="grid grid-cols-1 items-baseline gap-x-4 gap-y-1 py-3 first:pt-0 last:pb-0 @sm:grid-cols-[minmax(0,1fr)_auto]"
          >
            <p className="text-pretty wrap-break-word font-sans text-sm text-ink">
              {item.text}
            </p>
            <span className="font-mono text-body tabular-nums text-ink-faint">
              {item.pinned ? (
                <span data-pinned>pinned{item.date ? ' · ' : ''}</span>
              ) : null}
              {item.date ? (
                <time dateTime={item.date}>
                  {format.date === 'system'
                    ? item.date
                    : formatDateTime(
                        item.date,
                        { time: false, timeZone: 'UTC' },
                        format,
                      )}
                </time>
              ) : null}
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}
