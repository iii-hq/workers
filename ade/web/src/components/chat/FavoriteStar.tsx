import { Star } from '@iii-workers/icons'
import { IconButton } from '@/components/ui/IconButton'
import { cn } from '@/lib/utils'

interface FavoriteStarProps {
  /** The model's name, for the button's label. */
  label: string
  starred: boolean
  /** Shown without a hover: the keyboard is on this row. */
  active?: boolean
  /** A 44px face for a finger. */
  touch?: boolean
  disabled?: boolean
  onToggle: () => void
}

/**
 * The star at the end of a model's row (a `group/model-row`). It is a button
 * of its own beside the row's: starring never picks the model. An unstarred
 * one shows on the row's hover, under the keyboard, and always on touch.
 */
export function FavoriteStar({
  label,
  starred,
  active,
  touch,
  disabled,
  onToggle,
}: FavoriteStarProps) {
  return (
    <span
      className={cn(
        'flex shrink-0 transition-opacity duration-100',
        !starred &&
          !active &&
          !touch &&
          'opacity-0 group-hover/model-row:opacity-100 has-focus-visible:opacity-100 pointer-coarse:opacity-100',
      )}
    >
      <IconButton
        label={
          starred
            ? `Remove ${label} from favorites`
            : `Add ${label} to favorites`
        }
        tooltip={starred ? 'Remove from favorites' : 'Add to favorites'}
        size={touch ? 'touch' : 'xs'}
        // The label says which way it goes, so it is not a pressed toggle too.
        data-model-star={starred ? 'on' : 'off'}
        disabled={disabled}
        onClick={onToggle}
      >
        <Star
          aria-hidden
          className={cn('size-4', starred ? 'text-warn' : 'text-ink-ghost')}
        />
      </IconButton>
    </span>
  )
}
