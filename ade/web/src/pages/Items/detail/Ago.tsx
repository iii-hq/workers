import { formatDateTime } from '@iii-dev/console-ui/format'
import { createContext, type ReactNode, use } from 'react'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { formatRelative } from '@/lib/relative-age'
import { Hint } from '../list/hint'

const Now = createContext<number | null>(null)

/** One clock for every age of an item: a long one has hundreds. */
export function Clock({ children }: { children: ReactNode }) {
  return <Now value={useRelativeClock(0)}>{children}</Now>
}

export function ago(at: string, now: number): string {
  const age = formatRelative(Date.parse(at), now)
  return age === 'now' ? 'just now' : `${age} ago`
}

export function useNow(): number {
  const now = use(Now)
  if (now === null) throw new Error('Outside of its clock')
  return now
}

/** `5m ago`, with the whole date when pointed at. */
export function Ago({ at }: { at: string }) {
  const now = useNow()
  return (
    <Hint label={formatDateTime(at)}>
      <time dateTime={at} className="whitespace-nowrap tabular-nums">
        {ago(at, now)}
      </time>
    </Hint>
  )
}
