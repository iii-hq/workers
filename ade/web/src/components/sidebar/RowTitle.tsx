import { ActivityShimmerOverlay } from '@/components/ui/ActivityShimmerOverlay'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import { observeVisibleAnimation } from '@/lib/visible-animation'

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
  return (
    <span
      dir={textDirection(title)}
      data-row-title=""
      ref={writing ? observeVisibleAnimation : undefined}
      data-title-writing={writing ? '' : undefined}
      className={cn(className, writing && 'relative text-muted-foreground')}
    >
      {title}
      {writing ? (
        <>
          <ActivityShimmerOverlay>{title}</ActivityShimmerOverlay>
          <span role="status" className="sr-only">
            Regenerating title
          </span>
        </>
      ) : null}
    </span>
  )
}
