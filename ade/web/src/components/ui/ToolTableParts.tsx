/**
 * The table a file tool's call shows: a folder's entries, a file's edits.
 * Names and paths are set in code, what is known about them in faint ink.
 */

import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'
import { TableCell, TableFrame } from './Table'

export function ToolTableFrame(
  props: Omit<ComponentProps<typeof TableFrame>, 'className'>,
) {
  return <TableFrame {...props} className="px-3" />
}

/** The narrow column with the entry's icon. */
export function ToolIconCell(
  props: Omit<ComponentProps<typeof TableCell>, 'className'>,
) {
  return <TableCell {...props} className="w-6 pr-1.5" />
}

/** A name, a path or an edit; `faint` beside the one that leads the row. */
export function ToolCodeCell({
  faint = false,
  className,
  ...props
}: ComponentProps<typeof TableCell> & {
  faint?: boolean
  /** Layout only (how it wraps). */
  className?: string
}) {
  return (
    <TableCell
      {...props}
      className={cn(
        'font-code',
        faint ? 'text-ink-faint' : 'text-ink',
        className,
      )}
    />
  )
}

/** A size or a time. */
export function ToolFigureCell({
  className,
  ...props
}: ComponentProps<typeof TableCell> & {
  /** Layout only (its side of the column). */
  className?: string
}) {
  return (
    <TableCell
      {...props}
      className={cn('text-ink-faint tabular-nums', className)}
    />
  )
}
