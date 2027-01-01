import { ChevronLeft } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

interface PhoneHeaderProps {
  /** Present on a screen one level in: the chevron that goes back. */
  onBack?: () => void
  backLabel?: string
  /** Beside the title: a harness's mark, an engine's tile. */
  leading?: ReactNode
  title: ReactNode
  /** The quiet second line: where it runs, what it belongs to. */
  subtitle?: ReactNode
  /** The title block as one control (the place sheet, the engine sheet). */
  onTitleClick?: () => void
  titleLabel?: string
  /** A root screen's title is a step larger than a detail's. */
  root?: boolean
  /** Touch icon buttons, at most three. */
  actions?: ReactNode
  className?: string
}

/**
 * A phone screen's one top bar, 56px: back, who or what this is in two
 * lines, and up to three actions. A screen has this or a `PageHeader`,
 * never both, and nothing else stacks above it.
 */
export function PhoneHeader({
  onBack,
  backLabel = 'Back',
  leading,
  title,
  subtitle,
  onTitleClick,
  titleLabel,
  root = false,
  actions,
  className,
}: PhoneHeaderProps) {
  const lines = (
    <>
      {leading ? (
        <span className="flex shrink-0 items-center text-ink">{leading}</span>
      ) : null}
      <span className="flex min-w-0 flex-1 flex-col gap-px text-left">
        <span
          className={cn(
            'flex min-w-0 items-center gap-1.5 font-semibold text-ink',
            root ? 'text-lg leading-5.5' : 'text-base leading-5',
          )}
        >
          {title}
        </span>
        {subtitle ? (
          <span className="flex min-w-0 items-center gap-1.5 text-xs leading-4 text-ink-faint">
            {subtitle}
          </span>
        ) : null}
      </span>
    </>
  )
  const block = cn(
    'flex h-12 min-w-0 flex-1 items-center',
    root ? 'gap-3' : 'gap-2',
  )
  return (
    <header
      data-phone-header=""
      className={cn(
        'app-safe-top flex min-h-14 shrink-0 items-center border-edge border-b bg-background pr-1 font-inter',
        onBack ? 'pl-0.5' : 'pl-4',
        className,
      )}
    >
      {onBack ? (
        <IconButton
          label={backLabel}
          size="touch"
          tooltip={false}
          onClick={onBack}
          className="text-ink"
        >
          <ChevronLeft aria-hidden className="size-5.5" />
        </IconButton>
      ) : null}
      {onTitleClick ? (
        <Pressable
          onClick={onTitleClick}
          aria-label={titleLabel}
          className={cn(block, 'rounded-md')}
        >
          {lines}
        </Pressable>
      ) : (
        <div className={block}>{lines}</div>
      )}
      {actions}
    </header>
  )
}
