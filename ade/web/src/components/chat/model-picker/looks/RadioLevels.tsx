import type { ComponentType } from 'react'
import { cn } from '@/lib/utils'
import type { LevelRowProps, PickerLook } from './look'

/** For a look that gives every level a row of its own. */
export const radioLevels =
  (
    Row: ComponentType<LevelRowProps>,
    className: string,
  ): PickerLook['Levels'] =>
  ({ label, levels, note, alone }) => {
    if (levels.length === 0)
      return alone ? (
        <div
          className={cn(
            className,
            'h-8 justify-center px-2 text-ink-faint text-sm',
          )}
        >
          No effort levels
        </div>
      ) : null
    return (
      <div role="radiogroup" aria-label={label} className={className}>
        {note ? (
          <div className="px-2 pb-1.5 text-muted-foreground/80 text-xs">
            {note}
          </div>
        ) : null}
        {levels.map((level) => (
          <Row key={level.id} {...level} />
        ))}
      </div>
    )
  }
