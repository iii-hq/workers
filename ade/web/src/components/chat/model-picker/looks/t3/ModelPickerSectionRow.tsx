/**
 * The rows that fold models away: older ones, and one backend's.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { ChevronRight as ChevronRightIcon } from '@iii-workers/icons'
import { Badge } from '@/components/shadcn/badge'
import { cn } from '@/lib/utils'
import type { SubProviderSection } from '../../lib/picker-rows'
import { ComboboxItem } from '../../ui/combobox'
import { PICKER_ROW } from './ModelListRow'

export function LegacySectionRow(props: {
  index: number
  rowKey: string
  isExpanded: boolean
}) {
  return (
    <ComboboxItem
      index={props.index}
      value={props.rowKey}
      aria-expanded={props.isExpanded}
      className={cn(PICKER_ROW, 'group w-full cursor-pointer')}
    >
      <span className="text-sm leading-snug text-ink-faint group-hover:text-ink group-data-highlighted:text-ink">
        {props.isExpanded ? 'Show less' : 'Show more'}
      </span>
    </ComboboxItem>
  )
}

/** After the top models: the way to all of them, and back. */
export function AllModelsRow(props: {
  index: number
  rowKey: string
  isExpanded: boolean
  count: number
}) {
  return (
    <ComboboxItem
      index={props.index}
      value={props.rowKey}
      aria-expanded={props.isExpanded}
      className={cn(PICKER_ROW, 'w-full cursor-pointer text-ink-faint')}
    >
      <span className="flex-1 text-left">All {props.count} models</span>
      <ChevronRightIcon
        aria-hidden
        className={cn(
          'size-4 shrink-0 transition-transform motion-reduce:transition-none',
          props.isExpanded && 'rotate-90',
        )}
      />
    </ComboboxItem>
  )
}

export function SubProviderSectionRow({
  index,
  section,
}: {
  index: number
  section: SubProviderSection
}) {
  const unavailable = section.unavailableReason !== undefined
  const count = section.models.length
  return (
    <ComboboxItem
      index={index}
      value={section.key}
      disabled={unavailable}
      aria-expanded={unavailable ? undefined : section.isExpanded}
      className={cn(PICKER_ROW, 'group w-full cursor-pointer')}
    >
      <div className="min-w-0 flex-1 text-left">
        <div className="flex min-w-0 items-center gap-2">
          <div className="min-w-0 truncate text-sm font-normal leading-snug">
            {section.name}
          </div>
          {unavailable ? <Badge variant="outline">Unavailable</Badge> : null}
        </div>
        <div className="mt-1 text-xs font-normal leading-snug text-ink-faint">
          {section.unavailableReason ??
            `${count} ${count === 1 ? 'model' : 'models'}`}
        </div>
      </div>
      {unavailable ? null : (
        <ChevronRightIcon
          aria-hidden
          className={cn(
            'size-4 shrink-0 transition-transform',
            section.isExpanded && 'rotate-90',
          )}
        />
      )}
    </ComboboxItem>
  )
}
