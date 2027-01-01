import { cn } from '@/lib/utils'

const TAIL = 8

/**
 * A file's name on one line. Too long, it is cut in the middle: its end (the
 * date, the region, the extension) is what tells two exports apart.
 */
export function FileNameLabel({
  name,
  className,
}: {
  name: string
  className?: string
}) {
  const head = name.slice(0, -TAIL)
  return (
    <span className={cn('flex min-w-0 whitespace-pre', className)} title={name}>
      {head ? <span className="truncate">{head}</span> : null}
      <span className="shrink-0">{name.slice(-TAIL)}</span>
    </span>
  )
}
