import { cn } from '@/lib/utils'

/** How many things need the person, beside the name of what holds them; nothing when none does. */
export function NeedsCount({
  count,
  className,
}: {
  count: number
  className?: string
}) {
  if (count <= 0) return null
  return (
    <span
      data-needs={count}
      className={cn(
        // Ink on amber: 6:1 in light, 10:1 in dark.
        'inline-flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-full bg-warn px-1 font-inter text-meta font-semibold text-foreground tabular-nums dark:text-background',
        className,
      )}
    >
      <span aria-hidden>{count > 99 ? '99+' : count}</span>
      <span className="sr-only">
        {' '}
        {count} {count === 1 ? 'needs' : 'need'} you{' '}
      </span>
    </span>
  )
}
