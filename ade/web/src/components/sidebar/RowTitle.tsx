import { ActivityShimmerOverlay } from '@/components/ui/ActivityShimmerOverlay'
import { cn } from '@/lib/utils'
import { observeVisibleAnimation } from '@/lib/visible-animation'
import { MarqueeLabel } from './MarqueeLabel'

/** A chat's title in its row. While a new one is being written, a light runs over it. */
export function RowTitle({
  title,
  writing,
  className,
}: {
  title: string
  writing: boolean
  className?: string
}) {
  if (!writing)
    return <MarqueeLabel className={className}>{title}</MarqueeLabel>
  return (
    <span
      ref={observeVisibleAnimation}
      data-title-writing=""
      className={cn(className, 'relative truncate text-muted-foreground')}
    >
      {title}
      <ActivityShimmerOverlay>
        <span className="block truncate">{title}</span>
      </ActivityShimmerOverlay>
      <span role="status" className="sr-only">
        Regenerating title
      </span>
    </span>
  )
}
