/**
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Check as CheckIcon } from '@iii-workers/icons'
import { useId } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { RowTooltip } from '../../RowTooltip'
import { levelAttributes } from '../level-row'
import type { LevelRowProps } from '../look'
import { COLUMN_ROW } from './OptionRows'

export function LevelRow(props: LevelRowProps) {
  const noteId = useId()
  const row = {
    ...levelAttributes(props, noteId),
    className: cn(
      COLUMN_ROW,
      props.note && 'h-auto flex-wrap gap-y-0.5 py-1',
    ),
  }
  const content = (
    <>
      <span className="min-w-0 flex-1 truncate">{props.label}</span>
      {props.selected ? (
        <>
          {props.isDefault ? <span className="sr-only">Default</span> : null}
          <CheckIcon aria-hidden="true" className="size-3.5" />
        </>
      ) : props.isDefault ? (
        <span className="text-muted-foreground/70 text-xs">Default</span>
      ) : null}
      {props.note ? (
        <span id={noteId} className="w-full text-muted-foreground text-xs">
          {props.note}
        </span>
      ) : null}
    </>
  )
  if (!props.description) return <Pressable {...row}>{content}</Pressable>
  return (
    <RowTooltip
      render={<Pressable {...row} />}
      label={props.description}
      side="right"
      wide
    >
      {content}
    </RowTooltip>
  )
}
