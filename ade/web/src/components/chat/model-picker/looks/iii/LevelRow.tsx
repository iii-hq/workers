import { useId } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { LevelBars } from '../../EffortGlyph'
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
      props.selected && 'font-medium text-ink',
      props.note && 'h-auto flex-wrap gap-y-0 py-1',
    ),
  }
  const content = (
    <>
      <span data-line-start className="flex w-4 shrink-0">
        {props.bars ? <LevelBars {...props.bars} /> : null}
      </span>
      <span data-line-end className="min-w-0 truncate">
        {props.label}
      </span>
      {props.isDefault ? (
        <span
          data-line-end
          className="ml-auto font-normal text-ink-faint text-xs"
        >
          default
        </span>
      ) : null}
      {props.note ? (
        <span
          id={noteId}
          className="w-full pl-6 font-normal text-ink-faint text-xs"
        >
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
