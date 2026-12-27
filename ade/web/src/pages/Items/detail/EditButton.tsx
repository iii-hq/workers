// From T3 Code (MIT), see ade/NOTICE.
import { Pencil } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import { Hint } from '../list/hint'
import type { ItemAction } from '../types'
import { useItemActions } from './item-actions'

/** The pencil of its `group`. Without `action` there is nothing to change. */
export function EditButton({
  action,
  label,
  className,
  onClick,
}: {
  action?: ItemAction
  label: string
  className?: string
  onClick: () => void
}) {
  const { busy } = useItemActions()
  if (!action) return null
  const why = action.blocked?.why
  return (
    <Hint
      label={why ?? label}
      className={cn(
        'shrink-0 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100 pointer-coarse:opacity-100 motion-reduce:transition-none',
        className,
      )}
    >
      <Button
        size="icon-xs"
        variant="quiet"
        aria-label={label}
        aria-disabled={why ? true : undefined}
        aria-description={why}
        disabled={!!busy}
        onClick={why ? undefined : onClick}
      >
        <Pencil />
      </Button>
    </Hint>
  )
}
