import { ActivityShimmerOverlay } from '@/components/ui/ActivityShimmerOverlay'
import { observeVisibleAnimation } from '@/lib/visible-animation'

/** A chat's title in its row. While a new one is being written, a light runs over it. */
export function RowTitle({
  title,
  writing,
}: {
  title: string
  writing: boolean
}) {
  // The row handles wrapping and shows the whole title in its hover card.
  if (!writing) return title
  return (
    <span
      ref={observeVisibleAnimation}
      data-title-writing=""
      className="relative block truncate text-muted-foreground"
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
